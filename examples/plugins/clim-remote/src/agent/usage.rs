//! 共享项目今日的 Codex 与 Claude Code 用量。计数规则与主程序的「今日项目用量」一致，
//! 只给出会话数和各模型的计数，不带路径、会话编号或正文。只在后台线程使用。
use jiff::Timestamp;
use memchr::memmem;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    ops::Range,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

const MAX_LINE: u64 = 1024 * 1024;
/// 会话头含整段系统提示，比普通行长得多。
const HEADER: u64 = 2 * 1024 * 1024;
const MAX_VISITS: usize = 20_000;
const MAX_DEPTH: usize = 4;
const MAX_MODELS: usize = 512;
const MAX_REPLIES: usize = 100_000;
const MAX_COUNT: u64 = 1_000_000_000_000;

/// 输入、输出、缓存命中、缓存写入。
type Rows = BTreeMap<String, [u64; 4]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Codex,
    Claude,
}

impl Tool {
    fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub sessions: usize,
    pub rows: Rows,
    /// 各工具的合计，与 `rows` 是同一批记录。
    pub tools: BTreeMap<&'static str, u64>,
    /// 有记录没读到或看不懂，数字可能偏少。
    pub partial: bool,
}

#[derive(Clone, Default)]
struct Counts {
    rows: Rows,
    partial: bool,
}

struct Seen {
    len: u64,
    modified: SystemTime,
    start: Timestamp,
    /// 会话开始时的目录，之后不会变。
    cwd: Option<PathBuf>,
    counts: Option<Counts>,
}

/// 没有变化的日志不重复读。只存在内存里。
#[derive(Default)]
pub struct Cache(Mutex<HashMap<PathBuf, Seen>>);

impl Cache {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Seen>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `roots` 是各工具存放会话的目录。取消时返回 `None`。
    pub fn today(
        &self,
        roots: &[(Tool, PathBuf)],
        project: &Path,
        day: &Range<Timestamp>,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Usage> {
        let mut usage = Usage::default();
        let Ok(project) = fs::canonicalize(project) else {
            usage.partial = true;
            return Some(usage);
        };
        let since = SystemTime::from(day.start);
        let mut logs = Vec::new();
        for (tool, root) in roots {
            usage.partial |= !collect(*tool, root, since, &mut logs, cancelled);
        }
        if cancelled() {
            return None;
        }
        let listed: HashSet<&PathBuf> = logs.iter().map(|(_, path)| path).collect();
        self.lock().retain(|path, _| listed.contains(path));
        let mut names = HashSet::new();
        for (tool, path) in &logs {
            if cancelled() {
                return None;
            }
            // 文件名里有会话编号，同名的是同一会话的副本。
            if names.contains(&path.file_name()) {
                continue;
            }
            match self.read(*tool, path, &project, day, cancelled) {
                Ok(None) => {}
                Ok(Some(counts)) => {
                    usage.partial |= counts.partial;
                    if counts.rows.is_empty() {
                        continue;
                    }
                    names.insert(path.file_name());
                    usage.sessions += 1;
                    for (model, tokens) in counts.rows {
                        let total: u64 = tokens.iter().sum();
                        if add(&mut usage.rows, model, tokens) {
                            *usage.tools.entry(tool.id()).or_default() += total;
                        } else {
                            usage.partial = true;
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => return None,
                Err(_) => usage.partial = true,
            }
        }
        Some(usage)
    }

    /// 不属于该项目时返回 `None`。
    fn read(
        &self,
        tool: Tool,
        path: &Path,
        project: &Path,
        day: &Range<Timestamp>,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<Option<Counts>> {
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        let (len, modified) = (meta.len(), meta.modified()?);
        let (mut cwd, mut counts) = (None, None);
        if let Some(seen) = self.lock().get(path)
            && seen.len <= len
        {
            cwd.clone_from(&seen.cwd);
            if (seen.len, seen.modified, seen.start) == (len, modified, day.start) {
                counts.clone_from(&seen.counts);
            }
        }
        if cwd.is_none() {
            cwd = origin(tool, &file)?;
            io::Seek::rewind(&mut file)?;
        }
        let ours = cwd
            .as_ref()
            .and_then(|cwd| fs::canonicalize(cwd).ok())
            .is_some_and(|cwd| cwd == project);
        if ours && counts.is_none() {
            // 只读到取大小时的位置，之后写入的留给下一次。
            counts = Some(count(tool, file.take(len), day, cancelled)?);
        }
        let result = counts.clone().filter(|_| ours);
        self.lock().insert(
            path.to_owned(),
            Seen {
                len,
                modified,
                start: day.start,
                cwd,
                counts,
            },
        );
        Ok(result)
    }
}

/// 收集 `since` 之后写过的日志。没有该目录说明没用过这个工具，不算缺失；其他读不全时返回假。
fn collect(
    tool: Tool,
    root: &Path,
    since: SystemTime,
    out: &mut Vec<(Tool, PathBuf)>,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    if !root.exists() {
        return true;
    }
    let mut complete = true;
    let mut visits = 0;
    let mut stack = vec![(root.to_owned(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            complete = false;
            continue;
        };
        for entry in entries {
            visits += 1;
            if visits > MAX_VISITS || cancelled() {
                return false;
            }
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let path = entry.path();
            // Windows 上文件仍被打开时，目录里列出的时间可能是旧的，要逐个查。
            let Ok(meta) = fs::symlink_metadata(&path) else {
                complete = false;
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if meta.is_dir() {
                let skipped = name.starts_with('.')
                    || matches!(&*name, "node_modules" | "subagents" | "tool-results");
                if !skipped && depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if meta.is_file()
                && name.ends_with(".jsonl")
                && meta.modified().is_ok_and(|at| at >= since)
            {
                out.push((tool, path));
            }
        }
    }
    complete
}

fn add(rows: &mut Rows, model: String, tokens: [u64; 4]) -> bool {
    if tokens == [0; 4] {
        return true;
    }
    if tokens.iter().any(|&n| n > MAX_COUNT)
        || (rows.len() >= MAX_MODELS && !rows.contains_key(&model))
    {
        return false;
    }
    for (slot, n) in rows.entry(model).or_default().iter_mut().zip(tokens) {
        *slot = slot.saturating_add(n);
    }
    true
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<serde_json::Value>,
    cwd: Option<String>,
    #[serde(default, rename = "isSidechain")]
    side: bool,
    #[serde(default, rename = "isMeta")]
    meta: bool,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<Message>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Message {
    role: Option<String>,
    id: Option<String>,
    model: Option<String>,
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Tokens {
    total_tokens: Option<u64>,
    input_tokens: u64,
    output_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
}

/// 会话开始时所在的目录。
fn origin(tool: Tool, file: &File) -> io::Result<Option<PathBuf>> {
    let mut reader = BufReader::new(file.take(HEADER));
    let mut buffer = Vec::new();
    // Claude 首条消息之前的附件记录也带目录，消息太长读不到时用它。
    let mut fallback = None;
    loop {
        buffer.clear();
        if reader.read_until(b'\n', &mut buffer)? == 0 {
            return Ok(fallback);
        }
        let Ok(line) = serde_json::from_slice::<Line>(&buffer) else {
            continue;
        };
        match (tool, line.kind.as_str()) {
            (Tool::Codex, "session_meta" | "turn_context") => {
                if let Some(cwd) = line.payload.and_then(|p| p.cwd) {
                    return Ok(Some(cwd.into()));
                }
            }
            (Tool::Claude, kind) if !line.side => {
                let Some(cwd) = line.cwd.map(PathBuf::from) else {
                    continue;
                };
                if !line.meta && matches!(kind, "user" | "assistant") {
                    return Ok(Some(cwd));
                }
                fallback.get_or_insert(cwd);
            }
            _ => {}
        }
    }
}

fn model_name(value: Option<String>) -> String {
    let valid = |name: &String| {
        name.len() <= 512
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_./:+@[]".contains(c))
    };
    value.filter(valid).unwrap_or_default()
}

/// 会话内的消息编号与请求编号。
type ReplyId = (String, Option<String>);

fn count(
    tool: Tool,
    input: impl Read,
    day: &Range<Timestamp>,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<Counts> {
    let mut counts = Counts::default();
    let mut reader = BufReader::with_capacity(128 * 1024, input);
    let mut buffer = Vec::new();
    // Codex 记的是累计值，今天的用量要减去之前的。
    let (mut last, mut high, mut active) = ([0u64; 3], 0, String::new());
    // Claude 一个回复可多次上报，以最后一次为准。
    let mut replies: HashMap<ReplyId, (String, [u64; 4], bool)> = HashMap::new();
    let has = |line: &[u8], needle: &str| memmem::find(line, needle.as_bytes()).is_some();
    loop {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        buffer.clear();
        if (&mut reader)
            .take(MAX_LINE)
            .read_until(b'\n', &mut buffer)?
            == 0
        {
            break;
        }
        if !buffer.ends_with(b"\n") {
            if (buffer.len() as u64) < MAX_LINE {
                // 最后一行还没写完，下次再读。
                break;
            }
            let head = &buffer[..256];
            counts.partial |= match tool {
                Tool::Codex => has(head, "\"event_msg\"") || has(head, "\"turn_context\""),
                Tool::Claude => has(&buffer, "\"type\":\"assistant\""),
            };
            reader.skip_until(b'\n')?;
            continue;
        }
        // 先按文字筛选，绝大多数行不必解析。
        let relevant = match tool {
            Tool::Codex => has(&buffer, "\"token_count\"") || has(&buffer, "\"turn_context\""),
            Tool::Claude => has(&buffer, "\"usage\""),
        };
        if !relevant {
            continue;
        }
        let Ok(line) = serde_json::from_slice::<Line>(&buffer) else {
            counts.partial = true;
            continue;
        };
        if line.meta || line.side {
            continue;
        }
        let stamp = line.timestamp.as_ref().and_then(|value| value.as_str());
        let stamp = stamp.and_then(|text| text.parse::<Timestamp>().ok());
        match (tool, line.kind.as_str()) {
            (Tool::Codex, "turn_context") => {
                active = model_name(line.payload.and_then(|p| p.model))
            }
            (Tool::Codex, "event_msg") => {
                let Some(total) = line
                    .payload
                    .filter(|p| p.kind.as_deref() == Some("token_count"))
                    .and_then(|p| p.info?.total_token_usage)
                else {
                    continue;
                };
                let now = [
                    total.input_tokens,
                    total.cached_input_tokens,
                    total.output_tokens,
                ];
                let sum = total
                    .total_tokens
                    .unwrap_or_else(|| now[0].saturating_add(now[2]));
                if sum <= high || sum > 2 * MAX_COUNT || now == last {
                    continue;
                }
                if now.iter().zip(last).any(|(&n, old)| n < old)
                    || now[1] - last[1] > now[0] - last[0]
                {
                    counts.partial = true;
                    continue;
                }
                let read = now[1] - last[1];
                let tokens = [now[0] - last[0] - read, now[2] - last[2], read, 0];
                (last, high) = (now, sum);
                counts.partial |= stamp.is_none();
                if stamp.is_some_and(|at| day.contains(&at)) {
                    counts.partial |= !add(&mut counts.rows, active.clone(), tokens);
                }
            }
            (Tool::Claude, "assistant") => {
                let Some(message) = line
                    .message
                    .filter(|m| m.role.as_deref() == Some("assistant"))
                else {
                    continue;
                };
                let Some(used) = message.usage else { continue };
                let tokens = [
                    used.input_tokens,
                    used.output_tokens,
                    used.cache_read_input_tokens,
                    used.cache_creation_input_tokens,
                ];
                let model = model_name(message.model);
                counts.partial |= stamp.is_none();
                let today = stamp.is_some_and(|at| day.contains(&at));
                match message.id.filter(|id| !id.is_empty()) {
                    Some(id) => {
                        let key = (id, line.request_id);
                        if replies.len() >= MAX_REPLIES && !replies.contains_key(&key) {
                            counts.partial = true;
                        } else {
                            replies.insert(key, (model, tokens, today));
                        }
                    }
                    None if today => counts.partial |= !add(&mut counts.rows, model, tokens),
                    None => {}
                }
            }
            _ => {}
        }
    }
    for (model, tokens, today) in replies.into_values() {
        if today {
            counts.partial |= !add(&mut counts.rows, model, tokens);
        }
    }
    Ok(counts)
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
