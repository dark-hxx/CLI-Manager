//! 只投影已定位的子线程 JSONL。不会打开母线程、展开二进制附件或根据角色猜测来源。
#[cfg(test)]
mod tests;

use crate::model::Tool;
use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use std::collections::VecDeque;

const MAX_MESSAGES: usize = 300;
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Main,
    Child,
    User,
    Assistant,
    System,
    Context,
    Tool,
    Result,
    Thinking,
    Encrypted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Progress,
    Final,
}

#[derive(Clone, Debug)]
pub(super) struct Message {
    pub kind: Kind,
    pub phase: Option<Phase>,
    pub text: String,
    pub time: String,
}

#[derive(Default, Debug)]
pub(super) struct Transcript {
    pub messages: Vec<Message>,
    pub truncated: bool,
}

#[derive(Default)]
struct Window {
    rows: VecDeque<Message>,
    bytes: usize,
    truncated: bool,
}

impl Window {
    fn push(&mut self, kind: Kind, phase: Option<Phase>, text: &str, time: &str) {
        let mut body = String::new();
        for c in text.trim().chars() {
            if (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                continue;
            }
            if body.len() + c.len_utf8() > MAX_MESSAGE_BYTES {
                body.truncate(body.floor_char_boundary(MAX_MESSAGE_BYTES - '…'.len_utf8()));
                body.push('…');
                self.truncated = true;
                break;
            }
            body.push(c);
        }
        if body.is_empty() && kind != Kind::Encrypted {
            return;
        }
        self.bytes += body.len();
        self.rows.push_back(Message {
            kind,
            phase,
            text: body,
            time: time.to_owned(),
        });
        while self.rows.len() > MAX_MESSAGES || self.bytes > MAX_TOTAL_BYTES {
            let Some(first) = self.rows.pop_front() else {
                break;
            };
            self.bytes -= first.text.len();
            self.truncated = true;
        }
    }
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn path(value: &Value) -> Option<&str> {
    let path = value.as_str()?;
    (path.len() <= 512
        && path.split('/').skip(1).all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        })
        && (path == "/root" || path.starts_with("/root/")))
    .then_some(path)
}

fn timestamp(value: &Value) -> Option<Timestamp> {
    value.as_str()?.parse().ok()
}

struct Codex {
    created: Option<Timestamp>,
    path: Option<String>,
    turn: Option<String>,
    inherited: bool,
}

impl Codex {
    fn from_header(header: &str, child: &str, parent: &str) -> Option<Self> {
        let row: Value = serde_json::from_str(header.trim_start_matches('\u{feff}')).ok()?;
        let meta = &row["payload"];
        let spawn = &meta["source"]["subagent"]["thread_spawn"];
        let parents = [
            &meta["parent_thread_id"],
            &meta["parentThreadId"],
            &spawn["parent_thread_id"],
            &spawn["parentThreadId"],
        ];
        if row["type"] != "session_meta"
            || meta["id"] != child
            || parents.iter().all(|id| id.is_null())
            || parents.into_iter().any(|id| !id.is_null() && id != parent)
        {
            return None;
        }
        let direct_path = path(&meta["agent_path"]);
        let nested_path = path(&spawn["agent_path"]);
        let current = match (direct_path, nested_path) {
            (Some(a), Some(b)) if a != b => None,
            _ => direct_path.or(nested_path).filter(|p| *p != "/root"),
        };
        Some(Self {
            created: timestamp(&meta["timestamp"]).or_else(|| timestamp(&row["timestamp"])),
            path: current.map(str::to_owned),
            turn: None,
            inherited: false,
        })
    }

    fn update_turn(&mut self, payload: &Value) {
        self.turn = None;
        let attribution = &payload["turn_attribution"];
        let parent = string(&attribution["parent_turn_id"]);
        let explicit = string(&attribution["turn_id"]);
        let fallback = string(&payload["turn_id"]);
        let turn = if explicit.is_empty() {
            fallback
        } else {
            explicit
        };
        if !fallback.is_empty() && fallback != turn || (!parent.is_empty() && parent == turn) {
            self.inherited = true;
        } else if !parent.trim().is_empty() && !turn.trim().is_empty() && turn.len() <= 512 {
            self.turn = Some(turn.to_owned());
            self.inherited = false;
        }
    }

    fn record(
        &mut self,
        child: &str,
        row: &Value,
        at: Option<Timestamp>,
        zone: &TimeZone,
        out: &mut Window,
    ) {
        let payload = &row["payload"];
        // 子记录可能带一份完整的旧 session_meta。它只能标记继承区，不能重写首行身份。
        if row["type"] == "session_meta" {
            self.turn = None;
            self.inherited = true;
            return;
        }
        if at.zip(self.created).is_some_and(|(now, start)| now < start) {
            return;
        }
        if [
            &row["thread_id"],
            &payload["thread_id"],
            &payload["turn_attribution"]["thread_id"],
        ]
        .into_iter()
        .any(|id| !id.is_null() && id != child)
        {
            if row["type"] == "event_msg" && payload["type"] == "task_started" {
                self.turn = None;
                self.inherited = true;
            }
            return;
        }
        if row["type"] == "event_msg" && payload["type"] == "task_started" {
            self.update_turn(payload);
            return;
        }
        // event_msg 的文字通常与 response_item 重复。
        if row["type"] != "response_item" {
            return;
        }
        let message = if payload["type"] != "agent_message" && payload["message"].is_object() {
            &payload["message"]
        } else {
            payload
        };
        let meta = &message["internal_chat_message_metadata_passthrough"];
        let turn = string(&meta["turn_id"]);
        if !turn.is_empty() && self.turn.as_deref().is_some_and(|id| id != turn) {
            return;
        }
        let proven = self.turn.as_deref() == Some(turn);
        let mut endpoints = None;
        let role = match string(&payload["type"]) {
            "agent_message" => {
                let (Some(current), Some(from), Some(to)) = (
                    self.path.as_deref(),
                    path(&payload["author"]),
                    path(&payload["recipient"]),
                ) else {
                    return;
                };
                if from == to || (from != current && to != current) {
                    return;
                }
                endpoints = Some((from, to));
                if from == current {
                    Kind::Child
                } else if current
                    .rsplit_once('/')
                    .is_some_and(|(parent, _)| parent == from)
                {
                    Kind::Main
                } else {
                    Kind::User
                }
            }
            _ if self.inherited => return,
            "message" | "" => match string(&message["role"]) {
                "user" if proven => Kind::Main,
                "assistant" if proven => Kind::Child,
                "user" => Kind::User,
                "assistant" => Kind::Assistant,
                "developer" | "system" => Kind::System,
                _ => return,
            },
            "function_call"
            | "custom_tool_call"
            | "function_call_output"
            | "custom_tool_call_output"
            | "reasoning" => Kind::Context,
            _ => return,
        };
        emit(message, role, endpoints, &local_time(at, zone), out);
    }
}

fn local_time(timestamp: Option<Timestamp>, zone: &TimeZone) -> String {
    timestamp
        .map(|ts| ts.to_zoned(zone.clone()).strftime("%H:%M:%S").to_string())
        .unwrap_or_default()
}

fn injected(text: &str) -> bool {
    let text = text.trim_start();
    let text = text.strip_prefix('#').map_or(text, str::trim_start);
    [
        "AGENTS.md instructions for ",
        "<instructions>",
        "<environment_context>",
        "<skills_instructions>",
        "<permissions instructions>",
        "<collaboration_mode>",
        "<system-reminder>",
        "<local-command-",
    ]
    .iter()
    .any(|prefix| {
        text.get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    })
}

// 只拆传输双方与正文头完全一致的信封。伪造的 Sender 不能借真正的端点冒充上级。
fn envelope<'a>(text: &'a str, from: &str, to: &str) -> Option<(&'a str, bool)> {
    let Some(rest) = text.strip_prefix("Message Type: ") else {
        return Some((text, false));
    };
    let mut lines = rest.splitn(5, '\n');
    let kind = lines.next()?.trim_end_matches('\r');
    let task = lines
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("Task name: ")?;
    let sender = lines
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("Sender: ")?;
    if sender != from
        || (task != from && task != to)
        || lines.next()?.trim_end_matches('\r') != "Payload:"
        || kind.is_empty()
        || !kind.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
    {
        return None;
    }
    Some((lines.next()?, kind == "FINAL_ANSWER"))
}

fn sensitive(value: &Value) -> bool {
    match value {
        Value::Object(_)
            if matches!(
                string(&value["type"]),
                "encrypted_content"
                    | "redacted_thinking"
                    | "image"
                    | "image_url"
                    | "input_image"
                    | "output_image"
                    | "document"
                    | "input_file"
                    | "file"
            ) =>
        {
            true
        }
        Value::Object(obj) => obj.iter().any(|(k, v)| {
            matches!(
                k.as_str(),
                "encrypted_content" | "signature" | "base64" | "image_url"
            ) || sensitive(v)
        }),
        Value::Array(items) => items.iter().any(sensitive),
        Value::String(text) => text.contains(";base64,") || text.contains("\"encrypted_content\""),
        _ => false,
    }
}

fn readable(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                if sensitive(item) {
                    return None;
                }
                match string(&item["type"]) {
                    "text" | "input_text" | "output_text" | "summary_text" => item["text"].as_str(),
                    _ => item.as_str(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ if sensitive(value) => String::new(),
        Value::String(text) => text.clone(),
        _ => value.to_string(),
    }
}

fn part(block: &Value, role: Kind) -> Option<(Kind, String)> {
    if !block["encrypted_content"].is_null() && block["type"] != "reasoning" {
        return Some((Kind::Encrypted, String::new()));
    }
    let content = match string(&block["type"]) {
        "text" | "input_text" | "output_text" | "summary_text" => {
            (role, block["text"].as_str()?.to_owned())
        }
        "thinking" => (Kind::Thinking, string(&block["thinking"]).to_owned()),
        "reasoning" => (Kind::Thinking, readable(&block["summary"])),
        "tool_use" | "function_call" | "custom_tool_call" => {
            let name = string(&block["name"]);
            let args = readable(block.get("arguments").unwrap_or(&block["input"]));
            (Kind::Tool, format!("{name}\n{args}"))
        }
        "tool_result" | "function_call_output" | "custom_tool_call_output" => (
            Kind::Result,
            readable(block.get("output").unwrap_or(&block["content"])),
        ),
        "encrypted_content" | "redacted_thinking" => (Kind::Encrypted, String::new()),
        "image" | "image_url" | "input_image" | "output_image" => (Kind::Context, "[image]".into()),
        "document" | "file" | "input_file" => (Kind::Context, "[file]".into()),
        _ => (role, block.as_str()?.to_owned()),
    };
    Some(content)
}

fn emit(
    message: &Value,
    role: Kind,
    endpoints: Option<(&str, &str)>,
    time: &str,
    out: &mut Window,
) {
    let channel = string(&message["channel"]);
    let phase = match (string(&message["phase"]), channel) {
        ("final_answer", _) | (_, "final") => Some(Phase::Final),
        ("commentary", _) | (_, "commentary") => Some(Phase::Progress),
        _ => None,
    };
    let content = if role == Kind::Context {
        message
    } else {
        &message["content"]
    };
    let blocks = content
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(content));
    let origins = message["internal_chat_message_metadata_passthrough"]["content_item_kinds"]
        .as_array()
        .filter(|kinds| kinds.len() == blocks.len());
    let mut encrypted = false;
    for (index, block) in blocks.iter().enumerate() {
        let Some((mut kind, value)) = part(block, role) else {
            continue;
        };
        if kind == Kind::Encrypted {
            if !encrypted {
                out.push(kind, None, "", time);
                encrypted = true;
            }
            continue;
        }
        if channel == "analysis" && kind == role {
            // 仅呈现显式公开的 reasoning.summary 或 Claude thinking 块，不挖掘隐藏通道。
            continue;
        }
        let mut text = value.as_str();
        let mut phase = phase;
        if kind == role
            && let Some((from, to)) = endpoints
        {
            let Some((body, final_answer)) = envelope(text, from, to) else {
                continue;
            };
            text = body;
            if final_answer {
                phase = Some(Phase::Final);
            }
        }
        let origin = origins.map_or("", |kinds| string(&kinds[index]));
        if origin.ends_with(".instructions")
            || origin == "environments.environment_context"
            || (kind == role && injected(text))
        {
            kind = Kind::Context;
        }
        if !matches!(
            kind,
            Kind::Main | Kind::Child | Kind::Assistant | Kind::User
        ) {
            phase = None;
        }
        out.push(kind, phase, text, time);
    }
}

pub(super) fn parse(tool: Tool, child: &str, parent: &str, head: &str, body: &str) -> Transcript {
    if child.is_empty() || parent.is_empty() || child == parent {
        return Transcript::default();
    }
    let mut lines = body.trim_start_matches('\u{feff}').lines();
    let mut codex = match tool {
        Tool::Codex => {
            let header = if head.is_empty() {
                lines.next()
            } else {
                head.lines().next()
            };
            let Some(identity) = header.and_then(|line| Codex::from_header(line, child, parent))
            else {
                return Transcript::default();
            };
            Some(identity)
        }
        Tool::Claude => None,
        _ => return Transcript::default(),
    };
    let zone = TimeZone::system();
    let mut out = Window {
        truncated: !head.is_empty(),
        ..Window::default()
    };
    for line in lines {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = timestamp(&row["timestamp"]);
        if let Some(state) = codex.as_mut() {
            state.record(child, &row, at, &zone, &mut out);
            continue;
        }
        // Claude 以已校验的父目录和 agent-<id>.jsonl 决定归属。旧记录可缺字段，不能矛盾。
        let message = &row["message"];
        let role = string(&row["type"]);
        if !matches!(role, "user" | "assistant")
            || !message.is_object()
            || (!row["sessionId"].is_null() && row["sessionId"] != parent)
            || (!row["parentSessionId"].is_null() && row["parentSessionId"] != parent)
            || (!row["agentId"].is_null() && row["agentId"] != child)
            || (!message["role"].is_null() && message["role"] != role)
            || row["isSidechain"] == false
            || row["isMeta"] == true
        {
            continue;
        }
        let kind = if role == "user" {
            Kind::User
        } else {
            Kind::Assistant
        };
        emit(message, kind, None, &local_time(at, &zone), &mut out);
    }
    Transcript {
        messages: out.rows.into(),
        truncated: out.truncated,
    }
}
