//! 只解析当前行。工具参数和结果作为本地文本展示，绝不执行命令或追随记录中的路径。
use super::LINE_LIMIT;
use crate::model::Tool;
use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::{
    fmt,
    fs::File,
    io::{self, BufRead, BufReader, Seek},
};

/// 返回是否跳过了超长行。偏移量用于明确选择一条会话之后的按页读取。
pub(in crate::session_history) fn read_lines(
    file: &mut File,
    current: &impl Fn() -> bool,
    mut visit: impl FnMut(u64, &[u8]) -> bool,
) -> io::Result<bool> {
    let mut start = file.stream_position()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut line = Vec::new();
    let mut large = false;
    let mut limited = false;
    let mut offset = start;
    loop {
        if !current() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            if !line.is_empty() && !large {
                visit(start, &line);
            }
            break;
        }
        let end = buf.iter().position(|&b| b == b'\n');
        let count = end.unwrap_or(buf.len());
        if !large && line.len() + count <= LINE_LIMIT {
            line.extend_from_slice(&buf[..count]);
        } else {
            large = true;
            limited = true;
        }
        let advance = count + usize::from(end.is_some());
        reader.consume(advance);
        offset += advance as u64;
        if end.is_some() {
            if !large && !visit(start, &line) {
                break;
            }
            start = offset;
            line.clear();
            large = false;
        }
    }
    Ok(limited)
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn body(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match string(&b["type"]) {
            "text" | "input_text" | "output_text" => b["text"].as_str(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const SYSTEM_PREFIXES: [&str; 7] = [
    "# AGENTS.md instructions",
    "<environment_context>",
    "<permissions instructions>",
    "<local-command-",
    "<command-name>",
    "<system-reminder>",
    "<tool_result>",
];

fn normalize_dialogue(user: bool, text: &str, fallback: bool) -> Option<(bool, String, bool)> {
    let text = text.trim();
    if text.is_empty()
        || user && SYSTEM_PREFIXES.iter().any(|prefix| text.starts_with(prefix))
    {
        return None;
    }
    Some((
        user,
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect(),
        fallback,
    ))
}

/// (用户消息、正文、是否为旧版 Codex 的事件回退)。目录和阅读器共享过滤规则。
pub(in crate::session_history) fn dialogue(
    tool: Tool,
    record: &Value,
) -> Option<(bool, String, bool)> {
    dialogue_ex(tool, record, false)
}

/// 支持按需允许 sidechain 记录（如 Claude `<stem>/subagents/agent-*.jsonl`）。
pub(in crate::session_history) fn dialogue_ex(
    tool: Tool,
    record: &Value,
    allow_sidechain: bool,
) -> Option<(bool, String, bool)> {
    if record["isMeta"] == true || (!allow_sidechain && record["isSidechain"] == true) {
        return None;
    }
    let ty = string(&record["type"]);
    let msg = &record["message"];
    let payload = &record["payload"];
    let (role, text, fallback) = match (tool, ty) {
        (Tool::Claude, "user" | "assistant") if msg["role"] == ty => {
            (ty, body(&msg["content"]), false)
        }
        (Tool::Codex, "response_item") if payload["type"] == "message" => {
            (string(&payload["role"]), body(&payload["content"]), false)
        }
        (Tool::Codex, "event_msg") => {
            let role = match string(&payload["type"]) {
                "user_message" => "user",
                "agent_message" => "assistant",
                _ => return None,
            };
            (role, string(&payload["message"]).to_owned(), true)
        }
        _ => return None,
    };
    let user = match role {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    normalize_dialogue(user, &text, fallback)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::session_history) enum Kind {
    User,
    Assistant,
    Call,
    Result,
    Change,
    Task,
    Error,
    Context,
}

impl Kind {
    pub(super) fn message(self) -> bool {
        matches!(self, Self::User | Self::Assistant)
    }
    pub(super) fn call(self) -> bool {
        matches!(self, Self::Call | Self::Task)
    }
}

pub(super) struct Block {
    pub kind: Kind,
    pub label: String,
    pub body: String,
    pub fallback: bool,
}

impl Block {
    fn new(kind: Kind, label: &str, body: String) -> Self {
        Self {
            kind,
            label: label.chars().take(256).collect(),
            body,
            fallback: false,
        }
    }
}

fn readable(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(parts) if parts.iter().any(|p| p.get("type").is_some()) => body(v),
        _ => v.to_string(),
    }
}

fn call(name: &str, input: &Value, out: &mut Vec<Block>) {
    let task = matches!(
        name.to_ascii_lowercase().as_str(),
        "task"
            | "agent"
            | "spawn_agent"
            | "spawn_agent_tool"
            | "delegate_task"
            | "send_input"
            | "close_agent"
            | "wait_agent"
    );
    out.push(Block::new(
        if task { Kind::Task } else { Kind::Call },
        name,
        readable(input),
    ));
    if name == "apply_patch" {
        let patch = input["patch"]
            .as_str()
            .or_else(|| input["input"].as_str())
            .or_else(|| input.as_str())
            .unwrap_or("");
        let mut label = None;
        let mut lines = String::new();
        for line in patch.lines() {
            if let Some(path) = ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
            {
                if let Some(old) = label {
                    out.push(Block::new(Kind::Change, old, std::mem::take(&mut lines)));
                }
                label = Some(path);
            }
            if label.is_some() && line != "*** End Patch" {
                lines.push_str(line);
                lines.push('\n');
            }
        }
        if let Some(path) = label {
            out.push(Block::new(Kind::Change, path, lines));
        }
    } else if matches!(name, "Edit" | "Write" | "MultiEdit" | "NotebookEdit") {
        let path = input["file_path"]
            .as_str()
            .or_else(|| input["notebook_path"].as_str())
            .unwrap_or(name);
        let mut diff = String::new();
        let edits = input["edits"]
            .as_array()
            .map_or(std::slice::from_ref(input), Vec::as_slice);
        for edit in edits {
            for (prefix, key) in [
                ('-', "old_string"),
                ('+', "new_string"),
                ('+', "content"),
                ('+', "new_source"),
            ] {
                for line in string(&edit[key]).lines() {
                    diff.push(prefix);
                    diff.push_str(line);
                    diff.push('\n');
                }
            }
        }
        out.push(Block::new(
            Kind::Change,
            path,
            if diff.is_empty() {
                readable(input)
            } else {
                diff
            },
        ));
    }
}

fn result(v: &Value, failed: bool, out: &mut Vec<Block>) {
    let text = readable(v);
    if text.is_empty() {
        return;
    }
    let failed = failed
        || text.lines().take(5).any(|line| {
            line.starts_with("Error:")
                || line.starts_with("error:")
                || line
                    .strip_prefix("Process exited with code ")
                    .is_some_and(|code| code.trim() != "0")
        });
    out.push(Block::new(
        if failed { Kind::Error } else { Kind::Result },
        "",
        text,
    ));
}

fn parse_ts_value(v: &Value) -> Option<i64> {
    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(ts) = s.parse::<jiff::Timestamp>() {
            return Some(ts.as_millisecond());
        }
        if let Ok(n) = s.parse::<i64>() {
            return epoch_to_ms(n);
        }
    }
    if let Some(n) = v.as_i64() {
        return epoch_to_ms(n);
    }
    v.as_f64().and_then(|f| {
        if f.is_finite() && f > 0.0 {
            epoch_to_ms(f.round() as i64)
        } else {
            None
        }
    })
}

fn epoch_to_ms(n: i64) -> Option<i64> {
    if n <= 0 {
        None
    } else if n >= 1_000_000_000_000 {
        Some(n)
    } else {
        n.checked_mul(1000)
    }
}

/// 提取记录内部时间戳（Unix 毫秒），供列表时间展示与排序使用。
pub(in crate::session_history) fn record_timestamp(record: &Value) -> Option<i64> {
    [
        &record["timestamp"],
        &record["snapshot"]["timestamp"],
        &record["payload"]["timestamp"],
        &record["created_at"],
        &record["createdAt"],
    ]
    .into_iter()
    .find_map(parse_ts_value)
}

#[cfg(test)]
/// 判断单行是否计入全量消息/交互记录数（与 master 对齐：含工具调用、结果与思维链），
/// 返回 `(是否计入, 是否仅作旧版 Codex event_msg 回退)`。
pub(super) fn counts_as_record(
    tool: Tool,
    record: &Value,
    allow_sidechain: bool,
) -> (bool, bool) {
    if record["isMeta"] == true || (!allow_sidechain && record["isSidechain"] == true) {
        return (false, false);
    }
    if let Some((_, _, fallback)) = dialogue_ex(tool, record, allow_sidechain) {
        return (true, fallback);
    }
    let ty = string(&record["type"]);
    match (tool, ty) {
        (Tool::Claude, "user" | "assistant") => {
            let msg = &record["message"];
            if msg["role"] != ty {
                return (false, false);
            }
            let has_block = msg["content"]
                .as_array()
                .is_some_and(|parts| {
                    parts.iter().any(|p| {
                        matches!(
                            string(&p["type"]),
                            "tool_use" | "tool_result" | "image" | "document" | "thinking"
                        )
                    })
                });
            (has_block, false)
        }
        (Tool::Codex, "response_item") => {
            let pty = string(&record["payload"]["type"]);
            let count = matches!(
                pty,
                "function_call"
                    | "function_call_output"
                    | "custom_tool_call"
                    | "custom_tool_call_output"
                    | "reasoning"
            );
            (count, false)
        }
        (Tool::Codex, "event_msg") => {
            let pty = string(&record["payload"]["type"]);
            let count = matches!(
                pty,
                "user_message" | "agent_message" | "error" | "turn_aborted" | "patch_apply_end"
            );
            (count, count)
        }
        _ => (false, false),
    }
}

pub(in crate::session_history) struct LineInspect {
    pub timestamp_ms: Option<i64>,
    pub dialogue: Option<(bool, String, bool)>,
    pub counts_as_record: (bool, bool),
}

#[derive(Default)]
struct OptStr(Option<String>);

impl<'de> de::Deserialize<'de> for OptStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptStr;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v)))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                OptStr::deserialize(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptStr(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptStr(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct OptBool(bool);

impl<'de> de::Deserialize<'de> for OptBool {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptBool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional bool")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(OptBool(v))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptBool(false))
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                OptBool::deserialize(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptBool(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptBool(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct OptTs(Option<i64>);

impl<'de> de::Deserialize<'de> for OptTs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptTs;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional timestamp")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
                let s = s.trim();
                if s.is_empty() {
                    return Ok(OptTs(None));
                }
                if let Ok(ts) = s.parse::<jiff::Timestamp>() {
                    return Ok(OptTs(Some(ts.as_millisecond())));
                }
                if let Ok(n) = s.parse::<i64>() {
                    return Ok(OptTs(epoch_to_ms(n)));
                }
                Ok(OptTs(None))
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> Result<Self::Value, E> {
                Ok(OptTs(epoch_to_ms(n)))
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> Result<Self::Value, E> {
                Ok(OptTs(i64::try_from(n).ok().and_then(epoch_to_ms)))
            }
            fn visit_f64<E: de::Error>(self, f: f64) -> Result<Self::Value, E> {
                Ok(OptTs(if f.is_finite() && f > 0.0 {
                    epoch_to_ms(f.round() as i64)
                } else {
                    None
                }))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptTs(None))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptTs(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptTs(None))
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                OptTs::deserialize(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptTs(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptTs(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptMap<T>(T);

impl<T: Default> Default for OptMap<T> {
    fn default() -> Self {
        Self(T::default())
    }
}

impl<'de, T: Default + de::Deserialize<'de>> de::Deserialize<'de> for OptMap<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Default + de::Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = OptMap<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional map")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(OptMap)
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptMap(T::default()))
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                OptMap::<T>::deserialize(d)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptMap(T::default()))
            }
        }
        deserializer.deserialize_any(V(std::marker::PhantomData))
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct PartRaw {
    #[serde(rename = "type")]
    kind: OptStr,
    text: OptStr,
}

#[derive(Default)]
struct ContentSummary {
    text: String,
    has_rich: bool,
}

impl<'de> de::Deserialize<'de> for ContentSummary {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ContentSummary;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("message content")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
                Ok(ContentSummary {
                    text: s.to_owned(),
                    has_rich: false,
                })
            }
            fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
                Ok(ContentSummary {
                    text: s,
                    has_rich: false,
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut texts = Vec::new();
                let mut has_rich = false;
                while let Some(part) = seq.next_element::<OptMap<PartRaw>>()? {
                    let p = part.0;
                    let ty = p.kind.0.as_deref().unwrap_or_default();
                    if matches!(ty, "text" | "input_text" | "output_text") {
                        if let Some(t) = p.text.0 {
                            texts.push(t);
                        }
                    } else if matches!(
                        ty,
                        "tool_use" | "tool_result" | "image" | "document" | "thinking"
                    ) {
                        has_rich = true;
                    }
                }
                Ok(ContentSummary {
                    text: texts.join("\n"),
                    has_rich,
                })
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ContentSummary::default())
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                ContentSummary::deserialize(d)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(ContentSummary::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct SnapshotTs {
    timestamp: OptTs,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct MsgRaw {
    role: OptStr,
    content: ContentSummary,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct PayloadRaw {
    timestamp: OptTs,
    #[serde(rename = "type")]
    kind: OptStr,
    role: OptStr,
    content: ContentSummary,
    message: OptStr,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct RecordRaw {
    #[serde(rename = "isMeta")]
    is_meta: OptBool,
    #[serde(rename = "isSidechain")]
    is_sidechain: OptBool,
    #[serde(rename = "type")]
    kind: OptStr,
    timestamp: OptTs,
    created_at: OptTs,
    #[serde(rename = "createdAt")]
    created_at_camel: OptTs,
    snapshot: OptMap<SnapshotTs>,
    message: OptMap<MsgRaw>,
    payload: OptMap<PayloadRaw>,
}

/// 快速流式索引单行解析：用 `IgnoredAny` 零拷贝跳过图片 Base64、工具参数/输出、思维链等大块载荷。
pub(in crate::session_history) fn inspect_line(
    tool: Tool,
    line: &[u8],
    allow_sidechain: bool,
) -> serde_json::Result<Option<LineInspect>> {
    let clean = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    if clean.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let raw = serde_json::from_slice::<OptMap<RecordRaw>>(clean)?.0;
    let timestamp_ms = raw
        .timestamp
        .0
        .or(raw.snapshot.0.timestamp.0)
        .or(raw.payload.0.timestamp.0)
        .or(raw.created_at.0)
        .or(raw.created_at_camel.0);

    if raw.is_meta.0 || (!allow_sidechain && raw.is_sidechain.0) {
        return Ok(Some(LineInspect {
            timestamp_ms,
            dialogue: None,
            counts_as_record: (false, false),
        }));
    }

    let ty = raw.kind.0.as_deref().unwrap_or_default();
    let dialogue = match (tool, ty) {
        (Tool::Claude, "user" | "assistant")
            if raw.message.0.role.0.as_deref() == Some(ty) =>
        {
            normalize_dialogue(ty == "user", &raw.message.0.content.text, false)
        }
        (Tool::Codex, "response_item")
            if raw.payload.0.kind.0.as_deref() == Some("message") =>
        {
            match raw.payload.0.role.0.as_deref() {
                Some("user") => normalize_dialogue(true, &raw.payload.0.content.text, false),
                Some("assistant") => {
                    normalize_dialogue(false, &raw.payload.0.content.text, false)
                }
                _ => None,
            }
        }
        (Tool::Codex, "event_msg") => match raw.payload.0.kind.0.as_deref() {
            Some("user_message") => normalize_dialogue(
                true,
                raw.payload.0.message.0.as_deref().unwrap_or_default(),
                true,
            ),
            Some("agent_message") => normalize_dialogue(
                false,
                raw.payload.0.message.0.as_deref().unwrap_or_default(),
                true,
            ),
            _ => None,
        },
        _ => None,
    };

    let counts_as_record = if let Some((_, _, fallback)) = dialogue {
        (true, fallback)
    } else {
        match (tool, ty) {
            (Tool::Claude, "user" | "assistant")
                if raw.message.0.role.0.as_deref() == Some(ty) =>
            {
                (raw.message.0.content.has_rich, false)
            }
            (Tool::Codex, "response_item") => {
                let pty = raw.payload.0.kind.0.as_deref().unwrap_or_default();
                let count = matches!(
                    pty,
                    "function_call"
                        | "function_call_output"
                        | "custom_tool_call"
                        | "custom_tool_call_output"
                        | "reasoning"
                );
                (count, false)
            }
            (Tool::Codex, "event_msg") => {
                let pty = raw.payload.0.kind.0.as_deref().unwrap_or_default();
                let count = matches!(
                    pty,
                    "user_message"
                        | "agent_message"
                        | "error"
                        | "turn_aborted"
                        | "patch_apply_end"
                );
                (count, count)
            }
            _ => (false, false),
        }
    };

    Ok(Some(LineInspect {
        timestamp_ms,
        dialogue,
        counts_as_record,
    }))
}

/// 不把加密推理、原始系统配置或图片附件塞进列表。
pub(super) fn blocks_ex(tool: Tool, record: &Value, allow_sidechain: bool) -> Vec<Block> {
    let mut out = Vec::new();
    if record["isMeta"] == true || (!allow_sidechain && record["isSidechain"] == true) {
        return out;
    }
    if let Some((user, text, fallback)) = dialogue_ex(tool, record, allow_sidechain) {
        out.push(Block {
            kind: if user { Kind::User } else { Kind::Assistant },
            label: String::new(),
            body: text,
            fallback,
        });
    }
    let r = &record["payload"];
    match (tool, string(&record["type"])) {
        (Tool::Claude, "user" | "assistant") => {
            for block in record["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
            {
                match string(&block["type"]) {
                    "tool_use" => call(string(&block["name"]), &block["input"], &mut out),
                    "tool_result" => result(&block["content"], block["is_error"] == true, &mut out),
                    _ => {}
                }
            }
        }
        (Tool::Codex, "response_item") => match string(&r["type"]) {
            "function_call" | "custom_tool_call" => {
                let args = if r["arguments"].is_null() {
                    &r["input"]
                } else {
                    &r["arguments"]
                };
                let parsed = args.as_str().and_then(|s| serde_json::from_str(s).ok());
                call(
                    string(&r["name"]),
                    parsed.as_ref().unwrap_or(args),
                    &mut out,
                );
            }
            "function_call_output" | "custom_tool_call_output" => {
                result(&r["output"], false, &mut out)
            }
            _ => {}
        },
        (Tool::Codex, "turn_context") if r["model"].is_string() => {
            out.push(Block::new(
                Kind::Context,
                "",
                string(&r["model"]).to_owned(),
            ));
        }
        (Tool::Codex, "event_msg") => match string(&r["type"]) {
            "patch_apply_end" if r["success"] != false => {
                for (path, change) in r["changes"].as_object().into_iter().flatten() {
                    let text = change["unified_diff"]
                        .as_str()
                        .or_else(|| change["content"].as_str())
                        .unwrap_or("");
                    out.push(Block::new(
                        Kind::Change,
                        path,
                        if text.is_empty() {
                            readable(change)
                        } else {
                            text.to_owned()
                        },
                    ));
                }
            }
            "error" | "turn_aborted" => out.push(Block::new(
                Kind::Error,
                string(&r["type"]),
                readable(&r["message"]),
            )),
            _ => {}
        },
        _ => {}
    }
    out
}
