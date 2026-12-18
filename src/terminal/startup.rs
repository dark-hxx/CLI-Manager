//! 保存原始多行文本，启动本地项目时才按选定 Shell 拼成一次 PTY 输入。
use super::{Language, Tool};

pub(crate) fn validate(raw: &str, lang: Language) -> Result<(), &'static str> {
    if raw.len() > 32 * 1024
        || raw
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n'))
    {
        return Err(lang.t(
            "启动命令不能超过 32 KiB，也不能包含换行以外的控制字符。",
            "Startup command exceeds 32 KiB or contains unsupported control characters.",
        ));
    }
    Ok(())
}

pub(crate) fn input(raw: &str, tool: Tool) -> Option<Vec<u8>> {
    let escape = match tool {
        Tool::Cmd => Some('^'),
        Tool::PowerShell | Tool::Pwsh => Some('`'),
        Tool::Wsl | Tool::GitBash | Tool::Zsh | Tool::Bash | Tool::Fish | Tool::Sh => Some('\\'),
        Tool::CustomShell(_) => None,
        _ => return None,
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains(['\r', '\n']) {
        return Some(format!("{raw}\r").into_bytes());
    }
    let mut quote = None;
    let mut parts = Vec::new();
    for line in raw
        .lines()
        .flat_map(|line| line.split('\r'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quote == Some('\'') {
                if c == '\'' {
                    if matches!(tool, Tool::PowerShell | Tool::Pwsh) && chars.peek() == Some(&c) {
                        chars.next();
                    } else {
                        quote = None;
                    }
                }
            } else if Some(c) == escape && (tool != Tool::Cmd || quote.is_none()) {
                chars.next();
            } else if c == '"' {
                quote = if quote.is_none() { Some(c) } else { None };
            } else if c == '\'' && tool != Tool::Cmd && quote.is_none() {
                quote = Some(c);
            }
        }
        let mut part = line;
        if let Some(tail @ ('^' | '`' | '\\')) = line.chars().next_back() {
            let prefix = &line[..line.len() - 1];
            let continued = if Some(tail) == escape {
                quote != Some('\'')
                    && !(tool == Tool::Cmd && quote.is_some())
                    && line.chars().rev().take_while(|c| *c == tail).count() % 2 == 1
            } else {
                quote.is_none() && (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
            };
            if continued {
                part = prefix.trim_end();
            }
        }
        if !part.is_empty() {
            parts.push(part);
        }
    }
    (!parts.is_empty()).then(|| format!("{}\r", parts.join(" ")).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_continuations_preserve_literals_and_submit_once() {
        for (tool, raw, expected) in [
            (
                Tool::Cmd,
                "conda activate myenv && python main.py",
                "conda activate myenv && python main.py",
            ),
            (
                Tool::Cmd,
                "echo first ^\r\n\r\n  second",
                "echo first second",
            ),
            (Tool::PowerShell, "echo a`\nb", "echo a b"),
            (Tool::Pwsh, "echo 'a `\nb'", "echo 'a ` b'"),
            (Tool::Wsl, "echo one\\\ntwo", "echo one two"),
            (Tool::GitBash, "echo a\\\\\nb", "echo a\\\\ b"),
            (Tool::Cmd, "echo C:\\\nfoo", "echo C:\\ foo"),
            (Tool::Cmd, "echo a \\\nb", "echo a b"),
        ] {
            assert_eq!(
                input(raw, tool).unwrap(),
                format!("{expected}\r").as_bytes()
            );
        }
        assert!(input("echo x", Tool::Ssh).is_none());
        assert!(input("echo x", Tool::Codex).is_none());
        assert!(validate("echo \x1b", Language::English).is_err());
    }
}
