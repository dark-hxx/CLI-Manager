//! 第三方 CLI（Antigravity / Pi / Omp / Kimi / Grok / Gemini / OpenCode）统一用量与活动解析。
//! 供实时统计、今日项目用量与离线会话报表共用，绝不从文本长度推测用量。
use super::{MAX_COUNT, Report, add, model};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::Path,
};

const MAX_LINE: usize = 1024 * 1024;
const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct ExtraUsageEvent {
    pub timestamp_ms: Option<i64>,
    pub model: String,
    pub tokens: [u64; 4],
}

#[derive(Default, Clone)]
pub(crate) struct ExtraReport {
    pub report: Report,
    pub events: Vec<ExtraUsageEvent>,
}

fn first_str<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| v.get(*k)?.as_str().map(str::trim).filter(|s| !s.is_empty()))
}

fn first_u64(v: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| v.get(*k)?.as_u64())
}

pub(crate) fn parse_ts_ms(value: Option<&Value>) -> Option<i64> {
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

fn row_ts_ms(v: &Value) -> Option<i64> {
    parse_ts_ms(
        v.get("timestamp")
            .or_else(|| v.get("createdAt"))
            .or_else(|| v.get("created_at"))
            .or_else(|| v.get("time")),
    )
}

fn clean_model_name(raw: Option<&str>) -> String {
    model(
        raw.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    )
}

/// 归一化常见 CLI 的 usage JSON 对象为 `[uncached_input, output, cache_read, cache_creation]`。
pub(crate) fn parse_usage_object(u: &Value) -> Option<[u64; 4]> {
    if !u.is_object() {
        return None;
    }
    let mut input = first_u64(
        u,
        &[
            "input_tokens",
            "inputTokens",
            "input",
            "prompt_tokens",
            "promptTokens",
            "input_token_count",
            "inputTokenCount",
        ],
    )
    .unwrap_or(0);
    let mut output = first_u64(
        u,
        &[
            "output_tokens",
            "outputTokens",
            "output",
            "completion_tokens",
            "completionTokens",
            "output_token_count",
            "outputTokenCount",
        ],
    )
    .unwrap_or(0);
    let reasoning = first_u64(
        u,
        &[
            "reasoning",
            "reasoning_tokens",
            "reasoningTokens",
            "thinking_tokens",
        ],
    )
    .unwrap_or(0);
    output = output.saturating_add(reasoning);

    let mut cache_read = first_u64(
        u,
        &[
            "cache_read_tokens",
            "cacheReadTokens",
            "cache_read_input_tokens",
            "cacheReadInputTokens",
            "cacheRead",
        ],
    )
    .or_else(|| u.pointer("/cache/read").and_then(Value::as_u64))
    .unwrap_or(0);
    let openai_cached = first_u64(u, &["cached_tokens", "cachedTokens", "cached_input_tokens"])
        .or_else(|| {
            u.get("input_tokens_details")
                .or_else(|| u.get("inputTokensDetails"))
                .and_then(|d| first_u64(d, &["cached_tokens", "cachedTokens"]))
        })
        .unwrap_or(0);
    if cache_read == 0 && openai_cached > 0 {
        input = input.saturating_sub(openai_cached);
        cache_read = openai_cached;
    }
    let cache_creation = first_u64(
        u,
        &[
            "cache_creation_tokens",
            "cacheCreationTokens",
            "cache_creation_input_tokens",
            "cacheCreationInputTokens",
            "cacheWrite",
            "cache_write_tokens",
            "cacheWriteTokens",
        ],
    )
    .or_else(|| u.pointer("/cache/write").and_then(Value::as_u64))
    .unwrap_or(0);

    let counts = [input, output, cache_read, cache_creation];
    if counts == [0; 4] || counts.iter().any(|&n| n > MAX_COUNT) {
        return None;
    }
    Some(counts)
}

fn push_usage(out: &mut ExtraReport, ts_ms: Option<i64>, model_name: String, tokens: [u64; 4]) {
    push_usage_with_limit(out, ts_ms, model_name, tokens, None);
}

fn push_usage_with_limit(
    out: &mut ExtraReport,
    ts_ms: Option<i64>,
    model_name: String,
    tokens: [u64; 4],
    limit: Option<u64>,
) {
    if tokens == [0; 4] || tokens.iter().any(|&n| n > MAX_COUNT) {
        return;
    }
    let total = tokens.into_iter().fold(0u64, u64::saturating_add);
    if !model_name.is_empty() {
        out.report.active_model.clone_from(&model_name);
    }
    let ctx = tokens[0]
        .saturating_add(tokens[2])
        .saturating_add(tokens[3]);
    out.report.set_context(ctx, limit);
    out.report.trend.push(total);
    if out.report.trend.len() > 1024 {
        out.report.trend.drain(..512);
    }
    out.report.partial |= !add(
        out.report.rows.entry(model_name.clone()).or_default(),
        tokens,
    );
    out.events.push(ExtraUsageEvent {
        timestamp_ms: ts_ms,
        model: model_name,
        tokens,
    });
}

// 标称窗口，长前缀在前；Antigravity 日志不写窗口大小时按模型推断。
const GEMINI_WINDOWS: [(&str, u64); 7] = [
    ("gemini-1-5-pro", 2_000_000),
    ("gemini-1-5-flash", 1_000_000),
    ("gemini-2-5", 1_000_000),
    ("gemini-2-0", 1_000_000),
    ("gemini-2", 1_000_000),
    ("gemini-3", 1_000_000),
    ("gemini-4", 1_000_000),
];

pub(super) fn antigravity_window(model: &str) -> Option<u64> {
    if let Some(limit) = super::claude_window(model) {
        return Some(limit);
    }
    let name = model.to_ascii_lowercase().replace(['.', '@'], "-");
    let gemini = &name[name.rfind("gemini-")?..];
    GEMINI_WINDOWS
        .iter()
        .find(|(key, _)| {
            gemini
                .strip_prefix(key)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', ':']))
        })
        .map(|&(_, limit)| limit)
}

fn antigravity_effort(row: &Value, src: &Value, model_name: &str) -> Option<String> {
    const KEYS: [&str; 5] = [
        "effort",
        "reasoning_effort",
        "reasoningEffort",
        "thinking_level",
        "thinkingLevel",
    ];
    for container in [row, src] {
        for key in KEYS {
            if let Some(level) = super::effort(container.get(key)) {
                return Some(level.to_ascii_lowercase());
            }
        }
    }
    let suffix = model_name.rsplit(['-', ':']).next()?.to_ascii_lowercase();
    match suffix.as_str() {
        "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => Some(suffix),
        _ => None,
    }
}

fn for_each_jsonl(
    input: impl Read,
    current: &impl Fn() -> bool,
    mut on_line: impl FnMut(usize, &[u8]),
) -> io::Result<bool> {
    let mut reader = BufReader::with_capacity(64 * 1024, input);
    let mut buf = Vec::new();
    let mut idx = 0usize;
    let mut partial = false;
    loop {
        if !current() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        buf.clear();
        let len = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)?;
        if len == 0 {
            break;
        }
        if len > MAX_LINE {
            partial = true;
            while !buf.ends_with(b"\n") {
                if !current() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                buf.clear();
                if (&mut reader)
                    .take(MAX_LINE as u64)
                    .read_until(b'\n', &mut buf)?
                    == 0
                {
                    break;
                }
            }
            idx += 1;
            continue;
        }
        let line = if idx == 0 {
            buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf)
        } else {
            &buf
        };
        if !line.iter().all(u8::is_ascii_whitespace) {
            on_line(idx, line);
        }
        idx += 1;
    }
    Ok(partial)
}

pub(crate) fn parse_antigravity(
    file: impl Read,
    current: &impl Fn() -> bool,
) -> io::Result<ExtraReport> {
    struct Step {
        ts_ms: Option<i64>,
        model: String,
        tokens: [u64; 4],
        limit: Option<u64>,
        effort: Option<String>,
    }
    let mut out = ExtraReport::default();
    let mut steps: Vec<Step> = Vec::new();
    let mut seen_step = HashMap::<i64, usize>::new();
    let mut seen_msg = HashSet::<i64>::new();
    let mut fallback_step = 1_000_000i64;

    let partial = for_each_jsonl(file, current, |_, line| {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            out.report.partial = true;
            return;
        };
        if row["status"] != "DONE" {
            return;
        }
        let step_key = row["step_index"].as_i64().unwrap_or_else(|| {
            fallback_step += 1;
            fallback_step
        });
        match row["type"].as_str() {
            Some("USER_INPUT") => {
                if seen_msg.insert(step_key) {
                    out.report.activity[0] += 1;
                }
            }
            Some("PLANNER_RESPONSE") if row["source"] == "MODEL" => {
                if seen_msg.insert(step_key) {
                    out.report.activity[1] += 1;
                    if let Some(calls) = row["tool_calls"].as_array() {
                        for call in calls {
                            let target = call.get("function").unwrap_or(call);
                            if let Some(name) =
                                first_str(target, &["name", "toolName", "tool_name"])
                            {
                                out.report.activity[2] += 1;
                                out.report.tools.record(name);
                            }
                        }
                    }
                }
                let src = if row["usage"].is_object() {
                    &row["usage"]
                } else {
                    &row
                };
                if let Some(counts) = parse_usage_object(src) {
                    let model_name =
                        clean_model_name(row["model"].as_str().or_else(|| src["model"].as_str()));
                    let ts_ms = row_ts_ms(&row);
                    let limit = first_u64(
                        src,
                        &[
                            "context_window",
                            "model_context_window",
                            "contextWindow",
                            "max_context_tokens",
                            "maxContextTokens",
                        ],
                    )
                    .or_else(|| {
                        first_u64(
                            &row,
                            &[
                                "context_window",
                                "model_context_window",
                                "contextWindow",
                                "max_context_tokens",
                                "maxContextTokens",
                            ],
                        )
                    })
                    .or_else(|| antigravity_window(&model_name));
                    let effort = antigravity_effort(&row, src, &model_name);
                    let step = Step {
                        ts_ms,
                        model: model_name,
                        tokens: counts,
                        limit,
                        effort,
                    };
                    if let Some(&pos) = seen_step.get(&step_key) {
                        steps[pos] = step;
                    } else {
                        seen_step.insert(step_key, steps.len());
                        steps.push(step);
                    }
                }
            }
            _ => {}
        }
    })?;
    out.report.partial |= partial;
    for step in steps {
        out.report.effort = step.effort;
        push_usage_with_limit(&mut out, step.ts_ms, step.model, step.tokens, step.limit);
    }
    out.report
        .trend
        .drain(..out.report.trend.len().saturating_sub(512));
    Ok(out)
}

pub(crate) fn parse_pi(file: impl Read, current: &impl Fn() -> bool) -> io::Result<ExtraReport> {
    let mut out = ExtraReport::default();
    let mut default_model = String::new();
    let mut seen_calls = HashSet::<String>::new();

    let partial = for_each_jsonl(file, current, |_, line| {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            out.report.partial = true;
            return;
        };
        match row["type"].as_str() {
            Some("session") => {
                let m = clean_model_name(first_str(&row, &["model", "modelName", "selectedModel"]));
                if !m.is_empty() {
                    default_model = m;
                }
            }
            Some("model_change") => {
                let m = clean_model_name(first_str(&row, &["modelId", "model", "modelName"]));
                if !m.is_empty() {
                    default_model = m;
                }
            }
            Some("message") => {
                let msg = row.get("message").unwrap_or(&row);
                let role = first_str(msg, &["role"]).unwrap_or_default();
                match role {
                    "user" | "human" => out.report.activity[0] += 1,
                    "assistant" | "model" => {
                        out.report.activity[1] += 1;
                        if let Some(blocks) = msg["content"].as_array() {
                            for block in blocks {
                                if matches!(
                                    block["type"].as_str(),
                                    Some("toolCall" | "tool_use" | "tool_call")
                                ) && let Some(name) =
                                    first_str(block, &["name", "toolName", "tool_name"])
                                {
                                    let id =
                                        first_str(block, &["toolCallId", "tool_call_id", "id"]);
                                    if id.is_none_or(|id| seen_calls.insert(id.to_owned())) {
                                        out.report.activity[2] += 1;
                                        out.report.tools.record(name);
                                    }
                                }
                            }
                        }
                        let usage_val = msg.get("usage").or_else(|| row.get("usage"));
                        if let Some(counts) = usage_val.and_then(parse_usage_object) {
                            let model_name = clean_model_name(
                                first_str(msg, &["model", "modelId", "modelName"])
                                    .or_else(|| first_str(&row, &["model", "modelName"])),
                            );
                            let model_name = if model_name.is_empty() {
                                default_model.clone()
                            } else {
                                model_name
                            };
                            let ts_ms = row_ts_ms(msg).or_else(|| row_ts_ms(&row));
                            push_usage(&mut out, ts_ms, model_name, counts);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    })?;
    out.report.partial |= partial;
    if out.report.active_model.is_empty() && !default_model.is_empty() {
        out.report.active_model = default_model;
    }
    out.report
        .trend
        .drain(..out.report.trend.len().saturating_sub(512));
    Ok(out)
}

pub(crate) fn parse_kimi(file: impl Read, current: &impl Fn() -> bool) -> io::Result<ExtraReport> {
    let mut out = ExtraReport::default();
    let mut current_model = String::new();
    let mut seen_calls = HashSet::<String>::new();
    let mut step_usage = Vec::<(Option<i64>, String, [u64; 4])>::new();
    let mut record_usage = Vec::<(Option<i64>, String, [u64; 4])>::new();
    let mut has_prompt = false;
    let mut in_assistant_stream = false;

    let partial = for_each_jsonl(file, current, |_, line| {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            out.report.partial = true;
            return;
        };
        let d = row
            .get("payload")
            .or_else(|| row.get("data"))
            .unwrap_or(&row);
        if let Some(m) = first_str(&row, &["model", "model_name", "modelName"])
            .or_else(|| first_str(d, &["model", "model_name", "modelName"]))
        {
            let cleaned = clean_model_name(Some(m));
            if !cleaned.is_empty() {
                current_model = cleaned;
            }
        }
        let kind = first_str(&row, &["type", "kind"]).unwrap_or_default();
        match kind {
            "turn.prompt" | "turn.steer" | "turn_begin" | "turn.begin" => {
                in_assistant_stream = false;
                has_prompt = true;
                out.report.activity[0] += 1;
            }
            "context.append_message" | "context.append" => {
                let msg = d.get("message").unwrap_or(d);
                match first_str(msg, &["role"]).unwrap_or_default() {
                    "user" => {
                        if has_prompt {
                            has_prompt = false;
                        } else {
                            out.report.activity[0] += 1;
                        }
                    }
                    "assistant" => {
                        if !in_assistant_stream {
                            out.report.activity[1] += 1;
                        }
                        in_assistant_stream = false;
                    }
                    _ => {}
                }
            }
            "context.append_loop_event" => {
                let Some(event) = d.get("event").filter(|v| v.is_object()) else {
                    return;
                };
                match first_str(event, &["type", "kind"]).unwrap_or_default() {
                    "step.begin" => {
                        in_assistant_stream = false;
                    }
                    "content.part" => {
                        if !in_assistant_stream {
                            out.report.activity[1] += 1;
                            in_assistant_stream = true;
                        }
                    }
                    "tool.call" => {
                        in_assistant_stream = false;
                        if let Some(name) = first_str(event, &["name", "toolName", "tool_name"]) {
                            let id = first_str(event, &["id", "call_id", "callId", "toolCallId"]);
                            if id.is_none_or(|id| seen_calls.insert(id.to_owned())) {
                                out.report.activity[2] += 1;
                                out.report.tools.record(name);
                            }
                        }
                    }
                    "step.end" => {
                        in_assistant_stream = false;
                        let usage_val = event.get("usage").unwrap_or(event);
                        if let Some(counts) = parse_usage_object(usage_val) {
                            let m = clean_model_name(
                                first_str(event, &["model", "model_name"])
                                    .or_else(|| first_str(usage_val, &["model"])),
                            );
                            let m = if m.is_empty() {
                                current_model.clone()
                            } else {
                                m
                            };
                            step_usage.push((row_ts_ms(&row), m, counts));
                        }
                    }
                    _ => {}
                }
            }
            "usage.record" | "usage" => {
                let usage_val = d.get("usage").or_else(|| row.get("usage")).unwrap_or(d);
                if let Some(counts) = parse_usage_object(usage_val) {
                    let m = clean_model_name(
                        first_str(d, &["model", "model_name"])
                            .or_else(|| first_str(usage_val, &["model"])),
                    );
                    let m = if m.is_empty() {
                        current_model.clone()
                    } else {
                        m
                    };
                    record_usage.push((row_ts_ms(&row), m, counts));
                }
            }
            _ => {}
        }
    })?;
    out.report.partial |= partial;
    // 优先采用更细粒度的 usage.record；仅当没有 usage.record 时回退到 step.end 用量，避免双计。
    let points = if !record_usage.is_empty() {
        record_usage
    } else {
        step_usage
    };
    for (ts_ms, m, counts) in points {
        push_usage(&mut out, ts_ms, m, counts);
    }
    if out.report.active_model.is_empty() && !current_model.is_empty() {
        out.report.active_model = current_model;
    }
    out.report
        .trend
        .drain(..out.report.trend.len().saturating_sub(512));
    Ok(out)
}

pub(crate) fn parse_grok(
    file: impl Read,
    summary_path: Option<&Path>,
    current: &impl Fn() -> bool,
) -> io::Result<ExtraReport> {
    let mut out = ExtraReport::default();
    let mut default_model = String::new();
    if let Some(path) = summary_path
        && let Ok(f) = File::open(path)
    {
        let mut bytes = Vec::new();
        if f.take(2 * 1024 * 1024).read_to_end(&mut bytes).is_ok()
            && let Ok(summary) = serde_json::from_slice::<Value>(
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
            )
        {
            default_model = clean_model_name(
                first_str(&summary, &["current_model_id", "model", "selectedModel"])
                    .or_else(|| first_str(&summary["info"], &["current_model_id", "model"])),
            );
        }
    }
    let mut pending_role: Option<&'static str> = None;
    let mut seen_calls = HashSet::<String>::new();

    let partial = for_each_jsonl(file, current, |_, line| {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            out.report.partial = true;
            return;
        };
        let update = row["params"]
            .get("update")
            .or_else(|| row.get("update"))
            .unwrap_or(&row);
        match first_str(update, &["sessionUpdate"]).unwrap_or_default() {
            "user_message_chunk" => {
                if update["content"]["_meta"].get("bash_command").is_none()
                    && pending_role != Some("user")
                {
                    out.report.activity[0] += 1;
                    pending_role = Some("user");
                }
            }
            "agent_message_chunk" => {
                if pending_role != Some("assistant") {
                    out.report.activity[1] += 1;
                    pending_role = Some("assistant");
                }
            }
            "tool_call" => {
                pending_role = None;
                let id = first_str(update, &["toolCallId", "tool_call_id", "id"]);
                if let Some(name) = first_str(update, &["title", "name", "toolName"])
                    && id.is_none_or(|id| seen_calls.insert(id.to_owned()))
                {
                    out.report.activity[2] += 1;
                    out.report.tools.record(name);
                }
            }
            _ => {}
        }
        let usage_val = row
            .get("usage")
            .or_else(|| row.pointer("/message/usage"))
            .or_else(|| update.get("usage"))
            .filter(|v| v.is_object());
        if let Some(counts) = usage_val.and_then(parse_usage_object) {
            let model_name = clean_model_name(
                first_str(&row, &["model"])
                    .or_else(|| row.pointer("/message/model").and_then(Value::as_str))
                    .or_else(|| first_str(update, &["model"])),
            );
            let model_name = if model_name.is_empty() {
                default_model.clone()
            } else {
                model_name
            };
            push_usage(&mut out, row_ts_ms(&row), model_name, counts);
        }
    })?;
    out.report.partial |= partial;
    if out.report.active_model.is_empty() && !default_model.is_empty() {
        out.report.active_model = default_model;
    }
    out.report
        .trend
        .drain(..out.report.trend.len().saturating_sub(512));
    Ok(out)
}

pub(crate) fn parse_gemini(
    file: impl Read,
    size: u64,
    current: &impl Fn() -> bool,
) -> io::Result<ExtraReport> {
    let mut out = ExtraReport::default();
    if size > MAX_JSON_BYTES {
        out.report.partial = true;
        return Ok(out);
    }
    let mut bytes = Vec::new();
    file.take(MAX_JSON_BYTES).read_to_end(&mut bytes)?;
    if !current() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let Ok(root) =
        serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
    else {
        out.report.partial = true;
        return Ok(out);
    };
    let Some(messages) = root["messages"].as_array() else {
        return Ok(out);
    };
    for msg in messages {
        if !current() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let tokens = &msg["tokens"];
        if tokens.is_null() {
            continue;
        }
        let input = tokens["input"].as_u64().unwrap_or(0);
        let output = tokens["output"].as_u64().unwrap_or(0);
        let cached = tokens["cached"].as_u64().unwrap_or(0);
        let counts = [input.saturating_sub(cached), output, cached, 0];
        let model_name = clean_model_name(msg["model"].as_str());
        push_usage(
            &mut out,
            parse_ts_ms(msg.get("timestamp")),
            model_name,
            counts,
        );
    }
    Ok(out)
}

pub(crate) fn parse_opencode_session(
    db_path: &Path,
    session_id: &str,
    current: &impl Fn() -> bool,
) -> io::Result<ExtraReport> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let meta = crate::local_fs::local_drive_metadata(db_path)
            .filter(|m| m.is_file())
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let candidate = super::reader::Candidate {
            path: db_path.to_path_buf(),
            size: meta.len(),
            modified: meta.modified()?,
            file_id: None,
        };
        let db = crate::session_history::adapters::open_opencode_db(&candidate)?;
        let mut out = ExtraReport::default();
        let sql = c"SELECT time_created, data FROM message WHERE session_id=?1 ORDER BY time_created ASC, id ASC LIMIT 120001";
        let mut msg_count = 0usize;
        db.query(sql, Some(session_id), current, |row| {
            msg_count += 1;
            if msg_count > 120_000 {
                out.report.partial = true;
                return Ok(false);
            }
            let Ok(msg) = serde_json::from_str::<Value>(&row.text(1)) else {
                out.report.partial = true;
                return Ok(true);
            };
            match first_str(&msg, &["role"]).unwrap_or_default() {
                "user" => out.report.activity[0] += 1,
                "assistant" => {
                    out.report.activity[1] += 1;
                    if let Some(counts) = msg.get("tokens").and_then(parse_usage_object) {
                        let model_name =
                            clean_model_name(first_str(&msg, &["modelID", "model_id", "model"]));
                        let ts_ms = row
                            .text(0)
                            .parse::<i64>()
                            .ok()
                            .and_then(|n| parse_ts_ms(Some(&Value::from(n))));
                        push_usage(&mut out, ts_ms, model_name, counts);
                    }
                }
                _ => {}
            }
            Ok(true)
        })?;
        let part_sql = c"SELECT data FROM part WHERE session_id=?1 LIMIT 120001";
        db.query(part_sql, Some(session_id), current, |row| {
            let Ok(part) = serde_json::from_str::<Value>(&row.text(0)) else {
                return Ok(true);
            };
            if part["type"] == "tool"
                && let Some(name) = first_str(&part, &["tool", "name"])
            {
                out.report.activity[2] += 1;
                out.report.tools.record(name);
            }
            Ok(true)
        })?;
        out.report
            .trend
            .drain(..out.report.trend.len().saturating_sub(512));
        Ok(out)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (db_path, session_id, current);
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// 将已启用（及本机默认未显式停用）的第三方 CLI 今日用量并入 `total`（供今日项目用量与底栏今日统计使用）。
pub(super) fn merge_daily_extra(
    sources: &super::reader::Sources,
    day: &super::Day,
    total: &mut Report,
    detect_missing: bool,
) {
    use super::super::adapters::{self, Kind};
    use std::time::SystemTime;

    const USAGE_KINDS: [Kind; 7] = [
        Kind::Antigravity,
        Kind::Pi,
        Kind::Omp,
        Kind::Kimi,
        Kind::Grok,
        Kind::OpenCode,
        Kind::Gemini,
    ];
    let day_start_sys = SystemTime::from(day.start);
    let day_start_ms = day.start.as_millisecond();
    let day_end_ms = day.end.as_millisecond();

    for kind in USAGE_KINDS {
        let root = match sources.extra.get(&kind) {
            Some(extra) if extra.enabled && kind.valid(&extra.path) => extra.path.clone(),
            Some(_) => continue,
            None if detect_missing => match kind.detect() {
                Some(path) => path,
                None => continue,
            },
            None => continue,
        };
        if kind == Kind::OpenCode {
            merge_daily_opencode(&root, day_start_ms, day_end_ms, total);
            continue;
        }
        // 只扫描今日修改过的会话文件，避免扫描历史全库。
        let (entries, _) = adapters::scan_modified_since(kind, &root, day_start_sys, &|| true);
        for entry in entries {
            let Ok(file) = entry.file.open() else {
                total.skipped += 1;
                continue;
            };
            let parsed = match kind {
                Kind::Antigravity => parse_antigravity(file, &|| true),
                Kind::Pi | Kind::Omp => parse_pi(file, &|| true),
                Kind::Kimi => parse_kimi(file, &|| true),
                Kind::Grok => {
                    let summary = entry.file.path.parent().map(|p| p.join("summary.json"));
                    parse_grok(file, summary.as_deref(), &|| true)
                }
                Kind::Gemini => parse_gemini(file, entry.file.size, &|| true),
                _ => continue,
            };
            let Ok(extra) = parsed else {
                total.skipped += 1;
                continue;
            };
            let mut session_rows = std::collections::BTreeMap::<String, [u64; 4]>::new();
            for ev in extra.events {
                let Some(ts_ms) = ev.timestamp_ms else {
                    total.partial = true;
                    continue;
                };
                if ts_ms < day_start_ms || ts_ms >= day_end_ms {
                    continue;
                }
                total.partial |= !add(session_rows.entry(ev.model).or_default(), ev.tokens);
            }
            if session_rows.is_empty() {
                continue;
            }
            total.counted += 1;
            let mut project = entry
                .cwd
                .filter(|p| p.is_absolute() && p.as_os_str().len() <= 4096)
                .map(|path| {
                    let project = total.projects.entry(path).or_default();
                    project.sessions += 1;
                    project
                });
            for (name, counts) in session_rows {
                if total.rows.len() >= super::MAX_MODELS && !total.rows.contains_key(&name) {
                    total.partial = true;
                    continue;
                }
                if let Some(project) = project.as_mut() {
                    total.partial |= !add(project.rows.entry(name.clone()).or_default(), counts);
                }
                total.partial |= !add(total.rows.entry(name).or_default(), counts);
            }
        }
    }
}

fn merge_daily_opencode(db_path: &Path, day_start_ms: i64, day_end_ms: i64, total: &mut Report) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let Ok(meta) = crate::local_fs::local_drive_metadata(db_path)
            .filter(|m| m.is_file())
            .ok_or(io::ErrorKind::NotFound)
        else {
            return;
        };
        let Ok(modified) = meta.modified() else {
            return;
        };
        let candidate = super::reader::Candidate {
            path: db_path.to_path_buf(),
            size: meta.len(),
            modified,
            file_id: None,
        };
        let Ok(db) = crate::session_history::adapters::open_opencode_db(&candidate) else {
            return;
        };
        let sql = c"SELECT m.session_id, s.directory, m.time_created, m.data
                    FROM message m LEFT JOIN session s ON s.id = m.session_id
                    ORDER BY m.time_created DESC LIMIT 50000";
        type SessionRows = (
            Option<std::path::PathBuf>,
            std::collections::BTreeMap<String, [u64; 4]>,
        );
        let mut by_session: HashMap<String, SessionRows> = HashMap::new();
        let _ = db.query(sql, None, &|| true, |row| {
            let ts_ms = row
                .text(2)
                .parse::<i64>()
                .ok()
                .and_then(|n| parse_ts_ms(Some(&Value::from(n))))
                .unwrap_or(0);
            if ts_ms < day_start_ms {
                return Ok(false);
            }
            if ts_ms >= day_end_ms {
                return Ok(true);
            }
            let sid = row.text(0);
            let Ok(msg) = serde_json::from_str::<Value>(&row.text(3)) else {
                return Ok(true);
            };
            if first_str(&msg, &["role"]) != Some("assistant") {
                return Ok(true);
            }
            let Some(counts) = msg.get("tokens").and_then(parse_usage_object) else {
                return Ok(true);
            };
            let model_name = clean_model_name(first_str(&msg, &["modelID", "model_id", "model"]));
            let dir = row.text(1);
            let cwd = (!dir.is_empty())
                .then(|| std::path::PathBuf::from(dir))
                .filter(|p| p.is_absolute() && p.as_os_str().len() <= 4096);
            let slot = by_session
                .entry(sid)
                .or_insert_with(|| (cwd, Default::default()));
            total.partial |= !add(slot.1.entry(model_name).or_default(), counts);
            Ok(true)
        });
        for (_, (cwd, rows)) in by_session {
            if rows.is_empty() {
                continue;
            }
            total.counted += 1;
            let mut project = cwd.map(|path| {
                let project = total.projects.entry(path).or_default();
                project.sessions += 1;
                project
            });
            for (name, counts) in rows {
                if total.rows.len() >= super::MAX_MODELS && !total.rows.contains_key(&name) {
                    total.partial = true;
                    continue;
                }
                if let Some(project) = project.as_mut() {
                    total.partial |= !add(project.rows.entry(name.clone()).or_default(), counts);
                }
                total.partial |= !add(total.rows.entry(name).or_default(), counts);
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (db_path, day_start_ms, day_end_ms, total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_history::{adapters::Kind, reader};
    use serde_json::json;

    #[test]
    fn parses_antigravity_pi_kimi_grok_and_opencode_live_metrics() -> io::Result<()> {
        let agy = [
            json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","created_at":"2026-12-27T12:15:23Z","content":"hi"}).to_string(),
            json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-27T12:15:24Z","model":"gemini-4-neon-high","input_tokens":1000,"cache_read_tokens":200,"output_tokens":50,"tool_calls":[{"name":"read_file"}]}).to_string(),
            // 同一 step_index 重复快照应覆写而不是双计。
            json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-27T12:15:25Z","model":"gemini-4-neon-high","input_tokens":1000,"cache_read_tokens":200,"output_tokens":80,"tool_calls":[{"name":"read_file"}]}).to_string(),
        ]
        .join("\n");
        let parsed = parse_antigravity(agy.as_bytes(), &|| true)?;
        assert_eq!(parsed.report.activity, [1, 1, 1]);
        assert_eq!(parsed.report.active_model, "gemini-4-neon-high");
        assert_eq!(parsed.report.effort.as_deref(), Some("high"));
        assert_eq!(parsed.report.totals(), [1000, 80, 200, 0]);
        assert_eq!(parsed.report.context, Some((1200, Some(1_000_000))));
        assert_eq!(parsed.report.tools.builtin["read_file"], 1);

        let pi = [
            json!({"type":"session","id":"pi-1","model":"claude-sonnet-4-6"}).to_string(),
            json!({"type":"message","message":{"role":"user","content":"hello"}}).to_string(),
            json!({"type":"message","timestamp":"2026-12-27T12:16:00Z","message":{"role":"assistant","content":[{"type":"toolCall","id":"c1","name":"bash"}],"usage":{"input":300,"output":40,"reasoning":10,"cacheRead":50,"cacheWrite":20}}}).to_string(),
        ]
        .join("\n");
        let parsed = parse_pi(pi.as_bytes(), &|| true)?;
        assert_eq!(parsed.report.activity, [1, 1, 1]);
        assert_eq!(parsed.report.active_model, "claude-sonnet-4-6");
        assert_eq!(parsed.report.totals(), [300, 50, 50, 20]);
        assert_eq!(parsed.report.tools.builtin["bash"], 1);

        let kimi = [
            json!({"type":"turn.prompt","input":"hello","model":"kimi-k2"}).to_string(),
            json!({"type":"context.append_loop_event","timestamp":"2026-12-27T12:17:00Z","event":{"type":"tool.call","id":"t1","name":"Shell"}}).to_string(),
            json!({"type":"context.append_loop_event","timestamp":"2026-12-27T12:17:01Z","event":{"type":"step.end","usage":{"input_tokens":10,"output_tokens":5}}}).to_string(),
            json!({"type":"usage.record","timestamp":"2026-12-27T12:17:02Z","usage":{"input_tokens":100,"output_tokens":20,"cached_tokens":30}}).to_string(),
        ]
        .join("\n");
        let parsed = parse_kimi(kimi.as_bytes(), &|| true)?;
        assert_eq!(parsed.report.activity, [1, 0, 1]);
        assert_eq!(parsed.report.active_model, "kimi-k2");
        assert_eq!(parsed.report.totals(), [70, 20, 30, 0]);
        assert_eq!(parsed.report.tools.builtin["Shell"], 1);

        let grok = [
            json!({"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"text":"hi"}}}}).to_string(),
            json!({"update":{"sessionUpdate":"agent_message_chunk","content":"ok"}}).to_string(),
            json!({"update":{"sessionUpdate":"tool_call","toolCallId":"g1","title":"grep"}}).to_string(),
            json!({"timestamp":"2026-12-27T12:18:00Z","model":"grok-4","usage":{"prompt_tokens":90,"completion_tokens":15,"cached_tokens":10}}).to_string(),
        ]
        .join("\n");
        let parsed = parse_grok(grok.as_bytes(), None, &|| true)?;
        assert_eq!(parsed.report.activity, [1, 1, 1]);
        assert_eq!(parsed.report.active_model, "grok-4");
        assert_eq!(parsed.report.totals(), [80, 15, 10, 0]);
        assert_eq!(parsed.report.tools.builtin["grep"], 1);

        #[cfg(any(windows, target_os = "macos"))]
        {
            let dir = tempfile::tempdir()?;
            let db = dir.path().join("opencode.db");
            let proj = dir.path().join("proj");
            std::fs::create_dir_all(&proj)?;
            let proj_str = proj.to_string_lossy().replace('\'', "''");
            crate::sqlite::execute_batch_for_test(
                &db,
                &format!(
                    "CREATE TABLE session(id,directory,title,time_updated);
                     CREATE TABLE message(id,session_id,time_created,data);
                     CREATE TABLE part(id,session_id,message_id,time_created,data);
                     INSERT INTO session VALUES ('ses_LIVE1','{proj_str}','demo',1766837800000);
                     INSERT INTO message VALUES ('m1','ses_LIVE1',1766837800000,'{{\"role\":\"user\"}}');
                     INSERT INTO message VALUES ('m2','ses_LIVE1',1766837801000,'{{\"role\":\"assistant\",\"modelID\":\"gpt-5\",\"tokens\":{{\"input\":400,\"output\":60,\"cache\":{{\"read\":100,\"write\":25}}}}}}');
                     INSERT INTO part VALUES ('p1','ses_LIVE1','m2',1766837801000,'{{\"type\":\"tool\",\"tool\":\"read\"}}');"
                ),
            )
            .unwrap();
            let parsed = parse_opencode_session(&db, "ses_LIVE1", &|| true)?;
            assert_eq!(parsed.report.activity, [1, 1, 1]);
            assert_eq!(parsed.report.active_model, "gpt-5");
            assert_eq!(parsed.report.totals(), [400, 60, 100, 25]);
            assert_eq!(parsed.report.tools.builtin["read"], 1);

            let mut sources = reader::Sources::default();
            sources.extra.insert(
                Kind::OpenCode,
                reader::Extra {
                    path: db,
                    enabled: true,
                },
            );
            let day =
                "2025-12-27T00:00:00Z".parse().unwrap().."2025-12-28T00:00:00Z".parse().unwrap();
            let mut daily = Report::default();
            merge_daily_extra(&sources, &day, &mut daily, false);
            assert_eq!(daily.counted, 1);
            assert_eq!(daily.totals(), [400, 60, 100, 25]);
            assert_eq!(daily.projects[&proj].sessions, 1);
        }
        Ok(())
    }

    #[test]
    fn antigravity_infers_context_window_and_effort_with_explicit_overrides() -> io::Result<()> {
        for (model, expected) in [
            ("gemini-4-neon-high", Some(1_000_000)),
            ("gemini-4-helium-xhigh", Some(1_000_000)),
            ("google/gemini-2.5-pro", Some(1_000_000)),
            ("gemini-1.5-pro", Some(2_000_000)),
            ("claude-sonnet-4-6", Some(1_000_000)),
            ("claude-opus-4-1", Some(200_000)),
            ("gemini-40", None),
            ("unknown-model", None),
        ] {
            assert_eq!(antigravity_window(model), expected, "{model}");
        }

        // 显式 thinking_level / context_window 优先于模型名推断；非档位后缀不误判为思考强度。
        let explicit = json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "model": "gemini-4-neon-high", "thinking_level": "medium", "context_window": 512_000,
            "input_tokens": 500, "cache_read_tokens": 1500, "output_tokens": 20
        })
        .to_string();
        let parsed = parse_antigravity(explicit.as_bytes(), &|| true)?;
        assert_eq!(parsed.report.effort.as_deref(), Some("medium"));
        assert_eq!(parsed.report.context, Some((2000, Some(512_000))));

        // 普通模型后缀（如 -pro）不视为思考强度；用量超过推断上限时不显示错误上限。
        let overflow = [
            json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "model": "gemini-2.5-pro", "input_tokens": 100, "output_tokens": 10
            })
            .to_string(),
            json!({
                "step_index": 2, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "model": "claude-opus-4-1", "input_tokens": 100, "cache_read_tokens": 250_000, "output_tokens": 10
            })
            .to_string(),
        ]
        .join("\n");
        let parsed = parse_antigravity(overflow.as_bytes(), &|| true)?;
        assert!(parsed.report.effort.is_none());
        assert_eq!(parsed.report.context, Some((250_100, None)));
        Ok(())
    }
}
