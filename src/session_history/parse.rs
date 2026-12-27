//! JSONL 投影：提取用户/助手消息与原生会话元数据，跳过工具调用、工具结果和思考过程。
use crate::model::Tool;
use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use std::{collections::VecDeque, fmt, path::PathBuf};

const MAX_LINE: usize = 256 * 1024;
const MAX_TURNS: usize = 120;
const MAX_TEXT: usize = 4_096;

pub(super) struct Turn {
    pub user: bool,
    pub text: String,
}

#[derive(Default)]
pub(super) struct Conversation {
    pub cwd: Option<PathBuf>,
    pub identity: super::resume::Identity,
    pub model_provider: Option<String>,
    pub parent_id: Option<String>,
    pub turns: VecDeque<Turn>,
    pub limited: bool,
    pub malformed: usize,
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    cwd: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "isMeta", default)]
    meta: bool,
    #[serde(rename = "isSidechain", default)]
    side: bool,
    message: Option<Message>,
    payload: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model_provider: Option<serde_json::Value>,
    #[serde(alias = "parentThreadId")]
    parent_thread_id: Option<String>,
    source: Option<serde_json::Value>,
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
    cwd: Option<String>,
    message: Option<String>,
    #[serde(default)]
    content: Text,
}

#[derive(Default)]
struct Text(String);

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

// 不把整条记录反序列化为通用 JSON 树。嵌套的 tool_result.content 等字段由 serde 跳过。
impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        struct Collect;
        impl<'de> Visitor<'de> for Collect {
            type Value = Text;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("text or message blocks")
            }
            fn visit_str<E>(self, value: &str) -> Result<Text, E> {
                Ok(Text(value.to_owned()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut blocks: A) -> Result<Text, A::Error> {
                let mut body = String::new();
                while let Some(block) = blocks.next_element::<Block>()? {
                    if matches!(block.kind.as_str(), "text" | "input_text" | "output_text")
                        && let Some(s) = block.text
                        && !s.trim().is_empty()
                    {
                        if !body.is_empty() {
                            body.push('\n');
                        }
                        body.push_str(&s);
                    }
                }
                Ok(Text(body))
            }
        }
        decoder.deserialize_any(Collect)
    }
}

pub(super) fn displayed(body: &str) -> bool {
    let body = body.trim_start();
    !body.is_empty()
        && ![
            "# AGENTS.md instructions",
            "<environment_context>",
            "<user_instructions>",
            "<codex_internal_context>",
            "<goal_context>",
            "<skill>",
            "<subagent_notification>",
            "<turn_aborted>",
            "<user_action>",
            "<user_shell_command>",
            "<permissions instructions>",
            "<local-command-",
            "<command-name>",
            "<system-reminder>",
            "<tool_result>",
        ]
        .iter()
        .any(|prefix| body.starts_with(prefix))
}

fn append(
    turns: &mut VecDeque<Turn>,
    user: bool,
    body: String,
    limited: &mut bool,
    max_text: usize,
) {
    if !displayed(&body) {
        return;
    }
    let mut chars = body
        .trim()
        .chars()
        .filter(|&c| !c.is_control() || matches!(c, '\n' | '\t'));
    let mut text: String = chars.by_ref().take(max_text).collect();
    if chars.next().is_some() {
        text.push('…');
        *limited = true;
    }
    if text.is_empty() {
        return;
    }
    if turns.len() == MAX_TURNS {
        *limited = true;
        turns.pop_front();
    }
    turns.push_back(Turn { user, text });
}

pub(super) fn parse(tool: Tool, bytes: &[u8], current: impl Fn() -> bool) -> Conversation {
    parse_with_limit(tool, bytes, current, MAX_TEXT, MAX_LINE)
}

// 只用于普通头部缺少身份的慢路径；允许大型 session_meta，正文仍按原预算截断。
pub(super) fn extended_header(
    tool: Tool,
    bytes: &[u8],
    current: impl Fn() -> bool,
) -> Conversation {
    parse_with_limit(
        tool,
        bytes,
        current,
        MAX_TEXT,
        super::transcript::LINE_LIMIT,
    )
}

/// 首条消息过大、落在文件头之外时，附件等记录仍写有会话 ID 和目录。
/// 仅供用量归属使用，不能据此判定会话可续聊。
pub(super) fn claude_origin(bytes: &[u8]) -> Option<(String, PathBuf)> {
    bytes
        .split(|&b| b == b'\n')
        .filter(|line| line.len() <= MAX_LINE)
        .filter_map(|line| serde_json::from_slice::<Record>(line).ok())
        .filter(|record| !record.side)
        .find_map(|record| {
            let id = record.session_id.filter(|id| super::valid_id(id))?;
            Some((id, record.cwd.map(PathBuf::from)?))
        })
}

pub(crate) fn assistant_answers(
    tool: Tool,
    session: &str,
    bytes: &[u8],
    current: impl Fn() -> bool,
) -> Option<(Vec<String>, bool)> {
    let mut data = parse_with_limit(tool, bytes, current, 64 * 1024, MAX_LINE);
    // 尾部切片可能不含头部；完整记录中的任何身份冲突均不可忽略。
    data.identity.observe(Some(session));
    if data.identity.value() != Some(session) || data.parent_id.is_some() {
        return None;
    }
    let answers = data
        .turns
        .into_iter()
        .filter(|t| !t.user)
        .map(|t| t.text)
        .collect();
    Some((answers, data.limited || data.malformed != 0))
}

fn parse_with_limit(
    tool: Tool,
    bytes: &[u8],
    current: impl Fn() -> bool,
    max_text: usize,
    max_line: usize,
) -> Conversation {
    let mut data = Conversation::default();
    let mut events = VecDeque::new();
    let mut event_limit = false;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for (i, line) in bytes.split(|&b| b == b'\n').enumerate() {
        if i % 128 == 0 && !current() {
            break;
        }
        if i >= 32768 {
            data.limited = true;
            break;
        }
        if line.len() > max_line {
            data.limited = true;
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Record>(line) else {
            data.malformed += 1;
            continue;
        };
        if record.meta || record.side {
            continue;
        }
        let msg = match (tool, record.kind.as_str()) {
            (Tool::Claude, "user" | "assistant") => {
                let Some(msg) = record.message else {
                    continue;
                };
                if msg.role.as_deref() != Some(record.kind.as_str()) {
                    continue;
                }
                if data.cwd.is_none() {
                    data.cwd = record.cwd.map(PathBuf::from);
                }
                data.identity.observe(record.session_id.as_deref());
                msg
            }
            (Tool::Codex, "session_meta" | "turn_context") => {
                if record.kind == "session_meta" {
                    // 只有携带线程 ID 的原生元数据可以指定续聊表名，不能从消息或 turn_context 猜测。
                    if let Some(meta) = record.payload.as_ref().filter(|p| p.id.is_some())
                        && let Some(provider) = &meta.model_provider
                    {
                        match provider.as_str() {
                            Some(id)
                                if data.model_provider.as_deref().is_none_or(|old| old == id) =>
                            {
                                data.model_provider = Some(id.to_owned());
                            }
                            _ => data.identity.reject(),
                        }
                    }
                    if data.identity.value().is_none()
                        && let Some(meta) = &record.payload
                    {
                        let source = meta.source.as_ref().map(|s| &s["subagent"]);
                        let nested = source.map(|v| &v["thread_spawn"]);
                        let parents = [
                            meta.parent_thread_id.as_deref(),
                            nested.and_then(|v| v["parent_thread_id"].as_str()),
                            nested.and_then(|v| v["parentThreadId"].as_str()),
                        ];
                        let parent = parents.into_iter().flatten().next();
                        if parents
                            .into_iter()
                            .flatten()
                            .any(|id| !super::valid_id(id) || Some(id) != parent)
                            || (source.is_some_and(|v| !v.is_null()) && parent.is_none())
                        {
                            // 来源不明的子会话不能退化为可续聊的主线程。
                            data.identity.reject();
                        } else {
                            data.parent_id = parent.map(str::to_owned);
                        }
                    }
                    data.identity
                        .observe(record.payload.as_ref().and_then(|p| p.id.as_deref()));
                }
                if data.cwd.is_none() {
                    data.cwd = record.payload.and_then(|p| p.cwd).map(PathBuf::from);
                }
                continue;
            }
            (Tool::Codex, "response_item") => {
                let Some(msg) = record
                    .payload
                    .filter(|p| p.kind.as_deref() == Some("message"))
                else {
                    continue;
                };
                msg
            }
            (Tool::Codex, "event_msg") => {
                let Some(event) = record.payload else {
                    continue;
                };
                let user = match event.kind.as_deref() {
                    Some("user_message") => true,
                    Some("agent_message") => false,
                    _ => continue,
                };
                if let Some(body) = event.message {
                    append(&mut events, user, body, &mut event_limit, max_text);
                }
                continue;
            }
            _ => continue,
        };
        let user = match msg.role.as_deref() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        append(
            &mut data.turns,
            user,
            msg.content.0,
            &mut data.limited,
            max_text,
        );
    }
    // Codex 常同时写 response_item 和 event_msg；后者仅供缺少正式消息的旧记录使用。
    if data.turns.is_empty() {
        data.turns = events;
        data.limited |= event_limit;
    }
    data
}
