//! 只解析当前行。工具参数和结果作为本地文本展示，绝不执行命令或追随记录中的路径。
use super::LINE_LIMIT;
use crate::model::Tool;
use serde_json::Value;
use std::{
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
            "text" | "Text" | "input_text" | "output_text" => b["text"].as_str(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// 同一条 Codex 消息可能先落 user_message / agent_message，再写 item_completed。
// 仅合并相邻的异格式副本，连续发送相同内容仍保留两次。
#[derive(Default)]
pub(in crate::session_history) struct EventPair(Option<(bool, bool, String)>);

impl EventPair {
    pub(in crate::session_history) fn duplicate(
        &mut self,
        row: &Value,
        user: bool,
        text: &str,
    ) -> bool {
        let completed = row["payload"]["type"] == "item_completed";
        if let Some((prev, role, body)) = &self.0
            && *prev != completed
            && *role == user
            && body == text
        {
            self.0 = None;
            return true;
        }
        self.0 = Some((completed, user, text.to_owned()));
        false
    }
}

/// (用户消息、正文、是否为 Codex 的事件回退)。目录和阅读器共享过滤规则。
pub(in crate::session_history) fn dialogue(
    tool: Tool,
    record: &Value,
) -> Option<(bool, String, bool)> {
    if record["isMeta"] == true || record["isSidechain"] == true {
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
            let item = &payload["item"];
            match string(&payload["type"]) {
                "user_message" if payload["kind"].as_str().is_none_or(|v| v == "plain") => {
                    ("user", string(&payload["message"]).to_owned(), true)
                }
                "agent_message" => ("assistant", string(&payload["message"]).to_owned(), true),
                "item_completed" => {
                    let role = match string(&item["type"]) {
                        "UserMessage" => "user",
                        "AgentMessage" => "assistant",
                        _ => return None,
                    };
                    (role, body(&item["content"]), true)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let user = match role {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() || user && !super::super::parse::displayed(text) {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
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

/// 不把加密推理、原始系统配置或图片附件塞进列表。
pub(super) fn blocks(tool: Tool, record: &Value) -> Vec<Block> {
    let mut out = Vec::new();
    if record["isMeta"] == true || record["isSidechain"] == true {
        return out;
    }
    if let Some((user, text, fallback)) = dialogue(tool, record) {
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
