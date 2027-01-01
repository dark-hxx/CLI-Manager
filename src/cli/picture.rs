//! 对话里的图片。记录带有内容的留着内容，只写了路径的留着路径；这里不读文件，也不解码。
use super::screen::re;
use regex::Regex;
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

/// 单张图片的内容最多留这么多，编码后的大小。
const MAX_DATA: usize = 28 * 1024 * 1024;
/// 一条消息或一步里最多留这么多张。
pub(super) const MAX_COUNT: usize = 16;
/// 正文里写成双引号加完整路径的图片。
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?i)"(?:/|\\\\|[a-z]:[\\/])[^"\n]*\.(?:png|jpe?g|gif|webp|bmp)""#));
/// CLI 收下附件后，在正文里留的编号。
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| re(r"\[Image #\d{1,4}\] ?"));

/// 图片从哪里来。比较与散列只看编号，内容可能有几兆。
#[derive(Clone, Debug)]
pub(crate) enum Origin {
    Data {
        id: u64,
        base64: Arc<str>,
    },
    Bytes {
        id: u64,
        bytes: Arc<[u8]>,
    },
    File(PathBuf),
    /// 记录里没有，或太大没有留下。
    Gone,
}

impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Data { id: a, base64: x }, Self::Data { id: b, base64: y }) => {
                a == b && x.len() == y.len()
            }
            (Self::Bytes { id: a, bytes: x }, Self::Bytes { id: b, bytes: y }) => {
                a == b && x.len() == y.len()
            }
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Gone, Self::Gone) => true,
            _ => false,
        }
    }
}

impl Eq for Origin {}

impl Hash for Origin {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Data { id, .. } | Self::Bytes { id, .. } => id.hash(state),
            Self::File(path) => path.hash(state),
            Self::Gone => 0.hash(state),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Picture {
    /// 正文里代表它的那一段。图片显示出来后，正文不再重复。
    pub(crate) mention: String,
    /// 文件名，没有时为空。
    pub(crate) name: String,
    pub(crate) origin: Origin,
}

impl Picture {
    pub(crate) fn file(path: PathBuf, mention: String) -> Self {
        Self {
            mention,
            name: path
                .file_name()
                .map(|name| title(&name.to_string_lossy()))
                .unwrap_or_default(),
            origin: Origin::File(path),
        }
    }

    pub(super) fn data(base64: &str) -> Self {
        let origin = if base64.is_empty() || base64.len() > MAX_DATA {
            Origin::Gone
        } else {
            let mut hasher = DefaultHasher::new();
            base64.hash(&mut hasher);
            Origin::Data {
                id: hasher.finish(),
                base64: base64.into(),
            }
        };
        Self {
            mention: String::new(),
            name: String::new(),
            origin,
        }
    }

    /// 消息或工具结果里的一段图片。只写了网址的不去下载。
    pub(super) fn part(part: &Value) -> Self {
        let link = &part["image_url"];
        let link = link.as_str().or_else(|| link["url"].as_str());
        let inline = link
            .filter(|url| url.starts_with("data:image/"))
            .and_then(|url| Some(url.split_once(";base64,")?.1));
        Self::data(
            inline
                .or_else(|| part["source"]["data"].as_str())
                .unwrap_or_default(),
        )
    }

    /// 正文里写的就是它的路径，照原样再发一次 CLI 仍读得到。
    pub(crate) fn written(&self) -> bool {
        !self.mention.is_empty() && !NUMBERED.is_match(&self.mention)
    }

    pub(super) fn weight(&self) -> usize {
        match &self.origin {
            Origin::Data { base64, .. } => base64.len(),
            Origin::Bytes { bytes, .. } => bytes.len(),
            _ => 0,
        }
    }
}

/// 显示用的文件名。粘贴图片时存的临时文件，名字没有意义。
pub(super) fn title(name: &str) -> String {
    if name.starts_with("cli-manager-clipboard-") {
        String::new()
    } else {
        name.to_owned()
    }
}

pub(crate) fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// 去掉已经画成图片的那几段，前后只留一个空格。
pub(crate) fn without(text: &str, pictures: &[Picture]) -> String {
    let mut out = text.to_owned();
    for picture in pictures.iter().filter(|p| !p.mention.is_empty()) {
        while let Some(at) = out.find(&picture.mention) {
            let end = at + picture.mention.len();
            let gap = out[..at].ends_with([' ', '\n']) || at == 0;
            let rest = &out[end..];
            let skip = if gap {
                rest.len() - rest.trim_start_matches(' ').len()
            } else {
                0
            };
            out.replace_range(at..end + skip, "");
        }
    }
    out.trim().to_owned()
}

/// 去掉附件编号。发出去的文字里没有它，两边比对时不算。
pub(crate) fn unnumbered(text: &str) -> String {
    NUMBERED.replace_all(text, "").into_owned()
}

/// 第 `n` 张图片（从 1 起）在正文里的编号。
pub(super) fn numbered(n: u64, text: &str) -> Option<String> {
    let mark = format!("[Image #{n}]");
    text.contains(&mark).then_some(mark)
}

/// 正文里用双引号写明的本机图片。
pub(super) fn quoted(text: &str) -> Vec<Picture> {
    QUOTED
        .find_iter(text)
        .take(MAX_COUNT)
        .map(|found| {
            let path = found.as_str().trim_matches('"');
            Picture::file(path.into(), found.as_str().to_owned())
        })
        .collect()
}

/// 图片路径与文字分开粘贴的 CLI：只在一次粘贴正好是一个图片路径时才当成附件。
pub(super) fn pieces(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    for found in QUOTED.find_iter(text) {
        out.extend([&text[from..found.start()], found.as_str()]);
        from = found.end();
    }
    out.push(&text[from..]);
    if out.len() > 1 {
        out.retain(|piece| !piece.trim().is_empty());
    }
    out
}

pub(super) fn attached(piece: &str) -> bool {
    QUOTED
        .find(piece)
        .is_some_and(|found| found.len() == piece.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_replaces_its_place_in_the_text() {
        let picture = |mention: &str| Picture::file("/x/a.png".into(), mention.into());
        let shown = |text, mentions: &[&str]| {
            without(
                text,
                &mentions.iter().map(|m| picture(m)).collect::<Vec<_>>(),
            )
        };
        assert_eq!(shown("看 @a.png 这张", &["@a.png"]), "看 这张");
        assert_eq!(shown("看 @a.png  这张", &["@a.png"]), "看 这张");
        assert_eq!(shown("@a.png", &["@a.png"]), "");
        assert_eq!(shown("@a.png 和 @b.png", &["@b.png", "@a.png"]), "和");
        assert_eq!(shown("没有提到", &["", "@a.png"]), "没有提到");
        assert_eq!(unnumbered("[Image #1] 看这张 [Image #12]").trim(), "看这张");
    }

    #[test]
    fn only_inline_content_is_kept() {
        let part = |value| Picture::part(&value).origin;
        let claude = serde_json::json!({"source":{"type":"base64","data":"AAAA"}});
        let codex = serde_json::json!({"image_url":"data:image/png;base64,AAAA"});
        assert!(
            matches!(&part(claude.clone()), Origin::Data { base64, .. } if &**base64 == "AAAA")
        );
        assert_eq!(part(claude), part(codex));
        for remote in [
            serde_json::json!({"image_url":"https://example.com/a.png"}),
            serde_json::json!({"image_url":{"url":"file:///etc/a.png"}}),
            serde_json::json!({"source":{"type":"url","url":"https://example.com/a.png"}}),
        ] {
            assert_eq!(part(remote), Origin::Gone);
        }
    }

    #[test]
    fn a_picture_is_pasted_on_its_own() {
        let text = "看 \"C:\\图 片\\a.PNG\" 和 \"/tmp/b.txt\" ";
        assert_eq!(
            pieces(text),
            ["看 ", "\"C:\\图 片\\a.PNG\"", " 和 \"/tmp/b.txt\" "]
        );
        assert!(attached("\"/tmp/a.png\"") && !attached("\"/tmp/a.png\" 看"));
        assert_eq!(pieces("没有图"), ["没有图"]);
        assert_eq!(quoted(text).len(), 1);
        assert_eq!(quoted(text)[0].name.rsplit('\\').next(), Some("a.PNG"));
    }
}
