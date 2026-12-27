//! 后台扫描各来源历史记录并产出事件级用量与会话事实（不阻塞 UI，不估算未知用量）。
mod cache;

use super::{
    super::{
        adapters::{self, Kind},
        reader::{self, Entry},
    },
    timing::{self, ClaudeTimer, CodexTimer, Timing},
};
use crate::{
    model::{Language, Tool},
    provider::model_name,
};
use memchr::memmem::Finder;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const MAX_EVENTS: usize = 200_000;
const MAX_LINE: usize = 1024 * 1024;
const MAX_COUNT: u64 = 1_000_000_000_000;
const MAX_MODELS: usize = 512;
const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum SourceId {
    Codex,
    Claude,
    Adapter(Kind),
}

impl SourceId {
    pub(super) const FILTER_OPTIONS: [Self; 8] = [
        Self::Claude,
        Self::Codex,
        Self::Adapter(Kind::Gemini),
        Self::Adapter(Kind::OpenCode),
        Self::Adapter(Kind::Grok),
        Self::Adapter(Kind::Antigravity),
        Self::Adapter(Kind::Pi),
        Self::Adapter(Kind::Kimi),
    ];

    pub(super) fn from_entry(entry: &Entry) -> Self {
        match entry.adapter {
            Some(kind) => Self::Adapter(kind),
            None if entry.tool == Tool::Codex => Self::Codex,
            None => Self::Claude,
        }
    }

    pub(super) fn label(self, _lang: Language) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Adapter(kind) => kind.label(),
        }
    }

    pub(super) fn tool(self) -> Option<Tool> {
        match self {
            Self::Codex => Some(Tool::Codex),
            Self::Claude => Some(Tool::Claude),
            Self::Adapter(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct UsageEvent {
    pub timestamp_ms: i64,
    pub source: SourceId,
    pub entry_id: u64,
    pub native_id: String,
    pub session_title: String,
    pub project_path: Option<PathBuf>,
    pub project_key: String,
    pub model: String,
    /// `[uncached_input, output, cache_read, cache_creation]`
    pub tokens: [u64; 4],
    pub usage_complete: bool,
    /// 按日志时间戳估算；来源没有可用时间时为空。
    pub timing: Option<Timing>,
}

impl UsageEvent {
    pub(super) fn total_tokens(&self) -> u64 {
        self.tokens
            .into_iter()
            .fold(0u64, |acc, n| acc.saturating_add(n))
    }
}

#[derive(Clone, Debug)]
pub(super) struct SessionFact {
    pub entry_id: u64,
    pub source: SourceId,
    pub native_id: String,
    pub title: String,
    pub project_path: Option<PathBuf>,
    pub project_key: String,
    pub updated_ms: i64,
    pub message_count: usize,
    pub has_measured_usage: bool,
    pub total_tokens: u64,
}

#[derive(Clone, Debug)]
pub(super) struct AnalyticsDataset {
    pub events: Vec<UsageEvent>,
    pub sessions: Vec<SessionFact>,
    pub model_totals: BTreeMap<String, [u64; 4]>,
    pub scanned_at: jiff::Zoned,
    pub partial: bool,
    pub skipped: usize,
}

impl Default for AnalyticsDataset {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            sessions: Vec::new(),
            model_totals: BTreeMap::new(),
            scanned_at: jiff::Zoned::now(),
            partial: false,
            skipped: 0,
        }
    }
}

#[derive(Deserialize)]
struct NativeLine {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<Value>,
    #[serde(default, rename = "isSidechain")]
    side: bool,
    #[serde(default, rename = "isMeta")]
    meta: bool,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<NativeMessage>,
    payload: Option<NativeEvent>,
}

#[derive(Deserialize)]
struct NativeMessage {
    role: Option<String>,
    id: Option<String>,
    model: Option<String>,
    usage: Option<NativeCounts>,
}

#[derive(Deserialize)]
struct NativeEvent {
    #[serde(rename = "type")]
    kind: Option<String>,
    model: Option<String>,
    info: Option<NativeInfo>,
}

#[derive(Deserialize)]
struct NativeInfo {
    total_token_usage: Option<NativeCounts>,
    last_token_usage: Option<Value>,
}

#[derive(Deserialize)]
struct NativeCounts {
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

fn clean_model(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty() && model_name(s))
        .unwrap_or_default()
        .to_owned()
}

fn parse_ts_ms(value: Option<&Value>) -> Option<i64> {
    let val = value?;
    if let Some(s) = val.as_str() {
        return s
            .parse::<jiff::Timestamp>()
            .ok()
            .map(|t| t.as_millisecond());
    }
    let n = val.as_i64()?;
    if n <= 0 {
        return None;
    }
    if n < 100_000_000_000 {
        jiff::Timestamp::from_second(n)
            .ok()
            .map(|t| t.as_millisecond())
    } else {
        jiff::Timestamp::from_millisecond(n)
            .ok()
            .map(|t| t.as_millisecond())
    }
}

fn modified_ms(entry: &Entry) -> i64 {
    entry
        .file
        .modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// 没有记录工作目录的会话归到此键；界面按语言显示。
pub(super) const UNKNOWN_PROJECT: &str = "未知项目";

fn project_label(cwd: Option<&Path>, projects: &[(PathBuf, String)]) -> String {
    let Some(path) = cwd else {
        return UNKNOWN_PROJECT.into();
    };
    if let Some((_, name)) = projects
        .iter()
        .find(|(project_path, _)| reader::same_directory(path, project_path))
    {
        return name.clone();
    }
    let name = crate::model::folder_name(path);
    if name.is_empty() {
        path.display().to_string()
    } else {
        name
    }
}

fn add_model_totals(
    totals: &mut BTreeMap<String, [u64; 4]>,
    model: &str,
    tokens: [u64; 4],
    partial: &mut bool,
) {
    if totals.len() >= MAX_MODELS && !totals.contains_key(model) {
        *partial = true;
        return;
    }
    let slot = totals.entry(model.to_owned()).or_default();
    for (dst, n) in slot.iter_mut().zip(tokens) {
        match dst.checked_add(n) {
            Some(v) => *dst = v,
            None => *partial = true,
        }
    }
}

fn push_event(out: &mut Vec<UsageEvent>, event: UsageEvent, partial: &mut bool) {
    if out.len() >= MAX_EVENTS {
        *partial = true;
        return;
    }
    out.push(event);
}

fn skip_oversized(reader: &mut impl BufRead, current: &impl Fn() -> bool) {
    let mut buf = Vec::new();
    loop {
        if !current() {
            break;
        }
        buf.clear();
        let n = reader
            .take(MAX_LINE as u64)
            .read_until(b'\n', &mut buf)
            .unwrap_or(0);
        if n == 0 || buf.ends_with(b"\n") {
            break;
        }
    }
}

fn extract_codex(
    entry: &Entry,
    file: impl Read,
    title: &str,
    project_key: &str,
    fallback_ms: i64,
    out: &mut Vec<UsageEvent>,
    current: &impl Fn() -> bool,
) -> (bool, bool, u64) {
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut buf = Vec::new();
    let mut active_model = String::new();
    let mut last = [0u64; 3];
    let mut high = 0u64;
    let mut timer = CodexTimer::default();
    let context = Finder::new(b"turn_context");
    let counts = Finder::new(b"token_count");
    let mut partial = entry.partial;
    let mut measured = false;
    let mut total_tokens = 0u64;
    let mut line_idx = 0usize;
    let native_id = entry.native_id.clone().unwrap_or_default();

    loop {
        if !current() {
            return (true, measured, total_tokens);
        }
        buf.clear();
        let Ok(len) = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        else {
            partial = true;
            break;
        };
        if len == 0 {
            break;
        }
        if len > MAX_LINE {
            partial = true;
            if !buf.ends_with(b"\n") {
                skip_oversized(&mut reader, current);
            }
            line_idx += 1;
            continue;
        }
        let line = if line_idx == 0 {
            buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf)
        } else {
            &buf
        };
        line_idx += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        timer.observe(line);
        if context.find(line).is_none() && counts.find(line).is_none() {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<NativeLine>(line) else {
            partial = true;
            continue;
        };
        if record.meta || record.side {
            continue;
        }
        match record.kind.as_str() {
            "turn_context" => {
                active_model =
                    clean_model(record.payload.as_ref().and_then(|p| p.model.as_deref()));
            }
            "event_msg" => {
                let Some(event) = record
                    .payload
                    .filter(|e| e.kind.as_deref() == Some("token_count"))
                else {
                    continue;
                };
                let Some(info) = event.info else {
                    continue;
                };
                let last_request = info
                    .last_token_usage
                    .as_ref()
                    .and_then(timing::codex_counts);
                let Some(count) = info.total_token_usage else {
                    continue;
                };
                let now = [
                    count.input_tokens,
                    count.cached_input_tokens,
                    count.output_tokens,
                ];
                let next_high = count
                    .total_tokens
                    .unwrap_or_else(|| now[0].saturating_add(now[2]));
                if next_high <= high || next_high > 2 * MAX_COUNT || now == last {
                    continue;
                }
                if now
                    .iter()
                    .zip(last)
                    .any(|(&n, old)| n < old || n > MAX_COUNT)
                    || now[1] - last[1] > now[0] - last[0]
                {
                    partial = true;
                    continue;
                }
                let read = now[1] - last[1];
                let delta = [now[0] - last[0] - read, now[2] - last[2], read, 0];
                last = now;
                high = next_high;
                if delta == [0; 4] {
                    continue;
                }
                let (ts_ms, complete) = match parse_ts_ms(record.timestamp.as_ref()) {
                    Some(ts) => (ts, true),
                    None => {
                        partial = true;
                        (fallback_ms, false)
                    }
                };
                let timing = timer.finish(complete.then_some(ts_ms), last_request);
                measured = true;
                total_tokens = total_tokens.saturating_add(delta.into_iter().sum::<u64>());
                push_event(
                    out,
                    UsageEvent {
                        timestamp_ms: ts_ms,
                        source: SourceId::Codex,
                        entry_id: entry.id,
                        native_id: native_id.clone(),
                        session_title: title.to_owned(),
                        project_path: entry.cwd.clone(),
                        project_key: project_key.to_owned(),
                        model: active_model.clone(),
                        tokens: delta,
                        usage_complete: complete,
                        timing,
                    },
                    &mut partial,
                );
            }
            _ => {}
        }
    }
    (partial, measured, total_tokens)
}

fn extract_claude(
    entry: &Entry,
    file: impl Read,
    title: &str,
    project_key: &str,
    fallback_ms: i64,
    out: &mut Vec<UsageEvent>,
    current: &impl Fn() -> bool,
) -> (bool, bool, u64) {
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut buf = Vec::new();
    let mut messages = HashMap::<(String, Option<String>), (i64, String, [u64; 4], bool)>::new();
    let mut partial = entry.partial;
    let mut line_idx = 0usize;
    let mut timer = ClaudeTimer::default();
    let assistant = Finder::new(b"assistant");
    let usage = Finder::new(b"usage");
    let native_id = entry.native_id.clone().unwrap_or_default();

    loop {
        if !current() {
            return (true, false, 0);
        }
        buf.clear();
        let Ok(len) = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        else {
            partial = true;
            break;
        };
        if len == 0 {
            break;
        }
        if len > MAX_LINE {
            partial = true;
            if !buf.ends_with(b"\n") {
                skip_oversized(&mut reader, current);
            }
            line_idx += 1;
            continue;
        }
        let line = if line_idx == 0 {
            buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf)
        } else {
            &buf
        };
        line_idx += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        timer.observe(line);
        if usage.find(line).is_none() || assistant.find(line).is_none() {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<NativeLine>(line) else {
            partial = true;
            continue;
        };
        if record.meta || record.side || record.kind != "assistant" {
            continue;
        }
        let Some(message) = record
            .message
            .filter(|m| m.role.as_deref() == Some("assistant"))
        else {
            continue;
        };
        let Some(c) = message.usage else {
            continue;
        };
        let counts = [
            c.input_tokens,
            c.output_tokens,
            c.cache_read_input_tokens,
            c.cache_creation_input_tokens,
        ];
        if counts == [0; 4] || counts.iter().any(|&n| n > MAX_COUNT) {
            continue;
        }
        let label = clean_model(message.model.as_deref());
        let (ts_ms, complete) = match parse_ts_ms(record.timestamp.as_ref()) {
            Some(ts) => (ts, true),
            None => {
                partial = true;
                (fallback_ms, false)
            }
        };
        if let Some(id) = message.id.filter(|s| !s.is_empty()) {
            let key = (id, record.request_id);
            if key.0.len() > 512
                || key.1.as_ref().is_some_and(|r| r.len() > 512)
                || (messages.len() >= 100_000 && !messages.contains_key(&key))
            {
                partial = true;
                continue;
            }
            messages.insert(key, (ts_ms, label, counts, complete));
        } else {
            push_event(
                out,
                UsageEvent {
                    timestamp_ms: ts_ms,
                    source: SourceId::Claude,
                    entry_id: entry.id,
                    native_id: native_id.clone(),
                    session_title: title.to_owned(),
                    project_path: entry.cwd.clone(),
                    project_key: project_key.to_owned(),
                    model: label,
                    tokens: counts,
                    usage_complete: complete,
                    timing: None,
                },
                &mut partial,
            );
        }
    }

    let mut measured = !out.is_empty() && out.last().is_some_and(|e| e.entry_id == entry.id);
    let mut total_tokens = 0u64;
    for ((id, _), (ts_ms, model, tokens, complete)) in messages {
        measured = true;
        total_tokens = total_tokens.saturating_add(tokens.into_iter().sum::<u64>());
        push_event(
            out,
            UsageEvent {
                timestamp_ms: ts_ms,
                source: SourceId::Claude,
                entry_id: entry.id,
                native_id: native_id.clone(),
                session_title: title.to_owned(),
                project_path: entry.cwd.clone(),
                project_key: project_key.to_owned(),
                model,
                tokens,
                usage_complete: complete,
                timing: timer.timing(&id),
            },
            &mut partial,
        );
    }
    (partial, measured, total_tokens)
}

fn extract_gemini(
    entry: &Entry,
    title: &str,
    project_key: &str,
    fallback_ms: i64,
    out: &mut Vec<UsageEvent>,
) -> (bool, bool, u64) {
    if entry.file.size > MAX_JSON_BYTES {
        return (true, false, 0);
    }
    let Ok(file) = entry.file.open() else {
        return (true, false, 0);
    };
    let mut bytes = Vec::new();
    if file.take(MAX_JSON_BYTES).read_to_end(&mut bytes).is_err() {
        return (true, false, 0);
    }
    let Ok(root) =
        serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
    else {
        return (true, false, 0);
    };
    let Some(messages) = root["messages"].as_array() else {
        return (entry.partial, false, 0);
    };
    let native_id = entry.native_id.clone().unwrap_or_default();
    let mut partial = entry.partial;
    let mut measured = false;
    let mut total_tokens = 0u64;

    for msg in messages {
        let tokens = &msg["tokens"];
        if tokens.is_null() {
            continue;
        }
        let input = tokens["input"].as_u64().unwrap_or(0);
        let output = tokens["output"].as_u64().unwrap_or(0);
        let cached = tokens["cached"].as_u64().unwrap_or(0);
        let counts = [input.saturating_sub(cached), output, cached, 0];
        if counts == [0; 4] || counts.iter().any(|&n| n > MAX_COUNT) {
            continue;
        }
        let model = clean_model(msg["model"].as_str());
        let (ts_ms, complete) = match parse_ts_ms(msg.get("timestamp")) {
            Some(ts) => (ts, true),
            None => {
                partial = true;
                (fallback_ms, false)
            }
        };
        measured = true;
        total_tokens = total_tokens.saturating_add(counts.into_iter().sum::<u64>());
        push_event(
            out,
            UsageEvent {
                timestamp_ms: ts_ms,
                source: SourceId::Adapter(Kind::Gemini),
                entry_id: entry.id,
                native_id: native_id.clone(),
                session_title: title.to_owned(),
                project_path: entry.cwd.clone(),
                project_key: project_key.to_owned(),
                model,
                tokens: counts,
                usage_complete: complete,
                timing: None,
            },
            &mut partial,
        );
    }
    (partial, measured, total_tokens)
}

fn extract_antigravity(
    entry: &Entry,
    title: &str,
    project_key: &str,
    fallback_ms: i64,
    out: &mut Vec<UsageEvent>,
    current: &impl Fn() -> bool,
) -> (bool, bool, u64) {
    let Ok(file) = entry.file.open() else {
        return (true, false, 0);
    };
    let response = Finder::new(b"PLANNER_RESPONSE");
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::new();
    let mut steps = HashMap::<i64, (i64, String, [u64; 4], bool)>::new();
    let mut partial = entry.partial;
    let native_id = entry.native_id.clone().unwrap_or_default();

    loop {
        if !current() {
            return (true, false, 0);
        }
        buf.clear();
        let Ok(len) = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        else {
            partial = true;
            break;
        };
        if len == 0 {
            break;
        }
        if len > MAX_LINE {
            partial = true;
            if !buf.ends_with(b"\n") {
                skip_oversized(&mut reader, current);
            }
            continue;
        }
        if response.find(&buf).is_none() {
            continue;
        }
        let Ok(row) =
            serde_json::from_slice::<Value>(buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf))
        else {
            partial = true;
            continue;
        };
        if row["status"] != "DONE" || row["type"] != "PLANNER_RESPONSE" || row["source"] != "MODEL"
        {
            continue;
        }
        let src = if row["usage"].is_object() {
            &row["usage"]
        } else {
            &row
        };
        let input = src["input_tokens"].as_u64().unwrap_or(0);
        let output = src["output_tokens"].as_u64().unwrap_or(0);
        let cache_read = src["cache_read_tokens"]
            .as_u64()
            .or_else(|| src["cache_read_input_tokens"].as_u64())
            .unwrap_or(0);
        let cache_write = src["cache_creation_tokens"]
            .as_u64()
            .or_else(|| src["cache_creation_input_tokens"].as_u64())
            .unwrap_or(0);
        let counts = [input, output, cache_read, cache_write];
        if counts == [0; 4] || counts.iter().any(|&n| n > MAX_COUNT) {
            continue;
        }
        let model = clean_model(row["model"].as_str().or_else(|| src["model"].as_str()));
        let (ts_ms, complete) = match parse_ts_ms(
            row.get("timestamp")
                .or_else(|| row.get("created_at"))
                .or_else(|| row.get("time")),
        ) {
            Some(ts) => (ts, true),
            None => {
                partial = true;
                (fallback_ms, false)
            }
        };
        let step_key = row["step_index"]
            .as_i64()
            .unwrap_or(steps.len() as i64 + 1_000_000);
        steps.insert(step_key, (ts_ms, model, counts, complete));
    }

    let mut measured = false;
    let mut total_tokens = 0u64;
    for (_, (ts_ms, model, tokens, complete)) in steps {
        measured = true;
        total_tokens = total_tokens.saturating_add(tokens.into_iter().sum::<u64>());
        push_event(
            out,
            UsageEvent {
                timestamp_ms: ts_ms,
                source: SourceId::Adapter(Kind::Antigravity),
                entry_id: entry.id,
                native_id: native_id.clone(),
                session_title: title.to_owned(),
                project_path: entry.cwd.clone(),
                project_key: project_key.to_owned(),
                model,
                tokens,
                usage_complete: complete,
                timing: None,
            },
            &mut partial,
        );
    }
    (partial, measured, total_tokens)
}

fn extract_grok(
    entry: &Entry,
    title: &str,
    project_key: &str,
    fallback_ms: i64,
    out: &mut Vec<UsageEvent>,
    current: &impl Fn() -> bool,
) -> (bool, bool, u64) {
    let Ok(file) = entry.file.open() else {
        return (true, false, 0);
    };
    let usage = Finder::new(b"usage");
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::new();
    let mut partial = entry.partial;
    let mut measured = false;
    let mut total_tokens = 0u64;
    let native_id = entry.native_id.clone().unwrap_or_default();

    loop {
        if !current() {
            return (true, measured, total_tokens);
        }
        buf.clear();
        let Ok(len) = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        else {
            partial = true;
            break;
        };
        if len == 0 {
            break;
        }
        if len > MAX_LINE {
            partial = true;
            if !buf.ends_with(b"\n") {
                skip_oversized(&mut reader, current);
            }
            continue;
        }
        if usage.find(&buf).is_none() {
            continue;
        }
        let Ok(row) =
            serde_json::from_slice::<Value>(buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf))
        else {
            continue;
        };
        let usage = row
            .get("usage")
            .or_else(|| row.pointer("/message/usage"))
            .filter(|v| v.is_object());
        let Some(u) = usage else {
            continue;
        };
        let input = u["input_tokens"]
            .as_u64()
            .or_else(|| u["prompt_tokens"].as_u64())
            .unwrap_or(0);
        let output = u["output_tokens"]
            .as_u64()
            .or_else(|| u["completion_tokens"].as_u64())
            .unwrap_or(0);
        let cache_read = u["cache_read_input_tokens"]
            .as_u64()
            .or_else(|| u["cached_input_tokens"].as_u64())
            .unwrap_or(0);
        let cache_write = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        let counts = [input, output, cache_read, cache_write];
        if counts == [0; 4] || counts.iter().any(|&n| n > MAX_COUNT) {
            continue;
        }
        let model = clean_model(
            row["model"]
                .as_str()
                .or_else(|| row.pointer("/message/model").and_then(Value::as_str)),
        );
        let (ts_ms, complete) = match parse_ts_ms(
            row.get("timestamp")
                .or_else(|| row.get("created_at"))
                .or_else(|| row.get("time")),
        ) {
            Some(ts) => (ts, true),
            None => {
                partial = true;
                (fallback_ms, false)
            }
        };
        measured = true;
        total_tokens = total_tokens.saturating_add(counts.into_iter().sum::<u64>());
        push_event(
            out,
            UsageEvent {
                timestamp_ms: ts_ms,
                source: SourceId::Adapter(Kind::Grok),
                entry_id: entry.id,
                native_id: native_id.clone(),
                session_title: title.to_owned(),
                project_path: entry.cwd.clone(),
                project_key: project_key.to_owned(),
                model,
                tokens: counts,
                usage_complete: complete,
                timing: None,
            },
            &mut partial,
        );
    }
    (partial, measured, total_tokens)
}

pub(super) fn scan_dataset(
    entries: &[Entry],
    projects: &[(PathBuf, String)],
    cache_path: Option<&Path>,
    current: impl Fn() -> bool,
) -> AnalyticsDataset {
    collect_dataset(entries, projects, Input::Verified(cache_path), current).unwrap_or_default()
}

enum Input<'a> {
    Snapshot(&'a Path),
    Verified(Option<&'a Path>),
}

pub(super) fn restore_dataset(
    entries: &[Entry],
    projects: &[(PathBuf, String)],
    path: &Path,
    current: impl Fn() -> bool,
) -> Option<AnalyticsDataset> {
    collect_dataset(entries, projects, Input::Snapshot(path), current)
}

fn collect_dataset(
    entries: &[Entry],
    projects: &[(PathBuf, String)],
    input: Input<'_>,
    current: impl Fn() -> bool,
) -> Option<AnalyticsDataset> {
    let (cache_path, preview) = match input {
        Input::Snapshot(path) => (Some(path), true),
        Input::Verified(path) => (path, false),
    };
    let mut dataset = AnalyticsDataset::default();
    let mut cache = cache::EventCache::open(cache_path);
    let mut seen = HashSet::<(SourceId, String)>::new();
    let mut opencode_by_file = HashMap::<PathBuf, Vec<&Entry>>::new();
    let mut session_idx = HashMap::<u64, usize>::new();

    for entry in entries {
        if !current() {
            dataset.partial = true;
            break;
        }
        let source = SourceId::from_entry(entry);
        let native_id = entry.native_id.clone().unwrap_or_default();
        if !native_id.is_empty() && !seen.insert((source, native_id.clone())) {
            dataset.skipped += 1;
            continue;
        }
        let fallback_ms = modified_ms(entry);
        let pkey = project_label(entry.cwd.as_deref(), projects);
        let title = if entry.title.trim().is_empty() {
            "未命名会话".into()
        } else {
            entry.title.clone()
        };

        let mut measured = false;
        let mut total_tokens = 0u64;
        let event_start = dataset.events.len();

        match source {
            // 预览不能打开原件。两份缓存可能在不同时间写入，任何缺项都放弃整份预览。
            _ if preview => {
                let (partial, has_usage, total) = cache
                    .replay(entry, &title, &pkey, &mut dataset.events, &current)
                    .ok()?;
                dataset.partial |= partial;
                measured = has_usage;
                total_tokens = total;
            }
            SourceId::Codex | SourceId::Claude => {
                let Ok((partial, has_usage, total)) =
                    cache.scan(entry, &title, &pkey, &mut dataset.events, &current)
                else {
                    dataset.skipped += 1;
                    continue;
                };
                dataset.partial |= partial;
                measured = has_usage;
                total_tokens = total;
            }
            SourceId::Adapter(Kind::Gemini) => {
                let (p, m, t) =
                    extract_gemini(entry, &title, &pkey, fallback_ms, &mut dataset.events);
                dataset.partial |= p;
                measured = m;
                total_tokens = t;
            }
            SourceId::Adapter(Kind::Antigravity) => {
                let (p, m, t) = extract_antigravity(
                    entry,
                    &title,
                    &pkey,
                    fallback_ms,
                    &mut dataset.events,
                    &current,
                );
                dataset.partial |= p;
                measured = m;
                total_tokens = t;
            }
            SourceId::Adapter(Kind::Grok) => {
                let (p, m, t) = extract_grok(
                    entry,
                    &title,
                    &pkey,
                    fallback_ms,
                    &mut dataset.events,
                    &current,
                );
                dataset.partial |= p;
                measured = m;
                total_tokens = t;
            }
            SourceId::Adapter(kind @ (Kind::Pi | Kind::Omp | Kind::Kimi)) => {
                let Ok(file) = entry.file.open() else {
                    dataset.partial = true;
                    continue;
                };
                let parsed = match kind {
                    Kind::Kimi => crate::session_history::usage::extra::parse_kimi(file, &current),
                    _ => crate::session_history::usage::extra::parse_pi(file, &current),
                };
                match parsed {
                    Ok(extra) => {
                        dataset.partial |= entry.partial | extra.report.partial;
                        for ev in extra.events {
                            let (ts_ms, complete) = match ev.timestamp_ms {
                                Some(ts) => (ts, true),
                                None => {
                                    dataset.partial = true;
                                    (fallback_ms, false)
                                }
                            };
                            measured = true;
                            total_tokens =
                                total_tokens.saturating_add(ev.tokens.into_iter().sum::<u64>());
                            push_event(
                                &mut dataset.events,
                                UsageEvent {
                                    timestamp_ms: ts_ms,
                                    source,
                                    entry_id: entry.id,
                                    native_id: native_id.clone(),
                                    session_title: title.clone(),
                                    project_path: entry.cwd.clone(),
                                    project_key: pkey.clone(),
                                    model: ev.model,
                                    tokens: ev.tokens,
                                    usage_complete: complete,
                                    timing: None,
                                },
                                &mut dataset.partial,
                            );
                        }
                    }
                    Err(_) => dataset.partial = true,
                }
            }
            SourceId::Adapter(Kind::OpenCode) => {
                opencode_by_file
                    .entry(entry.file.path.clone())
                    .or_default()
                    .push(entry);
            }
            SourceId::Adapter(_) => {}
        }

        for ev in &dataset.events[event_start..] {
            add_model_totals(
                &mut dataset.model_totals,
                &ev.model,
                ev.tokens,
                &mut dataset.partial,
            );
        }

        let idx = dataset.sessions.len();
        session_idx.insert(entry.id, idx);
        dataset.sessions.push(SessionFact {
            entry_id: entry.id,
            source,
            native_id,
            title,
            project_path: entry.cwd.clone(),
            project_key: pkey,
            updated_ms: fallback_ms,
            message_count: entry.message_count,
            has_measured_usage: measured,
            total_tokens,
        });
    }

    for (_, group) in opencode_by_file {
        if !current() {
            dataset.partial = true;
            break;
        }
        let Some(first) = group.first() else {
            continue;
        };
        let Ok(raw_events) = adapters::read_opencode_usage(&first.file, &current) else {
            dataset.partial = true;
            continue;
        };
        let by_sid: HashMap<&str, usize> = group
            .iter()
            .filter_map(|e| {
                let sid = e.native_id.as_deref()?;
                let idx = *session_idx.get(&e.id)?;
                Some((sid, idx))
            })
            .collect();
        for raw in raw_events {
            let Some(&idx) = by_sid.get(raw.session_id.as_str()) else {
                continue;
            };
            let sess = &mut dataset.sessions[idx];
            let ts_ms = if raw.timestamp_ms > 0 {
                raw.timestamp_ms
            } else {
                dataset.partial = true;
                sess.updated_ms
            };
            let sum = raw.tokens.into_iter().sum::<u64>();
            sess.has_measured_usage = true;
            sess.total_tokens = sess.total_tokens.saturating_add(sum);
            add_model_totals(
                &mut dataset.model_totals,
                &raw.model,
                raw.tokens,
                &mut dataset.partial,
            );
            push_event(
                &mut dataset.events,
                UsageEvent {
                    timestamp_ms: ts_ms,
                    source: SourceId::Adapter(Kind::OpenCode),
                    entry_id: sess.entry_id,
                    native_id: sess.native_id.clone(),
                    session_title: sess.title.clone(),
                    project_path: sess.project_path.clone(),
                    project_key: sess.project_key.clone(),
                    model: raw.model,
                    tokens: raw.tokens,
                    usage_complete: raw.timestamp_ms > 0,
                    timing: Timing::total(raw.latency_ms),
                },
                &mut dataset.partial,
            );
        }
    }

    if preview {
        if !current() || dataset.sessions.is_empty() {
            return None;
        }
    } else if current() {
        cache.remember_adapters(entries, &dataset);
        cache.finish(&current);
    }
    dataset
        .events
        .sort_unstable_by(|a, b| b.timestamp_ms.cmp(&a.timestamp_ms));
    dataset.scanned_at = jiff::Zoned::now();
    Some(dataset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "合成 Codex 历史索引和用量统计计时"]
    fn benchmark_history_report() -> anyhow::Result<()> {
        measure_history(4, 1024)?;
        measure_history(512, 1)
    }

    fn measure_history(files: usize, outputs: usize) -> anyhow::Result<()> {
        use crate::session_history::cache;
        use std::time::Instant;

        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("logs");
        std::fs::create_dir(&root)?;
        let mut sources = reader::Sources::default();
        sources.set(Tool::Codex, Some(root.clone()));
        let catalog = tmp.path().join("catalog.bin");
        let events = tmp.path().join("events.bin");
        let body = "x".repeat(8192);
        let output = format!(
            r#"{{"timestamp":"2026-12-20T08:00:00Z","type":"response_item","payload":{{"type":"function_call_output","output":"{body}"}}}}"#
        );
        let log = [
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"test"}}"#,
            &format!("{output}\n").repeat(outputs),
            r#"{"timestamp":"2026-12-20T08:00:01Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"output_tokens":100}}}}"#,
        ].join("\n");
        for i in 0..files {
            std::fs::write(root.join(format!("{i}.jsonl")), &log)?;
        }
        eprintln!("{files} files, {} bytes", log.len() * files);
        for _ in 0..3 {
            let start = Instant::now();
            let mut restored = None;
            let index = cache::refresh(
                Some(&catalog),
                &sources,
                None,
                || true,
                |cached| {
                    let data = restore_dataset(&cached.entries, &[], &events, || true).unwrap();
                    assert_eq!(data.events.len(), files);
                    restored = Some(start.elapsed());
                },
                |_, _, _| {},
            );
            let indexed = start.elapsed();
            let data = scan_dataset(&index.entries, &[], Some(&events), || true);
            eprintln!(
                "preview {restored:?}, index {indexed:?}, total {:?}",
                start.elapsed()
            );
            assert_eq!(data.events.len(), files);
            assert_eq!(
                data.events
                    .iter()
                    .map(UsageEvent::total_tokens)
                    .sum::<u64>(),
                files as u64 * 1100
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "合成大日志扫描计时"]
    fn benchmark_usage_scan() {
        let dir = tempfile::tempdir().unwrap();
        let codex_path = dir.path().join("codex.jsonl");
        let body = "x".repeat(8192);
        let line = format!(
            r#"{{"timestamp":"2026-12-20T08:00:00Z","type":"response_item","payload":{{"type":"function_call_output","output":"{body}"}}}}"#
        );
        let mut log = format!("{line}\n").repeat(4096);
        log.push_str(r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"output_tokens":100}}}}"#);
        std::fs::write(&codex_path, log).unwrap();
        let metadata = std::fs::metadata(&codex_path).unwrap();
        let entry = Entry {
            adapter: None,
            id: 1,
            tool: Tool::Codex,
            title: "Codex Test".into(),
            when: String::new(),
            cwd: Some(dir.path().to_path_buf()),
            native_id: Some("cid-1".into()),
            parent_id: None,
            root_id: None,
            agent_count: 0,
            message_count: 2,
            partial: false,
            spans: std::sync::Arc::from([]),
            native_source: true,
            root: dir.path().to_path_buf(),
            file: reader::Candidate {
                path: codex_path.clone(),
                file_id: None,
                modified: metadata.modified().unwrap(),
                size: metadata.len(),
            },
        };

        for _ in 0..3 {
            let start = std::time::Instant::now();
            let data = scan_dataset(std::slice::from_ref(&entry), &[], None, || true);
            eprintln!("scan {:?} bytes in {:?}", metadata.len(), start.elapsed());
            assert_eq!(data.events.len(), 1);
            assert_eq!(data.events[0].total_tokens(), 1100);
        }
    }

    #[test]
    fn codex_high_watermark_and_claude_dedup() {
        let dir = tempfile::tempdir().unwrap();
        let codex_path = dir.path().join("codex.jsonl");
        let codex_lines = [
            json!({"type":"turn_context","payload":{"model":"gpt-5.4-codex"}}).to_string(),
            json!({"timestamp":"2026-12-20T08:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":200,"output_tokens":100}}}}).to_string(),
            // Duplicate lower snapshot must be ignored.
            json!({"timestamp":"2026-12-20T08:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":900,"cached_input_tokens":100,"output_tokens":80}}}}).to_string(),
            json!({"timestamp":"2026-12-21T09:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1600,"cached_input_tokens":500,"output_tokens":250}}}}).to_string(),
        ];
        std::fs::write(&codex_path, codex_lines.join("\n") + "\n").unwrap();
        let mut codex_out = Vec::new();
        let entry = Entry {
            adapter: None,
            id: 1,
            tool: Tool::Codex,
            title: "Codex Test".into(),
            when: String::new(),
            cwd: Some(dir.path().to_path_buf()),
            native_id: Some("cid-1".into()),
            parent_id: None,
            root_id: None,
            agent_count: 0,
            message_count: 2,
            partial: false,
            spans: std::sync::Arc::from([]),
            native_source: true,
            root: dir.path().to_path_buf(),
            file: reader::Candidate {
                path: codex_path.clone(),
                file_id: None,
                modified: UNIX_EPOCH,
                size: 0,
            },
        };
        let (p, m, total) = extract_codex(
            &entry,
            std::fs::File::open(&codex_path).unwrap(),
            "Codex Test",
            "proj",
            0,
            &mut codex_out,
            &|| true,
        );
        assert!(!p);
        assert!(m);
        assert_eq!(codex_out.len(), 2);
        assert_eq!(codex_out[0].tokens, [800, 100, 200, 0]);
        assert_eq!(codex_out[1].tokens, [300, 150, 300, 0]);
        assert_eq!(total, 1850);

        let claude_path = dir.path().join("claude.jsonl");
        let claude_lines = [
            json!({"timestamp":"2026-12-22T10:00:00Z","type":"assistant","requestId":"r1","message":{"id":"m1","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":20}}}).to_string(),
            json!({"timestamp":"2026-12-22T10:00:05Z","type":"assistant","requestId":"r1","message":{"id":"m1","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":10,"output_tokens":50,"cache_read_input_tokens":100,"cache_creation_input_tokens":20}}}).to_string(),
        ];
        std::fs::write(&claude_path, claude_lines.join("\n") + "\n").unwrap();
        let mut claude_out = Vec::new();
        let (p, m, total) = extract_claude(
            &Entry {
                id: 2,
                tool: Tool::Claude,
                ..entry
            },
            std::fs::File::open(&claude_path).unwrap(),
            "Claude Test",
            "proj",
            0,
            &mut claude_out,
            &|| true,
        );
        assert!(!p);
        assert!(m);
        assert_eq!(claude_out.len(), 1);
        assert_eq!(claude_out[0].tokens, [10, 50, 100, 20]);
        assert_eq!(total, 180);
    }

    #[test]
    fn gemini_and_unmeasured_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let gemini_path = dir.path().join("session.json");
        let body = json!({
            "sessionId": "gem-1",
            "messages": [
                {"timestamp":"2026-12-23T12:00:00Z","type":"gemini","model":"gemini-2.5-pro","tokens":{"input":500,"output":120,"cached":200}}
            ]
        });
        std::fs::write(&gemini_path, body.to_string()).unwrap();
        let meta = gemini_path.metadata().unwrap();
        let entry = Entry {
            adapter: Some(Kind::Gemini),
            id: 3,
            tool: Tool::Codex,
            title: "Gem".into(),
            when: String::new(),
            cwd: None,
            native_id: Some("gem-1".into()),
            parent_id: None,
            root_id: None,
            agent_count: 0,
            message_count: 1,
            partial: false,
            spans: std::sync::Arc::from([]),
            native_source: false,
            root: dir.path().to_path_buf(),
            file: reader::Candidate {
                path: gemini_path,
                file_id: None,
                modified: meta.modified().unwrap(),
                size: meta.len(),
            },
        };
        let mut out = Vec::new();
        let (p, m, total) = extract_gemini(&entry, "Gem", "未知项目", 0, &mut out);
        assert!(!p);
        assert!(m);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].tokens, [300, 120, 200, 0]);
        assert_eq!(total, 620);
    }
}
