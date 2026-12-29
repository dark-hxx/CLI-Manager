use gpui::{AssetSource, Img, SharedString, img, prelude::*, px};
use std::borrow::Cow;

include!("../assets/catalog.rs");
include!("../assets/material.rs");

pub struct Artwork;

const STAT_ICONS: &[(&str, &str)] = &[
    (
        "StarFilled",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.6a1 1 0 0 1 .9.55l2.75 5.57 6.15.9a1 1 0 0 1 .55 1.7l-4.45 4.34 1.05 6.12a1 1 0 0 1-1.45 1.05L12 19.94l-5.5 2.89a1 1 0 0 1-1.45-1.05l1.05-6.12-4.45-4.34a1 1 0 0 1 .55-1.7l6.15-.9 2.75-5.57a1 1 0 0 1 .9-.55Z"/></svg>"#,
    ),
    (
        "StatCalendar",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M10 20H5q-2 0-2-2V6q0-2 2-2h13q2 0 2 2v4M3 9h17M7 2v4m9-4v4"/><circle cx="17" cy="17" r="5"/><path d="M17 14v3l2 1"/></svg>"#,
    ),
    (
        "StatProject",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M7 20H4q-2 0-2-2V6q0-2 2-2h5l3 3h8q2 0 2 2v5M11 15v7m0-6q0 4 5 4"/><circle cx="11" cy="13" r="2"/><circle cx="18" cy="20" r="2"/></svg>"#,
    ),
    (
        "StatTools",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M11 10A6 6 0 0 1 18 3l-4 4 3 3 4-4a6 6 0 0 1-7 7l-8 8a2 2 0 0 1-3-3Z"/></svg>"#,
    ),
];

fn lookup(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    let index = table.binary_search_by(|item| item.0.cmp(key)).ok()?;
    Some(table[index].1)
}

impl AssetSource for Artwork {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "app-32.png" => include_bytes!("../assets/app-32.png"),
            "app-128.png" => include_bytes!("../assets/app-128.png"),
            _ => match lookup(ARTWORK, path)
                .or_else(|| lookup(MATERIAL, path))
                .or_else(|| lookup(STAT_ICONS, path))
            {
                Some(svg) => svg.as_bytes(),
                None => return Ok(None),
            },
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, prefix: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ARTWORK
            .iter()
            .chain(MATERIAL)
            .chain(STAT_ICONS)
            .map(|item| item.0)
            .chain(["app-32.png", "app-128.png"])
            .filter(|name| name.starts_with(prefix))
            .map(Into::into)
            .collect())
    }
}

pub fn image(name: impl Into<gpui::ImageSource>, size: f32) -> Img {
    img(name)
        .size(px(size))
        .flex_none()
        .object_fit(gpui::ObjectFit::Contain)
}

pub fn brand(name: &'static str, size: f32, ink: u32) -> gpui::AnyElement {
    if name.ends_with("/Mono") || matches!(name, "Pi" | "Bot" | "Heart") {
        crate::style::icon(name, size, ink).into_any_element()
    } else {
        image(name, size).into_any_element()
    }
}

pub const NODE_ICONS: &[(&str, &str)] = &[
    ("brand-feishu", "brand-feishu"),
    ("brand-xiaohongshu", "brand-xiaohongshu"),
    ("brand-bilibili", "brand-bilibili"),
    ("claude-code", "brand/Claude/Color"),
    ("codex", "brand/OpenAI/Mono"),
    ("opencode", "brand/OpenCode/Mono"),
    ("kimi", "brand/Kimi/Mono"),
    ("grok", "brand/Grok/Mono"),
    ("qwen", "brand/Qwen/Color"),
    ("gemini-cli", "brand/GeminiCLI/Color"),
    ("copilot", "brand/Copilot/Color"),
    ("antigravity", "brand/Antigravity/Color"),
    ("cursor", "brand/Cursor/Mono"),
    ("kiro", "brand/Kiro/Color"),
    ("cline", "brand/Cline/Mono"),
    ("goose", "brand/Goose/Mono"),
    ("amp", "brand/Amp/Color"),
    ("aider", "Bot"),
    ("crush", "Heart"),
    ("pi", "Pi"),
    ("deepseek-harness", "brand/DeepSeek/Color"),
    ("zcode", "brand/Zhipu/Color"),
];

pub fn node_asset(key: &str) -> Option<&'static str> {
    NODE_ICONS
        .iter()
        .find(|entry| entry.0 == key)
        .map(|entry| entry.1)
}

fn file_key(mut name: &str) -> &'static str {
    loop {
        if let Some(key) = lookup(FILES, name) {
            return key;
        }
        let Some((_, suffix)) = name.split_once('.') else {
            return "file/file";
        };
        name = suffix;
    }
}

pub fn file(name: &str, size: f32) -> Img {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or(name);
    image(file_key(&leaf.to_ascii_lowercase()), size)
}

pub fn folder(name: &str, expanded: bool, size: f32) -> Img {
    let key = lookup(FOLDERS, &name.to_ascii_lowercase()).unwrap_or("folder");
    let state = if expanded { "open" } else { "closed" };
    image(format!("{state}/{key}"), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_marks_only_resolve_embedded_artwork() {
        for &(key, path) in NODE_ICONS {
            assert_eq!(node_asset(key), Some(path));
            assert!(Artwork.load(path).unwrap().is_some());
        }
        assert_eq!(node_asset("../user.svg"), None);
    }

    #[test]
    fn artwork_renders_with_gpui() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(Artwork));
        let mut failed = Vec::new();
        for &(key, svg) in ARTWORK.iter().chain(MATERIAL).chain(STAT_ICONS) {
            assert_eq!(Artwork.load(key).unwrap().unwrap().as_ref(), svg.as_bytes());
            if !renderer
                .render_single_frame(svg.as_bytes(), 1.)
                .is_ok_and(|frame| {
                    frame
                        .as_bytes(0)
                        .unwrap()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| pixel[3] > 0)
                })
            {
                failed.push(key);
            }
        }
        assert!(failed.is_empty(), "Invalid or empty images: {failed:?}");
        for name in ["app-32.png", "app-128.png"] {
            let bytes = Artwork.load(name).unwrap().unwrap();
            assert!(image::load_from_memory(&bytes).is_ok());
        }
    }

    #[test]
    fn material_keys_resolve_in_both_folder_states() {
        for &(name, key) in FILES {
            assert_eq!(file_key(name), key);
            assert!(lookup(MATERIAL, key).is_some(), "{name}");
        }
        for &(name, key) in FOLDERS {
            assert_eq!(lookup(FOLDERS, name), Some(key));
            for state in ["closed", "open"] {
                assert!(
                    lookup(MATERIAL, &format!("{state}/{key}")).is_some(),
                    "{name}"
                );
            }
        }
        assert_eq!(file_key("build.rs"), "file/rust");
        assert_ne!(file_key("readme.md"), file_key("other.md"));
        assert_ne!(file_key("package-lock.json"), file_key("other.json"));
        assert_eq!(file_key("no-extension"), "file/file");
    }
}
