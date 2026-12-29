//! 从终端文字中识别本地路径。仅做字符串判断，不在鼠标移动时访问磁盘。
use super::{LIMIT, trim_end};
use crate::wsl::Place;
use std::{
    ops::Range,
    path::{Component, Path, PathBuf},
};
use url::Url;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub range: Range<usize>,
    pub path: PathBuf,
    pub line: Option<usize>,
}

/// 括号、引号与中文标点不属于未加引号的路径。
fn delimiter(c: char) -> bool {
    c.is_whitespace() || c.is_control() || "<>|\"'`“”‘’《》【】（），。！？、；：".contains(c)
}

fn drive(text: &str) -> bool {
    matches!(text.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

/// 行首的词表明这是新的一项，不是上一行断开的链接。
pub(super) fn starts_item(word: &str) -> bool {
    let mut chars = word.chars();
    let marker = chars.next().is_some_and(|c| !c.is_alphanumeric()) && chars.next().is_none();
    let number = word
        .strip_suffix(['.', ')'])
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    marker || number || drive(word) || word.contains("://")
}

/// Git Bash / MSYS2 的盘符写法 `/f/work/a.rs`，返回盘符与其后的路径。
fn msys(text: &str) -> Option<(char, &str)> {
    let (letter, rest) = text.strip_prefix('/')?.split_once('/')?;
    let mut chars = letter.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (cfg!(windows) && chars.next().is_none() && !rest.is_empty())
        .then_some((letter.to_ascii_uppercase(), rest))
}

fn home(text: &str) -> Option<&str> {
    text.strip_prefix("~/")
        .or_else(|| text.strip_prefix("~\\").filter(|_| cfg!(windows)))
}

fn absolute(text: &str) -> bool {
    home(text).is_some()
        || if cfg!(windows) {
            drive(text) || msys(text).is_some()
        } else {
            text.starts_with('/')
        }
}

/// 拆出 `:12:5`、`(12,5)` 与 `#L12`，返回路径长度、含位置的总长度和行号。
fn position(text: &str) -> (usize, usize, Option<usize>) {
    let number = |s: &str| {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        s[..end].parse().ok().filter(|&n: &usize| n > 0)
    };
    if let Some(open) = text.rfind('(')
        && let Some(inner) = text[open + 1..].strip_suffix(')')
        && inner.chars().all(|c| c.is_ascii_digit() || c == ',')
        && let Some(line) = number(inner)
    {
        return (open, text.len(), Some(line));
    }
    if let Some(at) = text.rfind("#L")
        && let Some(line) = number(&text[at + 2..])
    {
        return (at, text.len(), Some(line));
    }
    let skip = if drive(text) { 2 } else { 0 };
    let Some(colon) = text[skip..].find(':').map(|i| i + skip) else {
        return (text.len(), text.len(), None);
    };
    let Some(line) = number(&text[colon + 1..]) else {
        return (colon, colon, None);
    };
    let tail = &text[colon..];
    let end = tail
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, ':' | '-')))
        .unwrap_or(tail.len());
    let end = tail[..end].trim_end_matches([':', '-']).len();
    (colon, colon + end, Some(line))
}

fn normalize(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return None;
                }
            }
            _ => result.push(part),
        }
    }
    // 排除 UNC、设备路径和备用数据流，点击终端输出不能触发远端认证。
    // 发行版内的路径由本机提供，可以打开。
    (result.file_name().is_some()
        && (crate::local_fs::local_path(&result) || crate::wsl::unc(&result).is_some()))
    .then_some(result)
}

fn target(text: &str, cwd: &Path, wsl: Option<&Place>) -> Option<PathBuf> {
    if text.is_empty() || text.contains(['*', '?', '|', '<', '>', '"']) {
        return None;
    }
    if let Some(place) = wsl {
        // Linux 用户目录未知时不猜测；其余绝对路径按会话所在发行版解析。
        if text.starts_with('~') || text.starts_with("//") {
            return None;
        }
        if text.starts_with('/') {
            return normalize(&place.host_path(text)?);
        }
    }
    if let Some(rest) = home(text) {
        return normalize(&dirs::home_dir()?.join(rest));
    }
    if let Some((letter, rest)) = msys(text) {
        return normalize(Path::new(&format!("{letter}:/{rest}")));
    }
    if absolute(text) {
        return normalize(Path::new(text));
    }
    if text.starts_with(['/', '\\', '~']) || text.contains(':') || !text.contains(['/', '\\']) {
        return None;
    }
    // 相对路径须带扩展名或以 ./、../ 开头，避免把 and/or 一类文字当成文件。
    let dotted = [".\\", "./", "..\\", "../"]
        .iter()
        .any(|prefix| text.starts_with(prefix));
    let extension = text
        .rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(_, ext)| {
            ext.len() <= 12
                && ext.starts_with(|c: char| c.is_ascii_alphabetic())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        });
    (dotted || extension)
        .then(|| normalize(&cwd.join(text)))
        .flatten()
}

fn parse(text: &str, start: usize, at: usize, cwd: &Path, wsl: Option<&Place>) -> Option<Found> {
    let (path, end, line) = position(text);
    let range = start..start + end;
    (path <= LIMIT && range.contains(&at)).then_some(())?;
    Some(Found {
        range,
        path: target(&text[..path], cwd, wsl)?,
        line,
    })
}

fn quoted(text: &str, at: usize, cwd: &Path, wsl: Option<&Place>) -> Option<Found> {
    ['"', '\'', '`'].into_iter().find_map(|quote| {
        let start = text[..at].rfind(quote)? + 1;
        let end = at + text[at..].find(quote)?;
        let inner = &text[start..end];
        // 带空格时只接受完整的绝对路径，引号内也可能是一整条命令。
        if inner.trim() != inner || !(absolute(inner) || wsl.is_some() && inner.starts_with('/')) {
            return None;
        }
        parse(inner, start, at, cwd, wsl)
    })
}

pub(super) fn find(text: &str, at: usize, cwd: &Path, wsl: Option<&Place>) -> Option<Found> {
    if let Some(found) = quoted(text, at, cwd, wsl) {
        return Some(found);
    }
    if text[at..].chars().next().is_none_or(delimiter) {
        return None;
    }
    let mut start = text[..at]
        .char_indices()
        .rfind(|&(_, c)| delimiter(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = at + text[at..].find(delimiter).unwrap_or(text.len() - at);
    let token = trim_end(&text[start..end]);
    if token.contains("://") {
        return None;
    }
    // `--file=src/a.rs` 与 `File:F:\a.rs` 只取路径部分。
    let prefix = token
        .char_indices()
        .find(|&(i, _)| {
            cfg!(windows)
                && drive(&token[i..])
                && !token[..i].ends_with(|c: char| c.is_ascii_alphanumeric())
        })
        .map(|(i, _)| i)
        .or_else(|| token.rfind('=').map(|i| i + 1))
        .unwrap_or(0);
    start += prefix;
    let mut token = &token[prefix..];
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        if let Some(rest) = token.strip_prefix(open)
            && (!rest.contains(close) || rest.ends_with(close))
        {
            token = rest.strip_suffix(close).unwrap_or(rest);
            start += 1;
        }
    }
    parse(token, start, at, cwd, wsl)
}

/// OSC 8 的 `file://` 只接受本机路径。
pub(super) fn from_uri(raw: &str) -> Option<(PathBuf, Option<usize>)> {
    if raw.len() > LIMIT {
        return None;
    }
    let url = Url::parse(raw).ok().filter(|url| url.scheme() == "file")?;
    if url.host_str().is_some_and(|host| host != "localhost") {
        return None;
    }
    let line = url
        .fragment()
        .and_then(|s| s.strip_prefix('L'))
        .and_then(|s| s.parse().ok());
    let path = normalize(&url.to_file_path().ok()?)?;
    Some((path, line))
}
