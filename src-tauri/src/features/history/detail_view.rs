use super::{HistoryMessage, HistoryMessageRoleCounts, HistorySessionDetail, SessionDetailParts};
use serde_json::Value;

/// 会话详情的消费视图。轮询型调用方只需要部分字段，按视图裁剪后可避免每轮经 IPC 传输数 MB 正文。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailView {
    /// 历史页等完整展示场景，原样返回。
    Full,
    /// 终端统计面板：只需 usage/tool_events/file_changes 与角色分布。
    Stats,
    /// 会话回放面板：只需用户提问全文与每轮最后一条助手回复正文。
    Replay,
}

impl DetailView {
    pub(super) fn parse(raw: Option<&str>) -> Self {
        match raw.map(|value| value.trim().to_ascii_lowercase()).as_deref() {
            Some("stats") => Self::Stats,
            Some("replay") => Self::Replay,
            _ => Self::Full,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoleBucket {
    User,
    Assistant,
    Tool,
}

// 与前端 normalizeRole + 统计面板分桶一致：空角色视为 assistant，其余非 user/assistant 计入 tool。
fn role_bucket(role: &str) -> RoleBucket {
    let role = role.trim().to_lowercase();
    if role.is_empty() {
        RoleBucket::Assistant
    } else if role.contains("user") || role.contains("human") {
        RoleBucket::User
    } else if role.contains("assistant") || role.contains("model") || role.contains("llm") {
        RoleBucket::Assistant
    } else {
        RoleBucket::Tool
    }
}

// 与前端 diffParser.isDiffCandidate 保持一致。
fn is_diff_candidate(content: &str) -> bool {
    content.contains("diff --git")
        || content.contains("*** Begin Patch")
        || content.contains("@@")
        || content.contains("+++")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MessageAction {
    /// 原样保留。
    Full,
    /// 保留正文，去掉结构化 parts 与编辑文本。
    ContentOnly,
    /// 只保留角色、时间、模型、token、行号等骨架字段。
    Skeleton,
}

struct ViewPlan {
    role_counts: Option<HistoryMessageRoleCounts>,
    /// None 表示整体丢弃消息列表；Some 时与消息一一对应，保持条数与顺序（下标仍可对齐）。
    actions: Option<Vec<MessageAction>>,
}

// 统计视图的前端兜底（usage 全零时逐消息求和/推断模型、无 last_context_tokens 时回溯上下文、
// 无 token_trend 时按消息画趋势、file_changes 为空时从消息解析 diff）仍需消息骨架。
fn plan_view<'a>(
    view: DetailView,
    messages: impl Iterator<Item = (&'a str, &'a str)>,
    needs_usage_fallback: bool,
    needs_diff_fallback: bool,
) -> Option<ViewPlan> {
    match view {
        DetailView::Full => None,
        DetailView::Stats => {
            let mut counts = HistoryMessageRoleCounts::default();
            let mut actions = Vec::new();
            for (role, content) in messages {
                match role_bucket(role) {
                    RoleBucket::User => counts.user += 1,
                    RoleBucket::Assistant => counts.assistant += 1,
                    RoleBucket::Tool => counts.tool += 1,
                }
                actions.push(if needs_diff_fallback && is_diff_candidate(content) {
                    MessageAction::ContentOnly
                } else {
                    MessageAction::Skeleton
                });
            }
            Some(ViewPlan {
                role_counts: Some(counts),
                actions: (needs_usage_fallback || needs_diff_fallback).then_some(actions),
            })
        }
        DetailView::Replay => {
            let buckets: Vec<RoleBucket> = messages.map(|(role, _)| role_bucket(role)).collect();
            let mut actions = vec![MessageAction::Skeleton; buckets.len()];
            // 倒序扫描：每段（到下一条用户消息为止）只有最后一条助手消息需要正文。
            let mut segment_has_reply = false;
            for (index, bucket) in buckets.iter().enumerate().rev() {
                match bucket {
                    RoleBucket::User => {
                        actions[index] = MessageAction::Full;
                        segment_has_reply = false;
                    }
                    RoleBucket::Assistant if !segment_has_reply => {
                        actions[index] = MessageAction::ContentOnly;
                        segment_has_reply = true;
                    }
                    _ => {}
                }
            }
            Some(ViewPlan {
                role_counts: None,
                actions: Some(actions),
            })
        }
    }
}

fn apply_message_action(message: &mut HistoryMessage, action: MessageAction) {
    match action {
        MessageAction::Full => {}
        MessageAction::ContentOnly => {
            message.parts = Vec::new();
            message.editable_text = None;
        }
        MessageAction::Skeleton => {
            message.content = String::new();
            message.parts = Vec::new();
            message.editable_text = None;
        }
    }
}

/// 按视图裁剪本地会话详情；Full 原样返回。
pub(super) fn apply_detail_view(
    mut detail: HistorySessionDetail,
    view: DetailView,
) -> HistorySessionDetail {
    let usage = &detail.usage;
    let needs_usage_fallback = usage.input_tokens
        + usage.output_tokens
        + usage.cache_creation_tokens
        + usage.cache_read_tokens
        == 0
        || usage.dominant_model.is_none()
        || usage.last_context_tokens.is_none()
        || usage.token_trend.is_empty();
    let needs_diff_fallback = detail.file_changes.is_empty();
    let Some(plan) = plan_view(
        view,
        detail
            .messages
            .iter()
            .map(|message| (message.role.as_str(), message.content.as_str())),
        needs_usage_fallback,
        needs_diff_fallback,
    ) else {
        return detail;
    };
    detail.message_role_counts = plan.role_counts;
    match plan.actions {
        None => detail.messages = Vec::new(),
        Some(actions) => {
            for (message, action) in detail.messages.iter_mut().zip(actions) {
                apply_message_action(message, action);
            }
        }
    }
    detail
}

/// 按视图裁剪远端会话详情 JSON（camelCase 键，与 remote_detail_value 输出一致）。
pub(super) fn apply_detail_view_to_value(mut value: Value, view: DetailView) -> Value {
    if view == DetailView::Full {
        return value;
    }
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    let usage = object.get("usage");
    let usage_u64 = |key: &str| {
        usage
            .and_then(|usage| usage.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let usage_missing = |key: &str| {
        usage
            .and_then(|usage| usage.get(key))
            .map_or(true, Value::is_null)
    };
    let needs_usage_fallback = usage_u64("inputTokens")
        + usage_u64("outputTokens")
        + usage_u64("cacheCreationTokens")
        + usage_u64("cacheReadTokens")
        == 0
        || usage_missing("dominantModel")
        || usage_missing("lastContextTokens")
        || usage
            .and_then(|usage| usage.get("tokenTrend"))
            .and_then(Value::as_array)
            .map_or(true, Vec::is_empty);
    let needs_diff_fallback = object
        .get("fileChanges")
        .and_then(Value::as_array)
        .map_or(true, Vec::is_empty);
    let empty = Vec::new();
    let messages = object
        .get("messages")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let Some(plan) = plan_view(
        view,
        messages.iter().map(|message| {
            (
                message.get("role").and_then(Value::as_str).unwrap_or(""),
                message.get("content").and_then(Value::as_str).unwrap_or(""),
            )
        }),
        needs_usage_fallback,
        needs_diff_fallback,
    ) else {
        return value;
    };
    if let Some(counts) = plan.role_counts {
        if let Ok(counts) = serde_json::to_value(counts) {
            object.insert("messageRoleCounts".to_string(), counts);
        }
    }
    match plan.actions {
        None => {
            object.insert("messages".to_string(), Value::Array(Vec::new()));
        }
        Some(actions) => {
            if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
                for (message, action) in messages.iter_mut().zip(actions) {
                    let Some(message) = message.as_object_mut() else {
                        continue;
                    };
                    if action == MessageAction::Full {
                        continue;
                    }
                    if action == MessageAction::Skeleton {
                        message.insert("content".to_string(), Value::String(String::new()));
                    }
                    message.remove("parts");
                    message.remove("editableText");
                }
            }
        }
    }
    value
}

/// 统计视图下的子代理分片轻量副本：去掉正文（diff 候选保留），其余字段完整，
/// 足以支撑合并后的统计与 apply_detail_view 的兜底判断，避免整棵子代理树深拷贝正文。
pub(super) fn stats_view_parts(parts: &SessionDetailParts) -> SessionDetailParts {
    SessionDetailParts {
        computed: parts.computed.clone(),
        cwd: parts.cwd.clone(),
        messages: parts
            .messages
            .iter()
            .map(|message| HistoryMessage {
                role: message.role.clone(),
                content: if is_diff_candidate(&message.content) {
                    message.content.clone()
                } else {
                    String::new()
                },
                parts: Vec::new(),
                timestamp: message.timestamp.clone(),
                model: message.model.clone(),
                input_tokens: message.input_tokens,
                output_tokens: message.output_tokens,
                cache_creation_tokens: message.cache_creation_tokens,
                cache_read_tokens: message.cache_read_tokens,
                line_index: message.line_index,
                editable: message.editable,
                editable_text: None,
            })
            .collect(),
        tool_events: parts.tool_events.clone(),
        file_changes: parts.file_changes.clone(),
    }
}
