use crate::style::{Theme, bold_icon, codex_mark, filled_icon, icon, row};
use gpui::{Div, Svg, prelude::*, px, rgb};

pub(super) const COINS: &str =
    "M22 8a6 6 0 1 1-12 0 6 6 0 1 1 12 0M16 6v4 M8 10a6 6 0 1 0 6 6M7 14.5l2 3";
pub(super) const SCAN: &str =
    "M3 8V5q0-2 2-2h3M16 3h3q2 0 2 2v3M21 16v3q0 2-2 2h-3M8 21H5q-2 0-2-2v-3M6 12h12";
pub(super) const ALERT: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 7v6M12 17v.1";
pub(super) const SPARKLES: &str =
    "M10 4Q11 12 18 13Q11 14 10 22Q9 14 2 13Q9 12 10 4Z M19 2v6M16 5h6M4 5v2M3 6h2";
pub(super) const CIRCLE_CHECK: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M8 12l3 3 5-6";

pub(super) fn model_icon(id: &str, p: Theme) -> Div {
    // Prefer the model family over a gateway prefix (e.g. openrouter/anthropic/claude-…).
    let id = id.to_ascii_lowercase();
    let glyph = id
        .rsplit('/')
        .find_map(|part| vendor_mark(part, p))
        .unwrap_or_else(|| icon(COINS, 16., p.muted));
    row()
        .size(px(28.))
        .flex_none()
        .justify_center()
        .rounded(px(8.))
        .bg(rgb(p.hover))
        .child(glyph)
}

pub(crate) fn vendor_mark(name: &str, p: Theme) -> Option<Svg> {
    let has = |tokens: &[&str]| tokens.iter().any(|&token| name.contains(token));
    let mark = if has(&["claude", "anthropic"]) {
        icon(
            "M11 2l2 20M16 2.8L8 21.2M20 5.5l-16 13M22 11L2 13M21.5 16l-19-8M18 20L6 4",
            18.,
            0xdb775a,
        )
    } else if has(&["openai", "codex", "davinci", "dall-e", "whisper", "chatgpt"])
        || name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| matches!(part, "gpt" | "o1" | "o2" | "o3" | "o4"))
    {
        codex_mark(18., p.text)
    } else if has(&["gemini", "gemma", "google", "palm", "bison"]) {
        filled_icon(
            "M12 2Q14 10 22 12Q14 14 12 22Q10 14 2 12Q10 10 12 2Z",
            18.,
            p.blue,
        )
    } else if name.contains("deepseek") {
        icon(
            "M2 11Q7 7 13 13T21 8L18 9Q17 6 21 4M2 11Q6 23 17 18L21 20L20 16M6 12h.1",
            18.,
            0x5389ff,
        )
    } else if has(&["qwen", "qwq", "tongyi", "dashscope", "bailian"]) {
        icon(
            "M12 2l4 7 6 1-4 6 1 5-7-3-7 3 1-5-4-6 6-1zM12 8l4 7H8z",
            18.,
            0x9279ef,
        )
    } else if has(&["kimi", "moonshot"]) {
        bold_icon("M5 4v16M5 14l8-8M10 10l6 10M18 4h2v2h-2z", 18., p.text)
    } else if has(&["glm", "zhipu", "bigmodel"]) {
        bold_icon("M4 6h15L5 18h15M6 10h4M14 14h4", 18., p.blue)
    } else if has(&[
        "mistral",
        "mixtral",
        "codestral",
        "magistral",
        "devstral",
        "ministral",
    ]) {
        filled_icon(
            "M2 5h5v4h3v3h4V9h3V5h5v14h-5v-6h-3v4h-4v-4H7v6H2z",
            18.,
            0xf28730,
        )
    } else if has(&["grok", "x.ai", "xai"]) {
        icon("M19 5a9 9 0 1 1-5-2M2 22L22 2", 18., p.text)
    } else if name.contains("ollama") {
        icon(
            "M5 12Q3 2 7 2l3 6h4l3-6q4 0 2 10a8 7 0 1 1-14 0M9 14h.1M15 14h.1M11 17h2",
            18.,
            p.text,
        )
    } else if has(&["llama", "meta"]) {
        bold_icon(
            "M12 12C7 3 4 4 2 14S9 18 12 12S20 2 22 14S15 18 12 12Z",
            18.,
            0x4489ff,
        )
    } else if name.contains("openrouter") {
        icon(
            "M2 12h4c6 0 5-7 12-7h3l-3-3M21 5l-3 3M6 12c6 0 5 7 12 7h3l-3-3M21 19l-3 3",
            18.,
            p.text,
        )
    } else {
        return None;
    };
    Some(mark)
}
