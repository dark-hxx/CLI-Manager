//! Bounded, allowlisted Web projection. Source indexes intentionally include invisible rows.
use super::HistoryMessage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPart {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<TranscriptPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts_truncated: Option<bool>,
}

pub(super) fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn clip(text: &str, limit: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|ch| {
            used += ch.len_utf16();
            used <= limit
        })
        .collect()
}

const MAX_PART_TEXT_UNITS: usize = 4_000;

struct TaskNotification<'a> {
    tool_use_id: Option<&'a str>,
    summary: Option<&'a str>,
    status: Option<&'a str>,
    result: Option<&'a str>,
}

fn bounded_at(message: &HistoryMessage) -> Option<String> {
    message
        .timestamp
        .as_ref()
        .filter(|s| !s.is_empty() && units(s) <= 64)
        .cloned()
}

fn bounded_model(message: &HistoryMessage) -> Option<String> {
    message
        .model
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|s| clip(s, 256))
}

/// 解析单个顶层简单 XML 块 `<tag ...>inner</tag>` 或自闭合 `<tag .../>`，返回 `(tag, inner, rest)`。
/// 当 `last_close` 为 true 时，匹配最后一个同名闭合标签，避免 `<result>` 内嵌 `</result>` 提前截断。
fn consume_xml_block_with(input: &str, last_close: bool) -> Option<(&str, &str, &str)> {
    let rest = input.trim_start();
    let after_lt = rest.strip_prefix('<')?;
    if after_lt.starts_with('/') || after_lt.starts_with('!') || after_lt.starts_with('?') {
        return None;
    }
    let tag_len = after_lt
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
        .count();
    if tag_len == 0 {
        return None;
    }
    let tag = &after_lt[..tag_len];
    let after_tag = &after_lt[tag_len..];
    let first = after_tag.as_bytes().first().copied()?;
    if first != b'>' && first != b'/' && !first.is_ascii_whitespace() {
        return None;
    }
    let open_end = after_tag.find('>')?;
    let open_attrs = &after_tag[..open_end];
    if open_attrs.contains('<') {
        return None;
    }
    if open_attrs.trim_end().ends_with('/') {
        return Some((tag, "", &after_tag[open_end + 1..]));
    }
    let content_start = &after_tag[open_end + 1..];
    let close = format!("</{}>", tag.to_ascii_lowercase());
    let lower_content = content_start.to_ascii_lowercase();
    let close_pos = if last_close {
        lower_content.rfind(&close)?
    } else {
        lower_content.find(&close)?
    };
    Some((
        tag,
        &content_start[..close_pos],
        &content_start[close_pos + close.len()..],
    ))
}

fn consume_xml_block(input: &str) -> Option<(&str, &str, &str)> {
    consume_xml_block_with(input, false)
}

/// 仅当整段用户输入完全由 Claude 本地命令 XML 包装块组成（块外只有空白）时返回 true。
pub(super) fn is_local_command_xml_only(text: &str) -> bool {
    let mut rest = text.trim();
    if rest.is_empty() {
        return false;
    }
    let mut matched = false;
    while !rest.is_empty() {
        let Some((tag, _, next)) = consume_xml_block(rest) else {
            return false;
        };
        if !matches!(
            tag,
            "local-command-caveat"
                | "command-name"
                | "command-message"
                | "command-args"
                | "local-command-stdout"
                | "local-command-stderr"
        ) {
            return false;
        }
        matched = true;
        rest = next.trim_start();
    }
    matched
}

fn parse_single_task_notification(inner: &str) -> Option<TaskNotification<'_>> {
    let mut rest = inner.trim();
    if rest.is_empty() {
        return None;
    }
    let mut notification = TaskNotification {
        tool_use_id: None,
        summary: None,
        status: None,
        result: None,
    };
    let mut recognized = false;
    while !rest.is_empty() {
        let peek_tag = rest
            .strip_prefix('<')
            .map(|s| {
                s.bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
                    .count()
            })
            .filter(|&len| len > 0)
            .map(|len| &rest[1..1 + len]);
        let use_last_close = peek_tag.is_some_and(|tag| tag.eq_ignore_ascii_case("result"));
        let (tag, body, next) = consume_xml_block_with(rest, use_last_close)?;
        let body = body.trim();
        let value = (!body.is_empty()).then_some(body);
        match tag.to_ascii_lowercase().as_str() {
            "tool-use-id" => {
                notification.tool_use_id = notification.tool_use_id.or(value);
                recognized = true;
            }
            "summary" => {
                notification.summary = notification.summary.or(value);
                recognized = true;
            }
            "status" => {
                notification.status = notification.status.or(value);
                recognized = true;
            }
            "result" => {
                notification.result = notification.result.or(value);
                recognized = true;
            }
            "task-id" | "output-file" | "usage" => {
                recognized = true;
            }
            _ => {}
        }
        rest = next.trim_start();
    }
    recognized.then_some(notification)
}

/// 仅当整段用户输入由一个或多个 `<task-notification ...>...</task-notification>` 块组成时提取字段。
fn parse_task_notifications(text: &str) -> Option<Vec<TaskNotification<'_>>> {
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    let mut notifications = Vec::new();
    while !rest.is_empty() {
        let (tag, inner, next) = consume_xml_block(rest)?;
        if !tag.eq_ignore_ascii_case("task-notification") {
            return None;
        }
        notifications.push(parse_single_task_notification(inner)?);
        rest = next.trim_start();
    }
    (!notifications.is_empty()).then_some(notifications)
}

/// 将 `<task-notification>` 的摘要、状态与结果拼为不含 XML 标签的可读文本。
fn format_task_notification(notification: &TaskNotification<'_>) -> String {
    let mut header = String::new();
    match (notification.summary, notification.status) {
        (Some(summary), Some(status)) => {
            if summary
                .to_ascii_lowercase()
                .contains(&status.to_ascii_lowercase())
            {
                header.push_str(summary);
            } else {
                header.push_str(summary);
                header.push_str(" (");
                header.push_str(status);
                header.push(')');
            }
        }
        (Some(summary), None) => header.push_str(summary),
        (None, Some(status)) => {
            header.push_str("Status: ");
            header.push_str(status);
        }
        (None, None) => {}
    }

    match (header.is_empty(), notification.result) {
        (false, Some(result)) => format!("{header}\n\n{result}"),
        (false, None) => header,
        (true, Some(result)) => result.to_string(),
        (true, None) => "Agent task notification".to_string(),
    }
}

/// 将一个或多个 Claude 后台子代理 `<task-notification>` 投影为 `role: "tool"` 结果卡片。
fn project_task_notifications(
    id: &str,
    index: usize,
    message: &HistoryMessage,
    notifications: Vec<TaskNotification<'_>>,
) -> TranscriptMessage {
    let mut remaining = 8_000usize;
    let mut omitted = false;
    let mut parts = Vec::with_capacity(notifications.len());
    for (part_index, notification) in notifications.into_iter().enumerate() {
        if parts.len() >= 23 || remaining == 0 {
            omitted = true;
            break;
        }
        let body = format_task_notification(&notification);
        let limit = remaining.min(MAX_PART_TEXT_UNITS);
        let visible = clip(&body, limit);
        let used = units(&visible);
        remaining = remaining.saturating_sub(used);
        let is_error = notification
            .status
            .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "failed" | "error"))
            .then_some(true);
        parts.push(TranscriptPart {
            id: format!("{id}:{index}:part:{part_index}"),
            kind: "tool_result".into(),
            truncated: units(&body) > limit,
            text: visible,
            tool_name: Some("Agent".into()),
            call_id: notification
                .tool_use_id
                .filter(|s| !s.is_empty() && units(s) <= 256)
                .map(str::to_string),
            is_error,
        });
    }
    TranscriptMessage {
        id: format!("{id}:{index}"),
        role: "tool".into(),
        text: String::new(),
        truncated: false,
        at: bounded_at(message),
        model: bounded_model(message),
        parts: Some(parts),
        parts_truncated: Some(omitted),
    }
}

pub(super) fn project(
    id: &str,
    index: usize,
    message: &HistoryMessage,
) -> Option<TranscriptMessage> {
    if !matches!(message.role.as_str(), "user" | "assistant" | "tool") {
        return None;
    }
    let ordinary = |part: &&super::HistoryMessagePart| {
        message.role != "tool"
            && part.kind == "text"
            && part.tool_name.as_deref().unwrap_or_default().is_empty()
            && part.call_id.as_deref().unwrap_or_default().is_empty()
    };
    let mut text = message
        .parts
        .iter()
        .filter(ordinary)
        .map(|p| p.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if message.role == "user" {
        let candidate = if text.trim().is_empty()
            && (message.parts.is_empty() || message.parts.iter().all(|p| p.kind == "system"))
        {
            message.content.as_str()
        } else {
            text.as_str()
        };
        if let Some(notifications) = parse_task_notifications(candidate) {
            return Some(project_task_notifications(id, index, message, notifications));
        }
        if is_local_command_xml_only(&text) {
            text.clear();
        }
    }
    let last_text = (!text.trim().is_empty())
        .then(|| message.parts.iter().rposition(|p| ordinary(&p)))
        .flatten();
    let mut remaining = 8_000;
    let mut count = 0;
    let mut omitted = false;
    let mut parts = Vec::new();
    for (part_index, part) in message.parts.iter().enumerate() {
        if part.kind == "text" {
            if Some(part_index) == last_text {
                parts.push(TranscriptPart {
                    id: format!("{id}:{index}:part:{part_index}"),
                    kind: "text".into(),
                    text: String::new(),
                    truncated: false,
                    tool_name: None,
                    call_id: None,
                    is_error: None,
                });
            }
            continue;
        }
        if !matches!(
            part.kind.as_str(),
            "tool_call" | "tool_result" | "reasoning"
        ) || part.content.trim().is_empty()
        {
            continue;
        }
        if count >= 23 || remaining == 0 {
            omitted = true;
            continue;
        }
        count += 1;
        let visible = clip(&part.content, remaining.min(MAX_PART_TEXT_UNITS));
        remaining -= units(&visible);
        parts.push(TranscriptPart {
            id: format!("{id}:{index}:part:{part_index}"),
            kind: part.kind.clone(),
            truncated: visible.len() < part.content.len(),
            text: visible,
            tool_name: part
                .tool_name
                .as_ref()
                .filter(|s| !s.is_empty())
                .map(|s| clip(s, 120)),
            call_id: part
                .call_id
                .as_ref()
                .filter(|s| !s.is_empty() && units(s) <= 256)
                .cloned(),
            is_error: (part.kind == "tool_result" && part.is_error).then_some(true),
        });
    }
    if text.trim().is_empty() && parts.is_empty() {
        return None;
    }
    Some(TranscriptMessage {
        id: format!("{id}:{index}"),
        role: message.role.clone(),
        truncated: false,
        text,
        at: bounded_at(message),
        model: bounded_model(message),
        parts: Some(parts),
        parts_truncated: Some(omitted),
    })
}

pub(super) fn clean_recap_text(raw: &str) -> String {
    const CONFIG_HINT: &str = "(turn off recaps in /config)";
    let mut trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(CONFIG_HINT) {
        if trimmed[pos + CONFIG_HINT.len()..].trim().is_empty() {
            trimmed = trimmed[..pos].trim_end();
        }
    }
    trimmed.to_string()
}

pub(super) fn project_recap(
    id: &str,
    index: usize,
    text: &str,
    timestamp: Option<String>,
) -> TranscriptMessage {
    let at = timestamp.filter(|s| !s.is_empty() && units(s) <= 64);
    TranscriptMessage {
        id: format!("{id}:{index}"),
        role: "system".into(),
        text: text.to_string(),
        truncated: false,
        at,
        model: None,
        parts: Some(vec![TranscriptPart {
            id: format!("{id}:{index}:part:0"),
            kind: "recap".into(),
            text: String::new(),
            truncated: false,
            tool_name: None,
            call_id: None,
            is_error: None,
        }]),
        parts_truncated: Some(false),
    }
}

pub(super) fn text_only(mut message: TranscriptMessage) -> Option<TranscriptMessage> {
    if message.role == "tool" || message.text.trim().is_empty() {
        return None;
    }
    message.parts = None;
    message.parts_truncated = None;
    Some(message)
}
