//! JSONL 投影：提取用户/助手消息与原生会话元数据，跳过工具调用、工具结果和思考过程。
use crate::model::Tool;
use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fmt,
    path::PathBuf,
};

const MAX_LINE: usize = 256 * 1024;
const MAX_TURNS: usize = 120;
const MAX_TEXT: usize = 4_096;

pub(super) struct Turn {
    pub user: bool,
    pub text: String,
    // 普通历史不分配预览身份，也不计算记录哈希。
    metadata: Option<AnswerMetadata>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub text: String,
    pub key: String,
    pub timestamp: Option<String>,
    /// 传入 JSONL 切片内从 1 开始的源行号；尾读时不是全局消息索引。
    pub source_index: usize,
}

struct AnswerMetadata {
    key: String,
    timestamp: Option<String>,
    source_index: usize,
}

#[derive(Default)]
struct AnswerKeys(HashMap<[u8; 32], usize>);

impl AnswerKeys {
    fn record(
        &mut self,
        tool: Tool,
        record: &Record,
        line: &[u8],
        source_index: usize,
    ) -> Option<AnswerMetadata> {
        let (namespace, native_id, message) = match (tool, record.kind.as_str()) {
            (Tool::Claude, "assistant") => (
                "claude:uuid",
                record.uuid.as_ref().and_then(serde_json::Value::as_str),
                record
                    .message
                    .as_ref()
                    .filter(|message| message.role.as_deref() == Some("assistant"))?,
            ),
            (Tool::Codex, "response_item")
                if record.payload.as_ref()?.role.as_deref() == Some("assistant") =>
            {
                let message = record.payload.as_ref()?;
                ("codex:id", message.id.as_deref(), message)
            }
            (Tool::Codex, "event_msg")
                if record.payload.as_ref()?.kind.as_deref() == Some("agent_message") =>
            {
                let message = record.payload.as_ref()?;
                ("codex:id", message.id.as_deref(), message)
            }
            _ => return None,
        };
        let key = if let Some(id) = native_id.filter(|id| !id.trim().is_empty()) {
            format!("{namespace}:{id}")
        } else {
            // 哈希完整源记录而不是清洗/截断后的正文，时间戳等差异仍参与身份。
            // 完全相同记录的重复序号仅属于当前切片，尾窗移过重复项时不能保证身份不变。
            let digest: [u8; 32] = Sha256::digest(line).into();
            let ordinal = self.0.entry(digest).or_default();
            *ordinal += 1;
            let hash = digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            format!("record:{namespace}:{hash}:{ordinal}")
        };
        let timestamp = record
            .timestamp
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                message
                    .timestamp
                    .as_ref()
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .map(str::to_owned);
        Some(AnswerMetadata {
            key,
            timestamp,
            source_index,
        })
    }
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
    uuid: Option<serde_json::Value>,
    timestamp: Option<serde_json::Value>,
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
    timestamp: Option<serde_json::Value>,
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
    !body.trim().is_empty() && !crate::cli::injected(body)
}

fn append(
    turns: &mut VecDeque<Turn>,
    user: bool,
    body: String,
    limited: &mut bool,
    max_text: usize,
    metadata: Option<AnswerMetadata>,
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
    turns.push_back(Turn {
        user,
        text,
        metadata,
    });
}

pub(super) fn parse(tool: Tool, bytes: &[u8], current: impl Fn() -> bool) -> Conversation {
    parse_with_limit(tool, bytes, current, MAX_TEXT, MAX_LINE, None)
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
        None,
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
) -> Option<(Vec<Answer>, bool)> {
    let mut keys = AnswerKeys::default();
    let mut data = parse_with_limit(tool, bytes, current, 64 * 1024, MAX_LINE, Some(&mut keys));
    // 尾部切片可能不含头部；完整记录中的任何身份冲突均不可忽略。
    data.identity.observe(Some(session));
    if data.identity.value() != Some(session) || data.parent_id.is_some() {
        return None;
    }
    let answers = data
        .turns
        .into_iter()
        .filter(|t| !t.user)
        .filter_map(|t| {
            let metadata = t.metadata?;
            Some(Answer {
                text: t.text,
                key: metadata.key,
                timestamp: metadata.timestamp,
                source_index: metadata.source_index,
            })
        })
        .collect();
    Some((answers, data.limited || data.malformed != 0))
}

fn parse_with_limit(
    tool: Tool,
    bytes: &[u8],
    current: impl Fn() -> bool,
    max_text: usize,
    max_line: usize,
    mut answer_keys: Option<&mut AnswerKeys>,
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
        let metadata = answer_keys
            .as_deref_mut()
            .and_then(|keys| keys.record(tool, &record, line, i + 1));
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
                    append(
                        &mut events,
                        user,
                        body,
                        &mut event_limit,
                        max_text,
                        metadata,
                    );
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
            metadata,
        );
    }
    // Codex 常同时写 response_item 和 event_msg；后者仅供缺少正式消息的旧记录使用。
    if data.turns.is_empty() {
        data.turns = events;
        data.limited |= event_limit;
    }
    data
}

/// 索引只取身份与正文，用严格的类型读取，不经过 [`crate::cli`] 的公共读法。
/// 两边对同一行的看法必须一致，否则列表与正文会对不上。
#[cfg(test)]
mod agreement_tests {
    use super::*;
    use crate::session_history::transcript::dialogue;
    use serde_json::{Value, json};

    fn agree(tool: Tool, rows: &[Value]) -> Vec<(bool, String)> {
        let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
        let index = parse(tool, lines.join("\n").as_bytes(), || true);
        let index: Vec<_> = index.turns.into_iter().map(|t| (t.user, t.text)).collect();
        let mut said: Vec<_> = rows.iter().filter_map(|row| dialogue(tool, row)).collect();
        // 有正式消息时，事件里的副本不算。
        if said.iter().any(|(.., copy)| !copy) {
            said.retain(|(.., copy)| !copy);
        }
        let said: Vec<_> = said
            .into_iter()
            .map(|(user, text, _)| (user, text))
            .collect();
        assert_eq!(index, said);
        said
    }

    #[test]
    fn the_index_and_the_transcript_read_the_same_dialogue() {
        let claude = |kind: &str, content: Value, extra: Value| {
            let mut row = json!({"type":kind,"sessionId":"11111111-1111-4111-8111-111111111111",
                "message":{"role":kind,"content":content}});
            for (key, value) in extra.as_object().unwrap() {
                row[key] = value.clone();
            }
            row
        };
        let none = || json!({});
        let said = agree(
            Tool::Claude,
            &[
                claude("user", json!("问题"), none()),
                claude(
                    "user",
                    json!("<system-reminder>注入</system-reminder>"),
                    none(),
                ),
                claude("user", json!("说明"), json!({"isMeta":true})),
                claude("assistant", json!("子代理"), json!({"isSidechain":true})),
                claude(
                    "assistant",
                    json!([{"type":"thinking","thinking":"想"},{"type":"text","text":"第一段"},
                        {"type":"tool_use","id":"a","name":"Bash","input":{"command":"ls"}},
                        {"type":"text","text":"第二段"}]),
                    none(),
                ),
                claude(
                    "user",
                    json!([{"type":"tool_result","tool_use_id":"a","content":"输出"}]),
                    none(),
                ),
                json!({"type":"system","content":"提示"}),
            ],
        );
        assert_eq!(
            said,
            [(true, "问题".into()), (false, "第一段\n第二段".into())]
        );

        let item = |role: &str, kind: &str, text: &str| {
            json!({"type":"response_item","payload":{"type":"message","role":role,
                "content":[{"type":kind,"text":text}]}})
        };
        let event = |kind: &str, text: &str| json!({"type":"event_msg","payload":{"type":kind,"message":text}});
        let said = agree(
            Tool::Codex,
            &[
                item("developer", "input_text", "规则"),
                item("user", "input_text", "<environment_context>目录"),
                item("user", "input_text", "问题"),
                event("user_message", "问题"),
                json!({"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}","call_id":"c"}}),
                json!({"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"想"}]}}),
                item("assistant", "output_text", "答复"),
                event("agent_message", "答复"),
            ],
        );
        assert_eq!(said, [(true, "问题".into()), (false, "答复".into())]);
        // 旧记录只有事件。
        let said = agree(
            Tool::Codex,
            &[event("user_message", "问"), event("agent_message", "答")],
        );
        assert_eq!(said, [(true, "问".into()), (false, "答".into())]);
    }
}

#[cfg(test)]
mod answer_metadata_tests {
    use super::*;
    use serde_json::{Value, json};

    const SESSION: &str = "11111111-1111-4111-8111-111111111111";

    fn claude(id: Option<&str>, timestamp: Option<&str>, text: &str) -> Value {
        json!({
            "type": "assistant", "sessionId": SESSION, "uuid": id,
            "timestamp": timestamp, "message": {"role": "assistant", "content": text}
        })
    }

    fn response(id: Option<&str>, text: &str) -> Value {
        json!({"type": "response_item", "payload": {
            "id": id, "type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": text}]
        }})
    }

    fn bytes(records: &[Value]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for record in records {
            serde_json::to_writer(&mut bytes, record).unwrap();
            bytes.push(b'\n');
        }
        bytes
    }

    fn answers(tool: Tool, records: &[Value]) -> (Vec<Answer>, bool) {
        assistant_answers(tool, SESSION, &bytes(records), || true).unwrap()
    }

    #[test]
    fn native_ids_distinguish_repeated_text_and_survive_rewrites_and_tail_moves() {
        let records = [
            claude(Some("first"), Some("2026-12-28T01:00:00Z"), "same"),
            claude(Some("second"), Some("2026-12-28T01:01:00Z"), "same"),
        ];
        let (full, limited) = answers(Tool::Claude, &records);
        assert!(!limited);
        assert_eq!(full[0].text, full[1].text);
        assert_ne!(full[0].key, full[1].key);
        assert_eq!(full[0].key, "claude:uuid:first");
        assert_eq!(full[1].timestamp.as_deref(), Some("2026-12-28T01:01:00Z"));
        assert_eq!((full[0].source_index, full[1].source_index), (1, 2));
        let (tail, _) = answers(Tool::Claude, &records[1..]);
        assert_eq!(tail[0].key, full[1].key);
        assert_eq!(tail[0].source_index, 1);
        let (rewritten, _) = answers(
            Tool::Claude,
            &[claude(Some("second"), None, "updated body")],
        );
        assert_eq!(rewritten[0].key, full[1].key);
        assert_ne!(rewritten[0].text, full[1].text);
    }

    #[test]
    fn codex_payload_id_and_available_timestamps_are_preserved() {
        let mut first = response(Some("msg-1"), "same");
        first["timestamp"] = json!("2026-12-28T01:00:00Z");
        let mut second = response(Some("msg-2"), "same");
        second["payload"]["timestamp"] = json!("2026-12-28T01:01:00Z");
        let (items, _) = answers(Tool::Codex, &[first, second]);
        assert_eq!(items[0].key, "codex:id:msg-1");
        assert_ne!(items[0].key, items[1].key);
        assert_eq!(items[0].timestamp.as_deref(), Some("2026-12-28T01:00:00Z"));
        assert_eq!(items[1].timestamp.as_deref(), Some("2026-12-28T01:01:00Z"));
    }

    #[test]
    fn fallback_hashes_full_record_and_numbers_only_identical_records() {
        let first = claude(None, Some("2026-12-28T01:00:00Z"), "same");
        let second = claude(None, Some("2026-12-28T01:01:00Z"), "same");
        let records = [first.clone(), second.clone(), first.clone()];
        let (items, _) = answers(Tool::Claude, &records);
        assert_eq!(items.len(), 3);
        assert!(items[0].key.starts_with("record:claude:uuid:"));
        assert!(items[0].key.ends_with(":1"));
        assert!(items[2].key.ends_with(":2"));
        assert_ne!(items[0].key, items[1].key);
        assert_ne!(items[0].key, items[2].key);
        assert_eq!(items, answers(Tool::Claude, &records).0);
        let (shifted, _) = answers(Tool::Claude, &[json!({"type": "ignored"}), first]);
        assert_eq!(shifted[0].key, items[0].key);
        assert_eq!(shifted[0].source_index, 2);
        let (tail, _) = answers(Tool::Claude, &records[1..]);
        assert_eq!(tail[0].key, items[1].key);
        // 无原生 ID 且字节完全相同的重复记录在尾窗移动后无法区分，这是局部 ordinal 的边界。
        assert_eq!(tail[1].key, items[0].key);
        assert_ne!(tail[1].key, items[2].key);
    }

    #[test]
    fn fallback_hash_does_not_use_truncated_or_cleaned_text() {
        let prefix = "x".repeat(64 * 1024);
        let (items, limited) = answers(
            Tool::Claude,
            &[
                claude(None, None, &format!("{prefix}a")),
                claude(None, None, &format!("{prefix}b")),
            ],
        );
        assert!(limited);
        assert_eq!(items[0].text, items[1].text);
        assert_ne!(items[0].key, items[1].key);
        let (items, _) = answers(
            Tool::Claude,
            &[claude(None, None, " same "), claude(None, None, "same")],
        );
        assert_eq!(items[0].text, items[1].text);
        assert_ne!(items[0].key, items[1].key);
    }

    #[test]
    fn missing_or_non_string_metadata_does_not_invent_time_or_drop_messages() {
        let mut record = claude(Some(""), None, "answer");
        record["timestamp"] = json!(12345);
        record["uuid"] = json!({"unsupported": true});
        let (items, limited) = answers(Tool::Claude, &[record]);
        assert!(!limited);
        assert_eq!(items.len(), 1);
        assert!(items[0].key.starts_with("record:"));
        assert_eq!(items[0].timestamp, None);
    }

    #[test]
    fn source_indices_include_filtered_invalid_and_blank_source_lines() {
        let records = [
            claude(Some("shown"), None, "answer"),
            claude(Some("empty"), None, "  "),
            claude(Some("internal"), None, "<system-reminder>hidden"),
            json!({"type": "user", "sessionId": SESSION,
                "message": {"role": "user", "content": "question"}}),
        ];
        let mut input = b"\xef\xbb\xbf\nnot json\n".to_vec();
        input.extend(bytes(&records));
        let (items, limited) = assistant_answers(Tool::Claude, SESSION, &input, || true).unwrap();
        assert!(limited);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source_index, 3);
    }

    #[test]
    fn codex_response_items_still_take_precedence_over_legacy_events() {
        let event = json!({"type": "event_msg", "timestamp": "event-time", "payload": {
            "type": "agent_message", "id": "event-id", "message": "answer"
        }});
        let (fallback, _) = answers(Tool::Codex, std::slice::from_ref(&event));
        assert_eq!(fallback[0].key, "codex:id:event-id");
        assert_eq!(fallback[0].timestamp.as_deref(), Some("event-time"));
        let (formal, _) = answers(
            Tool::Codex,
            &[event.clone(), response(Some("formal"), "answer")],
        );
        assert_eq!(formal.len(), 1);
        assert_eq!(formal[0].key, "codex:id:formal");
        assert_eq!(formal[0].source_index, 2);
        // 普通历史按“任何正式消息”决定是否回退，不能改成只看助手消息。
        let user = json!({"type": "response_item", "payload": {
            "type": "message", "role": "user", "content": "question"
        }});
        assert!(answers(Tool::Codex, &[event, user]).0.is_empty());
    }

    #[test]
    fn identity_conflicts_and_codex_parent_sessions_remain_rejected() {
        let mut other = claude(Some("other"), None, "other answer");
        other["sessionId"] = json!("22222222-2222-4222-8222-222222222222");
        assert!(assistant_answers(Tool::Claude, SESSION, &bytes(&[other]), || true).is_none());
        let child = json!({"type": "session_meta", "payload": {
            "id": SESSION, "parent_thread_id": "22222222-2222-4222-8222-222222222222"
        }});
        assert!(
            assistant_answers(
                Tool::Codex,
                SESSION,
                &bytes(&[child, response(Some("child-answer"), "hidden")]),
                || true,
            )
            .is_none()
        );
        let mut side = claude(Some("side"), None, "hidden");
        side["isSidechain"] = json!(true);
        let mut meta = claude(Some("meta"), None, "hidden");
        meta["isMeta"] = json!(true);
        assert!(answers(Tool::Claude, &[side, meta]).0.is_empty());
    }

    #[test]
    fn turn_and_line_limits_and_cancellation_remain_bounded() {
        let records = (0..=MAX_TURNS)
            .map(|i| claude(Some(&format!("id-{i}")), None, "answer"))
            .collect::<Vec<_>>();
        let (items, limited) = answers(Tool::Claude, &records);
        assert!(limited);
        assert_eq!(items.len(), MAX_TURNS);
        assert_eq!(items[0].source_index, 2);
        assert_eq!(items[MAX_TURNS - 1].source_index, MAX_TURNS + 1);
        let oversized = claude(Some("large"), None, &"x".repeat(MAX_LINE));
        let (items, limited) = answers(Tool::Claude, &[oversized, records[0].clone()]);
        assert!(limited);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source_index, 2);
        let (items, _) =
            assistant_answers(Tool::Claude, SESSION, &bytes(&records), || false).unwrap();
        assert!(items.is_empty());
        let calls = std::cell::Cell::new(0);
        let input = bytes(&vec![claude(Some("id"), None, "answer"); 300]);
        let (items, _) = assistant_answers(Tool::Claude, SESSION, &input, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(items.last().unwrap().source_index, 128);
    }

    #[test]
    fn ordinary_history_projection_stays_unchanged_and_has_no_preview_metadata() {
        let input = bytes(&[
            json!({"type": "response_item", "payload": {
                "type": "message", "role": "user", "content": "question"
            }}),
            response(
                Some("answer"),
                &format!(" {}\u{0001} ", "x".repeat(MAX_TEXT + 1)),
            ),
            json!({"type": "event_msg", "payload": {
                "type": "agent_message", "message": "duplicate event"
            }}),
        ]);
        let ordinary = parse(Tool::Codex, &input, || true);
        assert!(ordinary.limited);
        assert_eq!(ordinary.turns.len(), 2);
        assert!(ordinary.turns[0].user);
        assert!(!ordinary.turns[1].user);
        assert_eq!(ordinary.turns[1].text, format!("{}…", "x".repeat(MAX_TEXT)));
        assert!(ordinary.turns.iter().all(|t| t.metadata.is_none()));
        let (preview, limited) = assistant_answers(Tool::Codex, SESSION, &input, || true).unwrap();
        assert!(!limited);
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0].text, "x".repeat(MAX_TEXT + 1));
    }
}
