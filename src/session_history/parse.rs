//! JSONL 投影：提取用户/助手消息与原生会话元数据，跳过工具调用、工具结果和思考过程。
use crate::model::Tool;
use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use std::{collections::VecDeque, fmt, path::PathBuf};

const MAX_LINE: usize = super::transcript::LINE_LIMIT;
const MAX_TURNS: usize = 120;
const MAX_TEXT: usize = 4_096;

pub(super) struct Turn {
    pub user: bool,
    pub text: String,
}

#[derive(Default)]
pub(super) struct Conversation {
    pub cwd: Option<PathBuf>,
    pub branch: Option<String>,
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
    branch: Option<String>,
    git_branch: Option<String>,
    #[serde(rename = "gitBranch")]
    git_branch_camel: Option<String>,
    context: Option<Context>,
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
struct Context {
    branch: Option<String>,
    git_branch: Option<String>,
    #[serde(rename = "gitBranch")]
    git_branch_camel: Option<String>,
    git: Option<GitMeta>,
}

#[derive(Deserialize)]
struct GitMeta {
    branch: Option<String>,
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
    git: Option<GitMeta>,
    message: Option<String>,
    #[serde(default)]
    content: Text,
}

fn sanitize_branch(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty()
        || s.len() > 160
        || s.eq_ignore_ascii_case("HEAD")
        || s.chars().any(char::is_control)
    {
        return None;
    }
    Some(s.to_owned())
}

fn extract_branch(record: &Record) -> Option<String> {
    [
        record.git_branch_camel.as_deref(),
        record.git_branch.as_deref(),
        record.branch.as_deref(),
        record.context.as_ref().and_then(|c| {
            c.git_branch_camel
                .as_deref()
                .or(c.git_branch.as_deref())
                .or(c.branch.as_deref())
                .or_else(|| c.git.as_ref().and_then(|g| g.branch.as_deref()))
        }),
        record
            .payload
            .as_ref()
            .and_then(|p| p.git.as_ref().and_then(|g| g.branch.as_deref())),
        record
            .message
            .as_ref()
            .and_then(|m| m.git.as_ref().and_then(|g| g.branch.as_deref())),
    ]
    .into_iter()
    .find_map(sanitize_branch)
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

fn displayed(body: &str) -> bool {
    let body = body.trim_start();
    !body.is_empty()
        && ![
            "# AGENTS.md instructions",
            "<environment_context>",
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
    parse_with_limit(tool, bytes, current, MAX_TEXT)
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
    let mut data = parse_with_limit(tool, bytes, current, 64 * 1024);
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

pub(super) struct HeaderScanner {
    tool: Tool,
    max_text: usize,
    allow_sidechain: bool,
    data: Conversation,
    events: VecDeque<Turn>,
    event_limit: bool,
    lines: usize,
}

impl HeaderScanner {
    fn with_options(tool: Tool, max_text: usize, allow_sidechain: bool) -> Self {
        Self {
            tool,
            max_text,
            allow_sidechain,
            data: Conversation::default(),
            events: VecDeque::new(),
            event_limit: false,
            lines: 0,
        }
    }

    pub(super) fn has_core_metadata(&self) -> bool {
        self.data.cwd.is_some()
            && self.data.identity.value().is_some()
            && (!self.data.turns.is_empty() || !self.events.is_empty())
    }

    pub(super) fn feed(&mut self, line: &[u8]) -> bool {
        let line = if self.lines == 0 {
            line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)
        } else {
            line
        };
        if self.lines >= 32768 {
            self.data.limited = true;
            return false;
        }
        self.lines += 1;
        if line.len() > MAX_LINE {
            self.data.limited = true;
            return true;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            return true;
        }
        let Ok(record) = serde_json::from_slice::<Record>(line) else {
            self.data.malformed += 1;
            return true;
        };
        if record.meta || (!self.allow_sidechain && record.side) {
            return true;
        }
        if self.data.branch.is_none() {
            self.data.branch = extract_branch(&record);
        }
        let msg = match (self.tool, record.kind.as_str()) {
            (Tool::Claude, "user" | "assistant") => {
                let Some(msg) = record.message else {
                    return true;
                };
                if msg.role.as_deref() != Some(record.kind.as_str()) {
                    return true;
                }
                if self.data.cwd.is_none() {
                    self.data.cwd = record.cwd.map(PathBuf::from);
                }
                self.data.identity.observe(record.session_id.as_deref());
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
                                if self
                                    .data
                                    .model_provider
                                    .as_deref()
                                    .is_none_or(|old| old == id) =>
                            {
                                self.data.model_provider = Some(id.to_owned());
                            }
                            _ => self.data.identity.reject(),
                        }
                    }
                    if self.data.identity.value().is_none()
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
                            self.data.identity.reject();
                        } else {
                            self.data.parent_id = parent.map(str::to_owned);
                        }
                    }
                    self.data
                        .identity
                        .observe(record.payload.as_ref().and_then(|p| p.id.as_deref()));
                }
                if self.data.cwd.is_none() {
                    self.data.cwd = record.payload.and_then(|p| p.cwd).map(PathBuf::from);
                }
                return true;
            }
            (Tool::Codex, "response_item") => {
                let Some(msg) = record
                    .payload
                    .filter(|p| p.kind.as_deref() == Some("message"))
                else {
                    return true;
                };
                msg
            }
            (Tool::Codex, "event_msg") => {
                let Some(event) = record.payload else {
                    return true;
                };
                let user = match event.kind.as_deref() {
                    Some("user_message") => true,
                    Some("agent_message") => false,
                    _ => return true,
                };
                if let Some(body) = event.message {
                    append(
                        &mut self.events,
                        user,
                        body,
                        &mut self.event_limit,
                        self.max_text,
                    );
                }
                return true;
            }
            _ => return true,
        };
        let user = match msg.role.as_deref() {
            Some("user") => true,
            Some("assistant") => false,
            _ => return true,
        };
        append(
            &mut self.data.turns,
            user,
            msg.content.0,
            &mut self.data.limited,
            self.max_text,
        );
        true
    }

    pub(super) fn finish(mut self) -> Conversation {
        // Codex 常同时写 response_item 和 event_msg；后者仅供缺少正式消息的旧记录使用。
        if self.data.turns.is_empty() {
            self.data.turns = self.events;
            self.data.limited |= self.event_limit;
        }
        self.data
    }
}

pub(super) fn parse_stream(
    tool: Tool,
    file: &mut std::fs::File,
    head_limit: u64,
    current: &impl Fn() -> bool,
) -> std::io::Result<Conversation> {
    parse_stream_ex(tool, file, head_limit, false, current)
}

pub(super) fn parse_stream_ex(
    tool: Tool,
    file: &mut std::fs::File,
    head_limit: u64,
    allow_sidechain: bool,
    current: &impl Fn() -> bool,
) -> std::io::Result<Conversation> {
    use std::io::Seek;
    const STREAM_CAP: u64 = 16 * 1024 * 1024;
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
    file.rewind()?;
    let mut scanner = HeaderScanner::with_options(tool, MAX_TEXT, allow_sidechain);
    let mut stopped_early = false;
    let mut extra_lines = 0usize;
    let limited = super::transcript::read_lines(file, current, |start, line| {
        let end = start + line.len() as u64;
        if start >= head_limit
            && (extra_lines >= 64 || end > STREAM_CAP || scanner.has_core_metadata())
        {
            stopped_early = true;
            return false;
        }
        if start >= head_limit {
            extra_lines += 1;
        }
        if !scanner.feed(line) {
            stopped_early = true;
            return false;
        }
        if end >= head_limit
            && end < file_len
            && (scanner.has_core_metadata() || extra_lines >= 64 || end >= STREAM_CAP)
        {
            stopped_early = true;
            return false;
        }
        true
    })?;
    let mut conv = scanner.finish();
    conv.limited |= limited || stopped_early;
    Ok(conv)
}

fn parse_with_limit(
    tool: Tool,
    bytes: &[u8],
    current: impl Fn() -> bool,
    max_text: usize,
) -> Conversation {
    let mut scanner = HeaderScanner::with_options(tool, max_text, false);
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for (i, line) in bytes.split(|&b| b == b'\n').enumerate() {
        if i % 128 == 0 && !current() {
            break;
        }
        if !scanner.feed(line) {
            break;
        }
    }
    scanner.finish()
}
