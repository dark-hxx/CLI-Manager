//! 各适配共用的文字处理：清掉控制字符、限制长度、取出标签里的内容。
use serde_json::Value;
use std::sync::LazyLock;

const MAX_OUTPUT: usize = 4 * 1024;

pub(super) fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub(super) fn clean(raw: &str, max: usize) -> String {
    let mut out = String::new();
    for c in raw.trim().chars() {
        if (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        if out.len() + c.len_utf8() > max {
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

/// 去掉终端控制序列。
pub(super) fn plain(raw: &str) -> std::borrow::Cow<'_, str> {
    static ANSI: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]",
        )
        .expect("ANSI pattern")
    });
    ANSI.replace_all(raw, "")
}

/// 输出通常越靠后越有用，只留最后一段。
pub(super) fn tail(raw: &str) -> (String, bool) {
    let text = plain(raw);
    let text = text.trim_end();
    let cut = text.len() > MAX_OUTPUT;
    let start = text.ceil_char_boundary(text.len().saturating_sub(MAX_OUTPUT));
    (clean(&text[start..], MAX_OUTPUT + 16), cut)
}

pub(super) fn millis(v: &Value) -> Option<i64> {
    v.as_str()?
        .parse::<jiff::Timestamp>()
        .ok()
        .map(jiff::Timestamp::as_millisecond)
}

/// 工具结果的文字：字符串，或带 `text` 的分段。
pub(super) fn readable(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str().or_else(|| p.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(o) => o
            .get("content")
            .or_else(|| o.get("output"))
            .map(readable)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

pub(super) fn tagged<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_keeps_its_end_on_a_character_boundary() {
        let (text, cut) = tail(&format!("{}结尾", "头".repeat(5000)));
        assert!(cut && text.ends_with("结尾") && text.len() <= MAX_OUTPUT + 16);
    }
}
