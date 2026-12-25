//! 只处理用户所选历史中的计数。绝不从文本长度推测用量。
use super::reader::{self, Candidate, Entry};
use crate::model::Tool;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
};

const MIB: u64 = 1024 * 1024;
pub(crate) const FILE_LIMIT: u64 = 24 * MIB;
const BUDGET: u64 = 128 * MIB;
const MAX_MODELS: usize = 512;
const MAX_COUNT: u64 = 1_000_000_000_000;

#[derive(Default)]
pub(crate) struct ProjectTotals {
    pub sessions: usize,
    pub rows: BTreeMap<String, [u64; 4]>,
}

#[derive(Default)]
pub(crate) struct Report {
    pub activity: [u64; 3],
    pub tools: BTreeMap<String, u64>,
    pub projects: HashMap<std::path::PathBuf, ProjectTotals>,
    pub changes: Vec<String>,
    pub trend: Vec<u64>,
    pub active_model: String,
    pub effort: Option<String>,
    pub context: Option<(u64, u64)>,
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
    message: Option<Message>,
    payload: Option<Event>,
}
#[derive(Deserialize)]
struct Message {
    role: Option<String>,
    id: Option<String>,
    model: Option<String>,
    usage: Option<Counts>,
}
#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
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
    input_tokens: u64,
    output_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
}

fn add(total: &mut [u64; 4], more: [u64; 4]) -> bool {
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

impl Report {
    fn tool_call(&mut self, name: &str) {
        self.activity[2] += 1;
        if !name.is_empty()
            && name.len() <= 96
            && !name.contains(char::is_control)
            && (self.tools.len() < 128 || self.tools.contains_key(name))
        {
            *self.tools.entry(name.into()).or_default() += 1;
        }
    }

    fn activity(&mut self, tool: Tool, record: &Line, line: &[u8], seen: &mut HashSet<String>) {
        let event = record.payload.as_ref();
        match (
            tool,
            record.kind.as_str(),
            event.and_then(|entry| entry.kind.as_deref()),
        ) {
            (Tool::Codex, "event_msg", Some("user_message")) => self.activity[0] += 1,
            (Tool::Codex, "event_msg", Some("agent_message")) => self.activity[1] += 1,
            (Tool::Codex, "response_item", Some("function_call" | "custom_tool_call")) => {
                self.tool_call(
                    event
                        .and_then(|entry| entry.name.as_deref())
                        .unwrap_or_default(),
                );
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
                        self.tool_call(block["name"].as_str().unwrap_or_default());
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

    fn record(&mut self, model: &str, values: [u64; 4]) {
        if values == [0; 4] {
            return;
        }
        if values.iter().any(|&v| v > MAX_COUNT)
            || (self.rows.len() >= MAX_MODELS && !self.rows.contains_key(model))
        {
            self.partial = true;
            return;
        }
        self.partial |= !add(self.rows.entry(model.to_owned()).or_default(), values);
    }
}

fn model(value: Option<String>) -> String {
    value
        .filter(|s| crate::provider::model_name(s))
        .unwrap_or_default()
}

#[cfg(test)]
fn parse_usage(tool: Tool, bytes: &[u8], current: &impl Fn() -> bool) -> Report {
    parse_counts(tool, bytes, current, None, None).unwrap_or_default()
}

// 已关联转录仍可能在追加。只统计换行结束的记录；不跨会话累加或信任文本提示的用量。
pub(crate) fn linked_usage(
    tool: Tool,
    parent: &str,
    bytes: &[u8],
    current: &impl Fn() -> bool,
) -> Option<Report> {
    let end = bytes.iter().rposition(|b| *b == b'\n')?;
    let report = parse_counts(tool, &bytes[..=end], current, Some(parent), None)?;
    current().then_some(report)
}

type Day = std::ops::Range<jiff::Timestamp>;

fn in_day(day: Option<&Day>, stamp: Option<&serde_json::Value>, report: &mut Report) -> bool {
    let Some(day) = day else {
        return true;
    };
    match stamp
        .and_then(|s| s.as_str())
        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
    {
        Some(ts) => day.contains(&ts),
        None => {
            report.partial = true;
            false
        }
    }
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

fn parse_counts(
    tool: Tool,
    bytes: &[u8],
    current: &impl Fn() -> bool,
    linked: Option<&str>,
    day: Option<&Day>,
) -> Option<Report> {
    let mut result = Report::default();
    let mut last = [0u64; 3];
    let mut active = String::new();
    let mut messages = HashMap::new();
    let mut seen = HashSet::new();
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for (i, line) in bytes.split(|b| *b == b'\n').enumerate() {
        if i % 128 == 0 && !current() {
            break;
        }
        if i >= 100_000 {
            result.partial = true;
            break;
        }
        if line.len() > 512 * 1024 {
            result.partial = true;
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Line>(line) else {
            result.partial = true;
            continue;
        };
        if record.meta || record.side {
            continue;
        }
        if let Some(parent) = linked {
            match (tool, record.kind.as_str()) {
                (Tool::Claude, "user" | "assistant")
                    if record.session_id.as_deref() != Some(parent) =>
                {
                    return None;
                }
                // 首行由 discovery 校验。中途再遇到会话头，不能继续沿用之前的计数。
                (Tool::Codex, "session_meta") if i != 0 => return None,
                _ => {}
            }
            result.activity(tool, &record, line, &mut seen);
        }
        if linked.is_some()
            && matches!(
                (tool, record.kind.as_str()),
                (Tool::Claude, "assistant") | (Tool::Codex, "event_msg")
            )
            && (line.windows(8).any(|w| w == b"tool_use")
                || line.windows(15).any(|w| w == b"patch_apply_end"))
        {
            edited_files(tool, line, &mut result.changes);
        }
        match (tool, record.kind.as_str()) {
            (Tool::Codex, "turn_context") => {
                if linked.is_some() {
                    result.effort = record
                        .payload
                        .as_ref()
                        .and_then(|p| p.effort.as_ref()?.as_str())
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() <= 32
                                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                        })
                        .map(str::to_owned);
                }
                active = model(record.payload.and_then(|p| p.model));
                if linked.is_some() {
                    result.active_model.clone_from(&active);
                }
            }
            (Tool::Codex, "event_msg") => {
                let Some(event) = record
                    .payload
                    .filter(|e| e.kind.as_deref() == Some("token_count"))
                else {
                    continue;
                };
                let Some(info) = event.info else {
                    continue;
                };
                if linked.is_some() {
                    result.context = info
                        .last_token_usage
                        .as_ref()
                        .and_then(|v| v.get("input_tokens")?.as_u64())
                        .zip(info.model_context_window.as_ref().and_then(|v| v.as_u64()))
                        .filter(|&(n, m)| n <= m && m > 0);
                }
                let Some(count) = info.total_token_usage else {
                    continue;
                };
                let now = [
                    count.input_tokens,
                    count.cached_input_tokens,
                    count.output_tokens,
                ];
                // 不重复计入旧快照，也不将 reasoning_output_tokens 再加到 output_tokens。
                if now == last {
                    continue;
                }
                if now
                    .iter()
                    .zip(last)
                    .any(|(&n, old)| n < old || n > MAX_COUNT)
                    || now[1] - last[1] > now[0] - last[0]
                {
                    result.partial = true;
                    continue;
                }
                let read = now[1] - last[1];
                // Yesterday's cumulative snapshot still supplies today's baseline.
                if in_day(day, record.timestamp.as_ref(), &mut result) {
                    if linked.is_some() {
                        result.active_model.clone_from(&active);
                        result.trend.push(now[0] - last[0] + now[2] - last[2]);
                    }
                    result.record(
                        &active,
                        [now[0] - last[0] - read, now[2] - last[2], read, 0],
                    );
                }
                last = now;
            }
            (Tool::Claude, "assistant") => {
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
                let label = model(message.model);
                if linked.is_some() {
                    result.active_model.clone_from(&label);
                }
                let included = in_day(day, record.timestamp.as_ref(), &mut result);
                if let Some(id) = message.id.filter(|s| !s.is_empty()) {
                    // 同一条流式回复可能出现多次，只保留最终快照。
                    messages.insert(
                        (id, record.request_id),
                        (i, label, if included { counts } else { [0; 4] }),
                    );
                } else if included {
                    if linked.is_some() && counts.iter().all(|&n| n <= MAX_COUNT) {
                        result.trend.push(counts.iter().sum());
                    }
                    result.record(&label, counts);
                }
            }
            _ => {}
        }
    }
    let mut messages: Vec<_> = messages.into_values().collect();
    if linked.is_some() {
        messages.sort_by_key(|v| v.0);
    }
    for (_, name, values) in messages {
        if linked.is_some() && values.iter().all(|&n| n <= MAX_COUNT) {
            result.trend.push(values.iter().sum());
        }
        result.record(&name, values);
    }
    result.trend.drain(..result.trend.len().saturating_sub(512));
    Some(result)
}

pub(super) fn scan(entries: &[Entry], current: impl Fn() -> bool) -> Report {
    scan_files(
        entries
            .iter()
            .map(|entry| (entry.tool, &entry.file, entry.native_id.as_deref())),
        current,
    )
}

pub(super) fn scan_files<'a>(
    entries: impl Iterator<Item = (Tool, &'a Candidate, Option<&'a str>)>,
    current: impl Fn() -> bool,
) -> Report {
    scan_period(entries, current, None)
}

pub(crate) fn today_tokens(sources: &reader::Sources, now: &jiff::Zoned) -> Option<Report> {
    if sources.empty() {
        return None;
    }
    let start = now.start_of_day().ok()?.timestamp();
    let end = now.tomorrow().ok()?.start_of_day().ok()?.timestamp();
    let day = start..end;
    let (files, limited) = reader::price_files(sources, &|| true);
    let today = files
        .iter()
        .filter(|(_, file)| file.modified >= std::time::SystemTime::from(start));
    let mut totals = scan_period(
        today.map(|(tool, file)| (*tool, file, None)),
        || true,
        Some(&day),
    );
    let partial = limited || totals.partial || totals.skipped > 0;
    if partial && totals.counted == 0 {
        return None;
    }
    totals.partial = partial;
    Some(totals)
}

fn scan_period<'a>(
    entries: impl Iterator<Item = (Tool, &'a Candidate, Option<&'a str>)>,
    current: impl Fn() -> bool,
    day: Option<&Day>,
) -> Report {
    let mut remaining = BUDGET;
    let mut seen = HashSet::new();
    let mut total = Report::default();
    for (tool, source, native_id) in entries {
        if !current() {
            return Report {
                partial: true,
                ..Default::default()
            };
        }
        let size = source.size;
        let known = native_id.map(|id| (tool.command(), id.to_owned()));
        if size > FILE_LIMIT
            || size > remaining
            || known.as_ref().is_some_and(|id| seen.contains(id))
        {
            total.skipped += 1;
            continue;
        }
        let Ok(file) = source.open() else {
            total.skipped += 1;
            continue;
        };
        remaining -= size;
        let mut data = Vec::with_capacity(size as usize);
        if file.take(size).read_to_end(&mut data).ok() != Some(size as usize)
            || source.open().is_err()
        {
            total.skipped += 1;
            continue;
        }
        let mut cwd = None;
        let identity = known.or_else(|| {
            let (id, path) = reader::usage_source(tool, &data, &current);
            cwd = path;
            id.map(|id| (tool.command(), id))
        });
        if identity.as_ref().is_some_and(|id| seen.contains(id)) {
            total.skipped += 1;
            continue;
        }
        let usage = parse_counts(tool, &data, &current, None, day).unwrap_or_default();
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
            .filter(|p| day.is_some() && p.is_absolute() && p.as_os_str().len() <= 4096)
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
            if day.is_some() {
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
            || true,
            Some(&day),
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
        assert_eq!(rates.usage_cost(&report.rows), (Some("0.022".into()), 1));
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
        assert_eq!(report.tools["read"], 1);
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
