//! 只处理用户所选历史中的计数。绝不从文本长度推测用量。
use super::reader::{self, Candidate, Entry};
use crate::model::Tool;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
};

mod cache;
pub(crate) mod extra;
#[cfg(test)]
#[path = "usage/tests.rs"]
mod integration;
mod stream;
mod tools;
pub(crate) use cache::{
    LinkedSample, agent_sample, linked_extra_sample, linked_remote_sample, linked_sample,
};

const MAX_MODELS: usize = 512;
const MAX_COUNT: u64 = 1_000_000_000_000;

#[derive(Default, Clone)]
pub(crate) struct ProjectTotals {
    pub sessions: usize,
    pub rows: BTreeMap<String, [u64; 4]>,
}

#[derive(Default, Clone)]
pub(crate) struct Report {
    pub activity: [u64; 3],
    pub tools: tools::ToolCalls,
    pub projects: HashMap<std::path::PathBuf, ProjectTotals>,
    pub changes: Vec<String>,
    pub trend: Vec<u64>,
    pub active_model: String,
    pub effort: Option<String>,
    /// 当前上下文与窗口上限；日志和内置表都没有上限时为 None。
    pub context: Option<(u64, Option<u64>)>,
    pub by_tool: [u64; 2],
    pub rows: BTreeMap<String, [u64; 4]>,
    pub counted: usize,
    pub skipped: usize,
    pub no_usage: usize,
    pub partial: bool,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<serde_json::Value>,
    #[serde(default, rename = "isSidechain")]
    side: bool,
    #[serde(default, rename = "isMeta")]
    meta: bool,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    effort: Option<serde_json::Value>,
    context_window: Option<serde_json::Value>,
    model_context_window: Option<serde_json::Value>,
    message: Option<Message>,
    payload: Option<Event>,
}
#[derive(Deserialize)]
struct Message {
    role: Option<String>,
    id: Option<String>,
    model: Option<String>,
    context_window: Option<serde_json::Value>,
    model_context_window: Option<serde_json::Value>,
    usage: Option<Counts>,
}
#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: Option<String>,
    model: Option<String>,
    effort: Option<serde_json::Value>,
    info: Option<Info>,
}
#[derive(Deserialize)]
struct Info {
    model_context_window: Option<serde_json::Value>,
    last_token_usage: Option<serde_json::Value>,
    total_token_usage: Option<Counts>,
}
#[derive(Deserialize)]
struct Counts {
    context_window: Option<serde_json::Value>,
    context_window_size: Option<serde_json::Value>,
    model_context_window: Option<serde_json::Value>,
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

pub(crate) fn add(total: &mut [u64; 4], more: [u64; 4]) -> bool {
    let mut valid = true;
    for (token, n) in total.iter_mut().zip(more) {
        if let Some(value) = token.checked_add(n) {
            *token = value;
        } else {
            valid = false;
        }
    }
    valid
}

// 同一轮可能同时写入旧版消息事件和新版 item_completed，且分两次采样读到。
// 每个角色按两种格式中的较大值累计，不保存消息正文。
#[derive(Default, Clone)]
struct CodexMessages {
    legacy: [u64; 2],
    completed: [u64; 2],
}

impl CodexMessages {
    fn count(&mut self, activity: &mut [u64; 3], role: usize, completed: bool) {
        let (current, other) = if completed {
            (&mut self.completed, &self.legacy)
        } else {
            (&mut self.legacy, &self.completed)
        };
        current[role] += 1;
        if current[role] > other[role] {
            activity[role] += 1;
        }
    }
}

impl Report {
    fn set_context(&mut self, used: u64, limit: Option<u64>) {
        if used > 0 && used <= MAX_COUNT {
            self.context = Some((used, limit.filter(|&n| n >= used)));
        }
    }

    fn activity(
        &mut self,
        tool: Tool,
        record: &Line,
        line: &[u8],
        seen: &mut HashSet<String>,
        messages: &mut CodexMessages,
    ) {
        let event = record.payload.as_ref();
        match (
            tool,
            record.kind.as_str(),
            event.and_then(|entry| entry.kind.as_deref()),
        ) {
            (Tool::Codex, "event_msg", Some("task_started")) => *messages = Default::default(),
            (Tool::Codex, "event_msg", Some("user_message")) => {
                messages.count(&mut self.activity, 0, false);
            }
            (Tool::Codex, "event_msg", Some("agent_message")) => {
                messages.count(&mut self.activity, 1, false);
            }
            (
                Tool::Codex,
                "response_item" | "event_msg",
                Some(
                    "function_call"
                    | "custom_tool_call"
                    | "web_search_call"
                    | "item_completed"
                    | "mcp_tool_call_begin"
                    | "mcp_tool_call_end",
                ),
            ) => {
                let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
                    return;
                };
                let payload = &value["payload"];
                let item = &payload["item"];
                if record.kind == "event_msg"
                    && payload["type"] == "item_completed"
                    && let Some(kind @ ("UserMessage" | "AgentMessage")) = item["type"].as_str()
                {
                    if item["id"]
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 512)
                        .is_none_or(|id| seen.insert(format!("{kind}:{id}")))
                    {
                        messages.count(
                            &mut self.activity,
                            usize::from(kind == "AgentMessage"),
                            true,
                        );
                    }
                } else if self.tools.codex(payload, seen) {
                    self.activity[2] += 1;
                }
            }
            (Tool::Claude, "user" | "assistant", _) => {
                let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
                    return;
                };
                let content = &value["message"]["content"];
                let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
                if record.kind == "user" {
                    if content.is_string() || blocks.iter().any(|block| block["type"] == "text") {
                        self.activity[0] += 1;
                    }
                    content
                        .as_str()
                        .into_iter()
                        .chain(blocks.iter().filter_map(|block| block["text"].as_str()))
                        .for_each(|text| self.tools.command(text));
                    return;
                }
                if record
                    .message
                    .as_ref()
                    .and_then(|message| message.id.as_ref())
                    .is_none_or(|id| seen.insert(format!("reply:{id}")))
                {
                    self.activity[1] += 1;
                }
                for block in blocks.iter().filter(|block| block["type"] == "tool_use") {
                    if block["id"]
                        .as_str()
                        .is_none_or(|id| seen.insert(format!("call:{id}")))
                    {
                        self.activity[2] += 1;
                        self.tools.claude(block);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn totals(&self) -> [u64; 4] {
        let mut totals = [0; 4];
        for &row in self.rows.values() {
            add(&mut totals, row);
        }
        totals
    }
}

fn model(value: Option<String>) -> String {
    value
        .filter(|s| crate::provider::model_name(s))
        .unwrap_or_default()
}

fn effort(value: Option<&serde_json::Value>) -> Option<String> {
    value?
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 32
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        .map(str::to_owned)
}

// Prefer the limit reported for this reply. Some relays use a decimal string
// or the Claude status-line context_window object. Bad metadata must not drop usage.
fn reported_window(value: &serde_json::Value) -> Option<u64> {
    let size = value.get("context_window_size").unwrap_or(value);
    size.as_u64()
        .or_else(|| size.as_str()?.parse().ok())
        .filter(|n| (1..=MAX_COUNT).contains(n))
}

// Only infer a nominal window for known families when no explicit limit exists.
// Parse whole version components; claude-opus-50 is not an Opus 5 release.
fn claude_window(model: &str) -> Option<u64> {
    let name = model.to_ascii_lowercase();
    if let Some((_, suffix)) = name.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
        let scale = match suffix.as_bytes().last()? {
            b'k' => 1_000,
            b'm' => 1_000_000,
            _ => return None,
        };
        return suffix[..suffix.len() - 1]
            .parse::<u64>()
            .ok()?
            .checked_mul(scale)
            .filter(|n| (1..=MAX_COUNT).contains(n));
    }
    let mut parts = name.rsplit_once("claude-")?.1.split(['-', '.', '@', ':']);
    let family = parts.next()?;
    let major = parts.next();
    let minor = parts.next();
    match (family, major, minor) {
        ("opus", Some("4"), Some("6" | "7" | "8"))
        | ("sonnet", Some("4"), Some("6"))
        | ("opus" | "sonnet" | "haiku" | "mythos" | "fable", Some("5"), _) => Some(1_000_000),
        ("3", _, _) | ("haiku", Some("4"), _) => Some(200_000),
        ("opus" | "sonnet", Some("4"), None | Some("0" | "1" | "2" | "3" | "4" | "5")) => {
            Some(200_000)
        }
        ("opus" | "sonnet", Some("4"), Some(date))
            if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some(200_000)
        }
        _ => None,
    }
}

#[cfg(test)]
fn parse_usage(tool: Tool, bytes: &[u8], current: &impl Fn() -> bool) -> Report {
    parse_counts(tool, bytes, current, None, None).unwrap_or_default()
}

type Day = std::ops::Range<jiff::Timestamp>;

fn local_day(now: &jiff::Zoned) -> Option<Day> {
    Some(
        now.start_of_day().ok()?.timestamp()..now.tomorrow().ok()?.start_of_day().ok()?.timestamp(),
    )
}

#[cfg(test)]
fn linked_usage(
    tool: Tool,
    parent: &str,
    bytes: &[u8],
    current: &impl Fn() -> bool,
) -> Option<Report> {
    parse_counts(tool, bytes, current, Some(parent), None)
}

#[cfg(test)]
fn parse_counts(
    tool: Tool,
    bytes: &[u8],
    current: &impl Fn() -> bool,
    linked: Option<&str>,
    day: Option<&Day>,
) -> Option<Report> {
    let mut stream = stream::Stream::default();
    stream.consume(tool, bytes, current, linked, day).ok()?;
    let mut result = stream.detail;
    result.partial |= day.is_some() && stream.progress.undated;
    result.rows = if day.is_some() {
        stream.progress.today
    } else {
        stream.progress.all
    };
    Some(result)
}

// File names are display-only. Never open paths or keep the patch body.
fn edited_files(tool: Tool, line: &[u8], out: &mut Vec<String>) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
        return;
    };
    let mut remember = |name: &str| {
        if name.is_empty() || name.len() > 512 || name.contains(char::is_control) {
            return;
        }
        out.retain(|s| s != name);
        out.push(name.into());
        if out.len() > 5 {
            out.remove(0);
        }
    };
    if tool == Tool::Claude {
        if let Some(parts) = v.pointer("/message/content").and_then(|v| v.as_array()) {
            for part in parts {
                if part["type"] == "tool_use"
                    && matches!(part["name"].as_str(), Some("Edit" | "Write" | "MultiEdit"))
                    && let Some(path) = part.pointer("/input/file_path").and_then(|v| v.as_str())
                {
                    remember(path);
                }
            }
        }
    } else if v["payload"]["type"] == "patch_apply_end"
        && v["payload"]["success"] == true
        && let Some(changes) = v.pointer("/payload/changes").and_then(|v| v.as_object())
    {
        for name in changes.keys().take(5) {
            remember(name);
        }
    }
}

#[cfg(test)]
pub(super) fn scan(entries: &[Entry], current: impl Fn() -> bool) -> Report {
    scan_history(entries, false, current)
}

pub(super) fn scan_history(
    entries: &[Entry],
    writable: bool,
    current: impl Fn() -> bool,
) -> Report {
    scan_files(
        entries
            .iter()
            .map(|entry| (entry.tool, &entry.file, entry.native_id.as_deref())),
        writable,
        current,
    )
}

pub(super) fn scan_files<'a>(
    entries: impl Iterator<Item = (Tool, &'a Candidate, Option<&'a str>)>,
    writable: bool,
    current: impl Fn() -> bool,
) -> Report {
    let Some(day) = local_day(&jiff::Zoned::now()) else {
        return Report {
            partial: true,
            ..Default::default()
        };
    };
    scan_period(
        entries,
        &current,
        &day,
        false,
        cache::Cache::workspace(writable).as_ref(),
    )
}

pub(crate) fn today_tokens(
    sources: &reader::Sources,
    now: &jiff::Zoned,
    writable: bool,
) -> Option<Report> {
    let day = local_day(now)?;
    daily_with(
        sources,
        &day,
        cache::Cache::workspace(writable).as_ref(),
        true,
    )
}

#[cfg(test)]
fn daily(sources: &reader::Sources, day: &Day, cache: Option<&cache::Cache>) -> Option<Report> {
    daily_with(sources, day, cache, false)
}

fn daily_with(
    sources: &reader::Sources,
    day: &Day,
    cache: Option<&cache::Cache>,
    detect_missing: bool,
) -> Option<Report> {
    if sources.empty() && !detect_missing {
        return None;
    }
    let (files, limited) = reader::price_files(sources, &|| true);
    let today = files
        .iter()
        .filter(|(_, file)| file.modified >= std::time::SystemTime::from(day.start));
    let mut totals = scan_period(
        today.map(|(tool, file)| (*tool, file, None)),
        &|| true,
        day,
        true,
        cache,
    );
    extra::merge_daily_extra(sources, day, &mut totals, detect_missing);
    totals.partial |= limited || totals.skipped > 0;
    if totals.partial && totals.counted == 0 {
        return None;
    }
    Some(totals)
}

fn scan_period<'a>(
    entries: impl Iterator<Item = (Tool, &'a Candidate, Option<&'a str>)>,
    current: &impl Fn() -> bool,
    day: &Day,
    today_only: bool,
    cache: Option<&cache::Cache>,
) -> Report {
    let mut seen = HashSet::new();
    let mut total = Report::default();
    for (tool, source, native_id) in entries {
        if !current() {
            return Report {
                partial: true,
                ..Default::default()
            };
        }
        // 每日枚举与实际读取之间，前一个大文件可能已耗时数秒。此处没有索引身份绑定，
        // 在轮到该文件时再固定快照；历史面板绑定过的文件仍严格复验原始指纹。
        let opened = if today_only && source.file_id.is_none() {
            reader::open_regular(&source.path)
        } else {
            source.open()
        };
        let Ok(mut file) = opened else {
            total.skipped += 1;
            continue;
        };
        let refreshed;
        let source = if today_only && source.file_id.is_none() {
            let Ok(meta) = file.metadata() else {
                total.skipped += 1;
                continue;
            };
            refreshed = Candidate {
                size: meta.len(),
                modified: meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                ..source.clone()
            };
            &refreshed
        } else {
            source
        };
        let mut cwd = None;
        let mut identity = native_id.map(|id| (tool.command(), id.to_owned()));
        if identity.is_none() {
            // 项目和会话归属只从本次验证过的文件头读取，不信任持久化计数。
            let mut head = Vec::new();
            let n = source.size.min(reader::HEAD + 1);
            if (&mut file).take(n).read_to_end(&mut head).ok() != Some(n as usize) {
                total.skipped += 1;
                continue;
            }
            let (id, path) = reader::usage_source(tool, &head, current);
            cwd = path.map(|dir| crate::wsl::record_dir(&source.path, dir));
            identity = id.map(|id| (tool.command(), id));
        }
        if identity.as_ref().is_some_and(|id| seen.contains(id)) {
            total.skipped += 1;
            continue;
        }
        let Ok(usage) = cache::read(tool, source, &mut file, cache, day, today_only, current)
        else {
            total.skipped += 1;
            continue;
        };
        total.partial |= usage.partial;
        if usage.rows.is_empty() {
            total.no_usage += 1;
            continue;
        }
        if let Some(id) = identity {
            seen.insert(id);
        }
        total.counted += 1;
        // 同一会话可跨模型。完成来源去重后只计一次，不按模型行数累加。
        let mut project = cwd
            .filter(|p| today_only && p.is_absolute() && p.as_os_str().len() <= 4096)
            .map(|path| {
                let project = total.projects.entry(path).or_default();
                project.sessions += 1;
                project
            });
        for (name, counts) in usage.rows {
            if total.rows.len() >= MAX_MODELS && !total.rows.contains_key(&name) {
                total.partial = true;
                continue;
            }
            if today_only {
                if let Some(project) = project.as_mut() {
                    total.partial |= !add(project.rows.entry(name.clone()).or_default(), counts);
                }
                let i = usize::from(tool == Tool::Claude);
                total.by_tool[i] = total.by_tool[i].saturating_add(counts.into_iter().sum::<u64>());
            }
            total.partial |= !add(total.rows.entry(name).or_default(), counts);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::Pricing;
    use serde_json::json;

    fn snapshot(input: u64, cached: u64, output: u64) -> String {
        json!({"type":"event_msg", "payload":{"type":"token_count", "info":{
            "total_token_usage":{"input_tokens":input, "cached_input_tokens":cached,
                "output_tokens":output, "reasoning_output_tokens":3}
        }}})
        .to_string()
    }

    #[test]
    fn project_session_count_deduplicates_files_and_multiple_models() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.jsonl");
        let day = "2026-12-15T00:00:00Z".parse()?.."2026-12-16T00:00:00Z".parse()?;
        let header = json!({"type":"session_meta","payload":{
            "id":"1189ca0c-0b11-42c9-8870-789abcde0001","cwd":dir.path()
        }});
        let mut lines = vec![header.to_string()];
        for (model, count) in [("first", 20), ("second", 40)] {
            lines.push(json!({"type":"turn_context","payload":{"model":model}}).to_string());
            let mut usage: serde_json::Value = serde_json::from_str(&snapshot(count, 2, 5))?;
            usage["timestamp"] = "2026-12-15T08:00:00Z".into();
            lines.push(usage.to_string());
        }
        std::fs::write(&path, lines.join("\n") + "\n")?;
        let metadata = path.metadata()?;
        let file = Candidate {
            path,
            file_id: None,
            modified: metadata.modified()?,
            size: metadata.len(),
        };
        let report = scan_period(
            [(Tool::Codex, &file, None); 2].into_iter(),
            &|| true,
            &day,
            true,
            None,
        );
        assert_eq!(report.counted, 1);
        let project = &report.projects[dir.path()];
        assert_eq!(project.sessions, 1);
        assert_eq!(project.rows.len(), 2);
        assert_eq!(report.totals(), [38, 5, 2, 0]);
        Ok(())
    }

    #[test]
    fn linked_turn_reports_effort_without_usage_and_drops_stale_values() {
        let first = json!({"type":"turn_context","payload":{"model":"gpt-5","effort":"high"}});
        let input = format!("{first}\n");
        let report = linked_usage(Tool::Codex, "parent", input.as_bytes(), &|| true).unwrap();
        assert_eq!(report.active_model, "gpt-5");
        assert_eq!(report.effort.as_deref(), Some("high"));
        let next = json!({"type":"turn_context","payload":{"model":"gpt-5","effort":false}});
        let input = format!("{input}{next}\n");
        let report = linked_usage(Tool::Codex, "parent", input.as_bytes(), &|| true).unwrap();
        assert!(report.effort.is_none());
    }

    #[test]
    fn claude_reported_window_wins_and_does_not_leak_to_a_new_model() {
        let row = |model: &str, window: serde_json::Value| {
            json!({"type":"assistant","sessionId":"parent",
            "context_window":window,"message":{"role":"assistant","model":model,
            "usage":{"input_tokens":32,"output_tokens":7}}})
        };
        let report = |rows: Vec<serde_json::Value>| {
            let data = rows
                .into_iter()
                .map(|v| format!("{v}\n"))
                .collect::<String>();
            linked_usage(Tool::Claude, "parent", data.as_bytes(), &|| true)
                .unwrap()
                .context
        };
        let first = row("claude-opus-5", json!({"context_window_size":"128000"}));
        assert_eq!(
            report(vec![first.clone(), row("claude-opus-5", json!(null))]),
            Some((32, Some(128000)))
        );
        assert_eq!(
            report(vec![first, row("unknown", json!(null))]),
            Some((32, None))
        );
        let mut other = row("unknown", json!("bad"));
        other["message"]["usage"]["model_context_window"] = json!(64000);
        assert_eq!(report(vec![other]), Some((32, Some(64000))));
        assert_eq!(
            report(vec![row("claude-opus-5", json!(16))]),
            Some((32, None))
        );
        assert_eq!(claude_window("relay-model[256K]"), Some(256000));
        assert_eq!(claude_window("claude-opus-4-60"), None);
    }

    #[test]
    fn claude_reports_effort_and_context_with_an_inferred_window() {
        let row = |model: &str, read: u64, effort: &str| {
            json!({"type":"assistant","sessionId":"parent","effort":effort,"message":{
                "role":"assistant","model":model,"usage":{"input_tokens":2,"output_tokens":9,
                "cache_read_input_tokens":read,"cache_creation_input_tokens":30}}})
            .to_string()
        };
        let report = |rows: &[String]| {
            linked_usage(Tool::Claude, "parent", rows.join("\n").as_bytes(), &|| true).unwrap()
        };
        let name = "ccs-claude-claude--claude-opus-5-6";
        // 接口报错写入的全零占位回复不能清空上一次的数值。
        let blank = json!({"type":"assistant","sessionId":"parent","message":{"role":"assistant",
            "model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}}});
        let data = report(&[
            row(name, 100, "high"),
            row(name, 256_000, "medium"),
            blank.to_string() + "\n",
        ]);
        assert_eq!(data.active_model, name);
        assert_eq!(data.effort.as_deref(), Some("medium"));
        assert_eq!(data.context, Some((256_032, Some(1_000_000))));
        let data = report(&[row("MiniMax-M4", 100, "bad value") + "\n"]);
        assert_eq!(data.context, Some((132, None)));
        assert!(data.effort.is_none());
        // 用量已超过推断值时，推断必然不对，不显示错误的上限。
        let data = report(&[row("claude-opus-4-5", 256_000, "low") + "\n"]);
        assert_eq!(data.context, Some((256_032, None)));
        for (model, limit) in [
            ("claude-opus-4-1-20250805", Some(200_000)),
            ("claude-sonnet-4-5[1m]", Some(1_000_000)),
            ("anthropic/claude-opus-5.5", Some(1_000_000)),
            ("claude-opus-50", None),
            ("gpt-5", None),
        ] {
            assert_eq!(claude_window(model), limit, "{model}");
        }
    }

    #[test]
    fn oversized_first_message_does_not_drop_the_project() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.jsonl");
        let day = "2026-12-15T00:00:00Z".parse()?.."2026-12-16T00:00:00Z".parse()?;
        let id = "1189ca0c-0b11-42c9-8870-789abcde0002";
        let record = |kind: &str, message: serde_json::Value| {
            json!({"type":kind,"sessionId":id,"cwd":dir.path(),"message":message,
                "timestamp":"2026-12-15T08:00:00Z"})
            .to_string()
        };
        let lines = [
            json!({"type":"mode","sessionId":id}).to_string(),
            json!({"type":"attachment","sessionId":id,"cwd":dir.path()}).to_string(),
            record(
                "user",
                json!({"role":"user","content":"x".repeat(reader::HEAD as usize)}),
            ),
            record(
                "assistant",
                json!({"role":"assistant","model":"m",
                    "usage":{"input_tokens":3,"output_tokens":4}}),
            ),
        ];
        std::fs::write(&path, lines.join("\n") + "\n")?;
        let metadata = path.metadata()?;
        let file = Candidate {
            path,
            file_id: None,
            modified: metadata.modified()?,
            size: metadata.len(),
        };
        let report = scan_period(
            [(Tool::Claude, &file, None); 2].into_iter(),
            &|| true,
            &day,
            true,
            None,
        );
        assert_eq!(report.counted, 1);
        assert_eq!(report.projects[dir.path()].sessions, 1);
        assert_eq!(report.projects[dir.path()].rows["m"], [3, 4, 0, 0]);
        Ok(())
    }

    #[test]
    fn daily_usage_uses_local_midnight_and_does_not_recount_previous_turns() -> anyhow::Result<()> {
        let day = "2026-12-14T16:00:00Z".parse()?.."2026-12-15T16:00:00Z".parse()?;
        let records = [
            ("2026-12-14T15:59:59Z", 1000, 500, 50),
            ("2026-12-15T00:00:00+08:00", 1020, 510, 53),
            ("2026-12-15T16:00:00Z", 1500, 510, 60),
        ]
        .map(|(time, i, c, o)| {
            let mut event: serde_json::Value = serde_json::from_str(&snapshot(i, c, o)).unwrap();
            event["timestamp"] = time.into();
            event.to_string()
        })
        .join("\n");
        let report =
            parse_counts(Tool::Codex, records.as_bytes(), &|| true, None, Some(&day)).unwrap();
        assert_eq!(report.totals(), [10, 3, 10, 0]);
        assert!(!report.partial);
        assert_eq!(
            parse_usage(Tool::Codex, records.as_bytes(), &|| true).totals(),
            [990, 60, 510, 0]
        );
        let message = json!({"type":"assistant","timestamp":"2026-12-15T12:00:00+08:00",
            "message":{"role":"assistant","id":"turn","usage":{"input_tokens":12,"output_tokens":2,"cache_read_input_tokens":8}}
        });
        let stream = format!("{message}\n{message}");
        let report =
            parse_counts(Tool::Claude, stream.as_bytes(), &|| true, None, Some(&day)).unwrap();
        assert_eq!(report.totals(), [12, 2, 8, 0]);
        Ok(())
    }

    #[test]
    fn codex_prices_disjoint_deltas_across_turns() -> anyhow::Result<()> {
        let input = [
            json!({"type":"turn_context","payload":{"model":"demo-model"}}).to_string(),
            snapshot(8400, 4000, 1200),
            snapshot(8400, 4000, 1200),
            json!({"type":"turn_context","payload":{"model":"missing"}}).to_string(),
            snapshot(8460, 4030, 1210),
        ]
        .join("\n");
        let report = parse_usage(Tool::Codex, input.as_bytes(), &|| true);
        assert!(!report.partial);
        assert_eq!(report.rows["demo-model"], [4400, 1200, 4000, 0]);
        assert_eq!(report.rows["missing"], [30, 10, 30, 0]);
        assert_eq!(report.totals(), [4430, 1210, 4030, 0]);
        assert_eq!(Pricing::default().usage_cost(&report.rows), (None, 2));
        let rates: Pricing = serde_json::from_value(json!({
            "demo-model":{"usd_e8":[300000000,700000000,10000000,200000000]}
        }))?;
        assert_eq!(rates.usage_cost(&report.rows), (Some(2_200_000_000_000), 1));
        Ok(())
    }

    #[test]
    fn linked_activity_uses_complete_events_without_counting_message_mirrors() {
        let input = concat!(
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"name\":\"read\"}}\n",
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"agent_message\"}}\n",
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\"}}"
        );
        let report = linked_usage(Tool::Codex, "parent", input.as_bytes(), &|| true).unwrap();
        assert_eq!(report.activity, [1, 1, 1]);
        assert_eq!(report.tools.builtin["read"], 1);
        assert!(report.rows.is_empty());
    }

    #[test]
    fn linked_details_keep_only_file_names_and_latest_snapshots() {
        let message = json!({"type":"assistant","sessionId":"parent","message":{"role":"assistant","model":"demo","id":"one","usage":{"input_tokens":22,"output_tokens":9},"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"demo.rs","new_string":"not for display"}}]}});
        let data = format!("{message}\n{message}\n");
        let report = linked_usage(Tool::Claude, "parent", data.as_bytes(), &|| true).unwrap();
        assert_eq!(report.trend, [31]);
        assert_eq!(report.changes, ["demo.rs"]);
        assert!(linked_usage(Tool::Claude, "different", data.as_bytes(), &|| true).is_none());
        let mut changes = vec![];
        for i in 0..7 {
            let patch = json!({"payload":{"type":"patch_apply_end","success":i!=6,"changes":{format!("{i}.rs"): {}}}});
            edited_files(Tool::Codex, patch.to_string().as_bytes(), &mut changes);
        }
        assert_eq!(changes, ["1.rs", "2.rs", "3.rs", "4.rs", "5.rs"]);
    }

    #[test]
    fn bad_counts_do_not_reset_high_water_or_panic() {
        let input = [
            snapshot(9, 3, 4),
            snapshot(7, 2, 3),
            snapshot(10, 9, 5),
            snapshot(u64::MAX, 0, 6),
            "not-json".to_owned(),
            snapshot(13, 5, 8),
        ]
        .join("\n");
        let report = parse_usage(Tool::Codex, input.as_bytes(), &|| true);
        assert!(report.partial);
        assert_eq!(report.rows[""], [8, 8, 5, 0]);
        assert!(
            parse_usage(Tool::Codex, input.as_bytes(), &|| false)
                .rows
                .is_empty()
        );
    }

    #[test]
    fn claude_counts_only_last_snapshot_per_reply_and_request() {
        let message = |request: &str, output: u64, side: bool, meta: bool| {
            json!({"type":"assistant","requestId":request,"isSidechain":side,"isMeta":meta,
                "message":{"role":"assistant","id":"m1","model":"demo","usage":{
                    "input_tokens":5, "output_tokens":output,
                    "cache_read_input_tokens":30, "cache_creation_input_tokens":20
                }}
            })
            .to_string()
        };
        let input = [
            message("r1", 1, false, false),
            message("r1", 6, false, false),
            message("r2", 7, false, false),
            message("r2", 70, true, false),
            message("r3", 80, false, true),
        ]
        .join("\r\n");
        let report = parse_usage(Tool::Claude, input.as_bytes(), &|| true);
        assert!(!report.partial);
        assert_eq!(report.rows["demo"], [10, 13, 60, 40]);
    }
}
