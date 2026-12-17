use crate::style::{Theme, icon, row};
use gpui::{AnyElement, Div, prelude::*, px, rgb};

pub(super) const COINS: &str = "Coins";
pub(super) const SCAN: &str = "ScanLine";
pub(super) const ALERT: &str = "CircleAlert";
pub(super) const SPARKLES: &str = "Sparkles";
pub(super) const CIRCLE_CHECK: &str = "CircleCheck";

pub(super) fn model_icon(id: &str, p: Theme) -> Div {
    // Prefer the model family over a gateway prefix (e.g. openrouter/anthropic/claude-…).
    let id = id.to_ascii_lowercase();
    let glyph = id
        .rsplit('/')
        .find_map(|part| vendor_mark(part, p))
        .unwrap_or_else(|| icon(COINS, 16., p.muted).into_any_element());
    row()
        .size(px(28.))
        .flex_none()
        .justify_center()
        .rounded(px(8.))
        .bg(rgb(p.hover))
        .child(glyph)
}

pub(crate) fn vendor_mark(name: &str, p: Theme) -> Option<AnyElement> {
    let has = |tokens: &[&str]| tokens.iter().any(|&token| name.contains(token));
    let mark = if has(&["claude", "anthropic"]) {
        "brand/Claude/Color"
    } else if has(&["openai", "codex", "davinci", "dall-e", "whisper", "chatgpt"])
        || name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| matches!(part, "gpt" | "o1" | "o2" | "o3" | "o4"))
    {
        "brand/OpenAI/Mono"
    } else if has(&["gemini", "gemma", "google", "palm", "bison"]) {
        "brand/Gemini/Color"
    } else if name.contains("deepseek") {
        "brand/DeepSeek/Color"
    } else if has(&["qwen", "qwq", "tongyi", "dashscope", "bailian"]) {
        "brand/Qwen/Color"
    } else if has(&["kimi", "moonshot"]) {
        "brand/Kimi/Color"
    } else if has(&["glm", "zhipu", "bigmodel"]) {
        "brand/Zhipu/Color"
    } else if has(&[
        "mistral",
        "mixtral",
        "codestral",
        "magistral",
        "devstral",
        "ministral",
    ]) {
        "brand/Mistral/Color"
    } else if has(&["grok", "x.ai", "xai"]) {
        "brand/Grok/Mono"
    } else if name.contains("ollama") {
        "brand/Ollama/Mono"
    } else if has(&["llama", "meta"]) {
        "brand/Meta/Color"
    } else if name.contains("openrouter") {
        "brand/OpenRouter/Mono"
    } else {
        return None;
    };
    Some(crate::artwork::brand(mark, 18., p.text))
}
