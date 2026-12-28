use super::*;
use serde_json::Value;
use std::io::Read;

pub(super) fn string<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|k| v.get(*k)?.as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
}

fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .find_map(|k| v.get(*k).filter(|v| !v.is_null()))
        .unwrap_or(&Value::Null)
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn json(file: &Candidate, limit: u64) -> io::Result<Value> {
    if file.size > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.open()?.take(limit).read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}

fn id_dir(file: &Candidate, levels: usize) -> &str {
    file.path
        .ancestors()
        .nth(levels)
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn load_antigravity_summaries(
    root: &Path,
    workspaces: &mut HashMap<String, String>,
    current: &impl Fn() -> bool,
) {
    let db_path = root.join("conversation_summaries.db");
    let Ok(file) = candidate(&db_path) else {
        return;
    };
    let Ok(db) = sqlite::open(&file) else {
        return;
    };
    let _ = db.query(c"PRAGMA busy_timeout=100", None, current, |_| Ok(true));
    let sql = c"SELECT conversation_id, workspace_uris FROM conversation_summaries WHERE conversation_id <> '' LIMIT 50000";
    let _ = db.query(sql, None, current, |row| {
        let id = row.text(0);
        let id = id.trim();
        if id.is_empty() || id.len() > 512 {
            return Ok(true);
        }
        let Ok(Value::Array(uris)) = serde_json::from_str::<Value>(row.text(1).trim()) else {
            return Ok(true);
        };
        let mut resolved = None;
        for item in uris {
            let Some(raw) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let path = if raw.starts_with("file:") {
                url::Url::parse(raw)
                    .ok()
                    .and_then(|u| u.to_file_path().ok())
                    .map(|p| p.to_string_lossy().into_owned())
            } else {
                Some(raw.to_owned())
            };
            let Some(path) = path.filter(|p| !p.is_empty() && p.len() < 32768) else {
                continue;
            };
            if let Some(prev) = &resolved
                && !super::super::reader::same_directory(Path::new(prev), Path::new(&path))
            {
                resolved = None;
                break;
            }
            resolved = Some(path);
        }
        if let Some(path) = resolved {
            workspaces.insert(id.to_owned(), path);
        }
        Ok(true)
    });
}

#[derive(Default)]
pub(super) struct Context {
    deleted: std::collections::HashSet<String>,
    workspaces: HashMap<String, String>,
}

impl Context {
    pub(super) fn load(kind: Kind, root: &Path, current: &impl Fn() -> bool) -> io::Result<Self> {
        let mut ctx = Self::default();
        if kind == Kind::Antigravity {
            #[cfg(any(windows, target_os = "macos"))]
            load_antigravity_summaries(root, &mut ctx.workspaces, current);
        }
        let path = match kind {
            Kind::Kimi => root.join("session_index.jsonl"),
            Kind::Antigravity => root.join("history.jsonl"),
            _ => return Ok(ctx),
        };
        if !path.try_exists()? {
            return Ok(ctx);
        }
        let index = candidate(&path)?;
        if index.size > 64 * 1024 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let skipped = transcript::read_lines(&mut index.open()?, current, |_, bytes| {
            let Ok(row) = serde_json::from_slice::<Value>(bytes) else {
                return true;
            };
            let id = string(&row, &["sessionId", "session_id", "conversationId"]);
            if id.is_empty() || id.len() > 512 {
                return true;
            }
            let cwd = string(&row, &["workDir", "work_dir", "workspace", "cwd"]);
            if kind == Kind::Kimi {
                if row["deleted"] == true {
                    ctx.deleted.insert(id.to_string());
                    ctx.workspaces.remove(id);
                    return true;
                }
                if !string(&row, &["sessionDir", "session_dir"]).is_empty() && !cwd.is_empty() {
                    ctx.deleted.remove(id);
                }
            }
            if !cwd.is_empty() && cwd.len() < 32768 {
                ctx.workspaces.insert(id.to_owned(), cwd.to_owned());
            }
            true
        })?;
        if skipped {
            return Err(io::ErrorKind::InvalidData.into());
        }
        index.open()?;
        Ok(ctx)
    }
    pub(super) fn deleted(&self, file: &Candidate) -> bool {
        self.deleted.contains(id_dir(file, 3))
    }
    pub(super) fn metadata(
        &self,
        kind: Kind,
        file: &Candidate,
        data: &mut Conversation,
    ) -> io::Result<()> {
        let dir = file.path.parent().ok_or(io::ErrorKind::InvalidData)?;
        let meta = match kind {
            Kind::Kimi => Some(
                file.path
                    .ancestors()
                    .nth(3)
                    .ok_or(io::ErrorKind::InvalidData)?
                    .join("state.json"),
            ),
            Kind::Grok => Some(dir.join("summary.json")),
            Kind::Cline => ["task_metadata.json", "metadata.json"]
                .iter()
                .map(|s| dir.join(s))
                .find(|p| p.exists()),
            _ => None,
        };
        if let Some(path) = meta
            && (kind == Kind::Grok || path.try_exists()?)
        {
            let row = json(&candidate(&path)?, 2 * 1024 * 1024)?;
            for info in [&row["info"], &row] {
                let id = string(info, &["id", "sessionId", "session_id", "taskId"]);
                if !id.is_empty() {
                    data.id = id.to_owned();
                }
                let cwd = string(
                    info,
                    &[
                        "source_workspace_dir",
                        "prompt_display_cwd",
                        "workDir",
                        "work_dir",
                        "cwd",
                    ],
                );
                if !cwd.is_empty() {
                    data.cwd = cwd.to_owned();
                }
                let title = string(info, &["title", "generated_title", "summary", "task"]);
                if !title.is_empty() {
                    data.title = title.to_owned();
                }
            }
        }
        if self.deleted.contains(&data.id) {
            return Err(io::ErrorKind::NotFound.into());
        }
        if data.cwd.is_empty()
            && let Some(cwd) = self.workspaces.get(&data.id)
        {
            data.cwd = cwd.clone();
        }
        Ok(())
    }
}

fn text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_owned();
    }
    if let Some(parts) = v.as_array() {
        return parts
            .iter()
            .map(text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
    }
    match string(v, &["type"]) {
        "" | "text" | "input_text" | "output_text" | "text_delta" => {
            string(v, &["text", "content"]).to_owned()
        }
        _ => String::new(),
    }
}

pub(super) fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        _ => v.to_string(),
    }
}

fn timestamp(row: &Value) -> Option<Timestamp> {
    let value = first(row, &["timestamp", "createdAt", "created_at", "time"]);
    if let Some(s) = value.as_str() {
        return s.parse().ok();
    }
    epoch(value.as_i64()?)
}

pub(super) fn epoch(n: i64) -> Option<Timestamp> {
    if n < 100_000_000_000 {
        Timestamp::from_second(n).ok()
    } else {
        Timestamp::from_millisecond(n).ok()
    }
}

fn between<'a>(text: &'a str, begin: &str, end: &str) -> Option<&'a str> {
    text.split_once(begin)?
        .1
        .split_once(end)
        .map(|(s, _)| s.trim())
}

fn calls(data: &mut Conversation, time: Option<Timestamp>, requests: &Value) {
    for req in array(requests) {
        let call = req.get("function").unwrap_or(req);
        let name = string(call, &["name", "toolName", "tool_name"]);
        let args = display(first(call, &["arguments", "args", "input", "parameters"]));
        data.push(
            Role::Call,
            time,
            name,
            if args.is_empty() {
                name.to_owned()
            } else {
                args
            },
        );
    }
}

fn message(data: &mut Conversation, time: Option<Timestamp>, role: &str, body: &Value) {
    let role = match role {
        "user" | "human" => Role::User,
        "gemini" | "assistant" | "model" => Role::Assistant,
        "tool" | "toolResult" => Role::Result,
        _ => return,
    };
    data.push(role, time, "", text(body));
    for part in array(body) {
        match string(part, &["type"]) {
            "tool_use" | "toolCall" | "tool_call" => data.push(
                Role::Call,
                time,
                string(part, &["name"]),
                display(first(part, &["input", "arguments"])),
            ),
            "tool_result" => data.push(Role::Result, time, "", text(&part["content"])),
            _ => {}
        }
    }
}

fn whole(
    kind: Kind,
    file: &Candidate,
    data: &mut Conversation,
    current: &impl Fn() -> bool,
) -> io::Result<()> {
    let row = json(file, 24 * 1024 * 1024)?;
    if kind == Kind::Gemini && string(&row, &["sessionId", "projectHash"]).is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let id = string(&row, &["sessionId", "id"]);
    if !id.is_empty() {
        data.id = id.to_owned();
    }
    data.cwd = string(&row, &["workspaceDirectory", "cwd"]).to_owned();
    data.title = string(&row, &["title", "summary"]).to_owned();
    let records = if row.is_array() {
        &row
    } else {
        first(&row, &["messages", "history"])
    };
    for item in array(records) {
        if !current() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if data.full {
            break;
        }
        let msg = item.get("message").unwrap_or(item);
        let time = timestamp(item).or_else(|| timestamp(msg));
        message(data, time, string(msg, &["role", "type"]), &msg["content"]);
        calls(data, time, &msg["toolCalls"]);
        if kind == Kind::Cline
            && data.cwd.is_empty()
            && let Some(last) = data.messages.last()
            && let Some(cwd) = between(
                &last.text,
                "<current_working_directory>",
                "</current_working_directory>",
            )
        {
            data.cwd = cwd.to_owned();
        }
    }
    Ok(())
}

fn copilot(
    data: &mut Conversation,
    row: &Value,
    time: Option<Timestamp>,
    requested: &mut std::collections::HashSet<String>,
) {
    let d = &row["data"];
    match string(row, &["type"]) {
        "session.start" => {
            data.id = string(d, &["sessionId"]).to_owned();
            data.cwd = string(&d["context"], &["cwd"]).to_owned();
        }
        "user.message" => message(data, time, "user", &d["content"]),
        "assistant.message" => {
            message(data, time, "assistant", &d["content"]);
            calls(data, time, &d["toolRequests"]);
            for req in array(&d["toolRequests"]) {
                let id = string(req, &["toolCallId"]);
                if !id.is_empty() && id.len() <= 128 && requested.len() < 120_000 {
                    requested.insert(id.to_owned());
                }
            }
        }
        "tool.execution_start" if !requested.remove(string(d, &["toolCallId"])) => data.push(
            Role::Call,
            time,
            string(d, &["toolName"]),
            display(&d["arguments"]),
        ),
        "tool.execution_complete" => {
            let result = first(&d["result"], &["detailedContent", "content"]);
            data.push(
                if d["success"] == false {
                    Role::Error
                } else {
                    Role::Result
                },
                time,
                string(d, &["toolName"]),
                display(if result.is_null() {
                    &d["result"]
                } else {
                    result
                }),
            )
        }
        _ => {}
    }
}

fn antigravity(data: &mut Conversation, row: &Value, time: Option<Timestamp>) {
    if row["status"] != "DONE" {
        return;
    }
    let content = text(&row["content"]);
    match string(row, &["type"]) {
        "USER_INPUT" => data.push(
            Role::User,
            time,
            "",
            between(&content, "<USER_REQUEST>", "</USER_REQUEST>")
                .unwrap_or(&content)
                .to_owned(),
        ),
        "PLANNER_RESPONSE" if row["source"] == "MODEL" => {
            data.push(Role::Assistant, time, "", content)
        }
        _ => {}
    }
    calls(data, time, &row["tool_calls"]);
}

struct Truncated {
    index: usize,
    step: Option<i64>,
    source: String,
}

// 紧凑日志和完整日志按行对齐；任何超长行都会影响行号，宁可保留原文也不串行。
fn hydrate(
    file: &Candidate,
    data: &mut Conversation,
    targets: HashMap<usize, Truncated>,
    current: &impl Fn() -> bool,
) -> io::Result<()> {
    let Ok(full) = candidate(&file.path.with_file_name("transcript_full.jsonl")) else {
        data.partial = true;
        return Ok(());
    };
    let mut line = 0;
    let mut replacements = Vec::new();
    let mut bytes = data.bytes;
    let skipped = transcript::read_lines(&mut full.open()?, current, |offset, raw| {
        line += 1;
        if offset >= 128 * 1024 * 1024 {
            return false;
        }
        let Some(target) = targets.get(&line) else {
            return true;
        };
        let Ok(row) = serde_json::from_slice::<Value>(raw) else {
            return true;
        };
        if target.source != string(&row, &["source"]) || target.step != row["step_index"].as_i64() {
            return true;
        }
        let mut parsed = Conversation::default();
        antigravity(&mut parsed, &row, timestamp(&row));
        let Some(msg) = parsed.messages.into_iter().next() else {
            return true;
        };
        let prev = &data.messages[target.index];
        if msg.role == prev.role && bytes + msg.text.len() <= MAX_BYTES {
            bytes += msg.text.len();
            replacements.push((target.index, msg.text));
        }
        replacements.len() < targets.len()
    })?;
    if skipped || full.open().is_err() {
        data.partial = true;
        return Ok(());
    }
    data.partial |= replacements.len() != targets.len();
    for (index, body) in replacements {
        data.messages[index].text = body;
    }
    Ok(())
}

#[derive(Default)]
struct Stream {
    chunk: Option<(Role, Option<Timestamp>, String)>,
    prompt: Option<String>,
}

impl Stream {
    fn flush(&mut self, data: &mut Conversation) {
        if let Some((role, ts, s)) = self.chunk.take() {
            data.push(role, ts, "", s);
        }
    }
    fn append(&mut self, data: &mut Conversation, role: Role, time: Option<Timestamp>, s: &str) {
        if self.chunk.as_ref().is_some_and(|(r, _, _)| *r != role) {
            self.flush(data);
        }
        let (_, _, buffer) = self
            .chunk
            .get_or_insert_with(|| (role, time, String::new()));
        if buffer.len() + s.len() > MAX_BYTES {
            data.partial = true;
            data.full = true;
        } else {
            buffer.push_str(s);
        }
    }
    fn grok(&mut self, data: &mut Conversation, row: &Value, time: Option<Timestamp>) {
        let update = row["params"]
            .get("update")
            .or_else(|| row.get("update"))
            .unwrap_or(row);
        let content = &update["content"];
        let ty = string(update, &["sessionUpdate"]);
        if matches!(ty, "user_message_chunk" | "agent_message_chunk") {
            if content["_meta"].get("bash_command").is_some() {
                return;
            }
            self.append(
                data,
                if ty == "user_message_chunk" {
                    Role::User
                } else {
                    Role::Assistant
                },
                time,
                &text(content),
            );
            return;
        }
        self.flush(data);
        if matches!(ty, "tool_call" | "tool_call_update") {
            let result = ty == "tool_call_update";
            let body = display(first(
                update,
                if result {
                    &["rawOutput", "content", "status"]
                } else {
                    &["rawInput", "title"]
                },
            ));
            data.push(
                if result { Role::Result } else { Role::Call },
                time,
                string(update, &["title"]),
                body,
            );
        }
    }
    fn kimi(&mut self, data: &mut Conversation, row: &Value, time: Option<Timestamp>) {
        let d = row
            .get("payload")
            .or_else(|| row.get("data"))
            .unwrap_or(row);
        match string(row, &["type", "kind"]) {
            "config.update" => data.cwd = string(d, &["cwd"]).to_owned(),
            "turn.prompt" | "turn.steer" | "turn_begin" | "turn.begin" => {
                self.flush(data);
                let prompt = text(first(d, &["input", "userInput", "user_input", "content"]));
                self.prompt = Some(prompt.clone());
                data.push(Role::User, time, "", prompt);
            }
            "context.append_message" | "context.append" => {
                let msg = d.get("message").unwrap_or(d);
                let role = string(msg, &["role"]);
                if role == "user"
                    && self
                        .prompt
                        .take()
                        .is_some_and(|p| p == text(&msg["content"]))
                {
                    return;
                }
                if role == "assistant" && !text(&msg["content"]).is_empty() {
                    self.chunk = None;
                } else {
                    self.flush(data);
                }
                message(data, time, role, &msg["content"]);
            }
            "context.append_loop_event" => {
                let event = &d["event"];
                match string(event, &["type"]) {
                    "content.part" => {
                        self.append(data, Role::Assistant, time, &text(&event["part"]))
                    }
                    "tool.call" => {
                        self.flush(data);
                        data.push(
                            Role::Call,
                            time,
                            string(event, &["name"]),
                            display(&event["args"]),
                        );
                    }
                    "tool.result" => {
                        data.push(Role::Result, time, "", display(&event["result"]["output"]))
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

pub(super) fn decode(
    kind: Kind,
    file: &Candidate,
    current: &impl Fn() -> bool,
) -> io::Result<Conversation> {
    let id = match kind {
        Kind::Kimi | Kind::Antigravity => id_dir(file, 3),
        Kind::Cline | Kind::Grok | Kind::Copilot => id_dir(file, 1),
        _ => file
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    }
    .to_owned();
    let mut data = Conversation {
        id,
        ..Default::default()
    };
    if matches!(kind, Kind::Gemini | Kind::Kiro | Kind::Cline) {
        whole(kind, file, &mut data, current)?;
    } else {
        let mut stream = Stream::default();
        let mut requested = std::collections::HashSet::new();
        let mut truncated = HashMap::new();
        let mut line = 0;
        let limited = transcript::read_lines(&mut file.open()?, current, |offset, bytes| {
            line += 1;
            if offset >= 128 * 1024 * 1024 {
                data.partial = true;
                return false;
            }
            let Ok(row) = serde_json::from_slice::<Value>(
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
            ) else {
                data.partial |= !bytes.iter().all(u8::is_ascii_whitespace);
                return true;
            };
            let time = timestamp(&row);
            match kind {
                Kind::Pi | Kind::Omp if row["type"] == "session" => {
                    data.id = string(&row, &["id"]).to_owned();
                    data.title = string(&row, &["title"]).to_owned();
                    data.cwd = string(&row, &["cwd"]).to_owned();
                }
                Kind::Pi | Kind::Omp | Kind::Cursor => {
                    if matches!(kind, Kind::Pi | Kind::Omp) && row["type"] != "message" {
                        return true;
                    }
                    let msg = row.get("message").unwrap_or(&row);
                    let role = row["role"]
                        .as_str()
                        .unwrap_or_else(|| string(msg, &["role"]));
                    message(&mut data, time, role, &msg["content"]);
                }
                Kind::Copilot => copilot(&mut data, &row, time, &mut requested),
                Kind::Antigravity => {
                    let index = data.messages.len();
                    antigravity(&mut data, &row, time);
                    if let Some(msg) = data.messages.get(index)
                        && matches!(msg.role, Role::User | Role::Assistant)
                        && (msg.text.contains("<truncated ")
                            || array(&row["truncated_fields"])
                                .iter()
                                .any(|f| f == "content"))
                        && string(&row, &["source"]).len() < 128
                    {
                        truncated.insert(
                            line,
                            Truncated {
                                index,
                                step: row["step_index"].as_i64(),
                                source: string(&row, &["source"]).to_owned(),
                            },
                        );
                    }
                }
                Kind::Grok => stream.grok(&mut data, &row, time),
                Kind::Kimi => stream.kimi(&mut data, &row, time),
                _ => {}
            }
            !data.full
        })?;
        stream.flush(&mut data);
        data.partial |= limited;
        if !limited && !truncated.is_empty() {
            hydrate(file, &mut data, truncated, current)?;
        }
    }
    file.open()?;
    Ok(data)
}
