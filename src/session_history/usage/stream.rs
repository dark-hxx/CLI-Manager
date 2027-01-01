//! 逐行共享累计高水位。汇总层只保留模型计数，关联面板的活动明细不落盘。
use super::*;
use serde::Serialize;
use std::io::{self, BufRead, BufReader};

const MAX_LINE: usize = 1024 * 1024;
type Rows = BTreeMap<String, [u64; 4]>;

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Progress {
    last: [u64; 3],
    high: u64,
    active: String,
    pub(super) all: Rows,
    pub(super) today: Rows,
    pub(super) partial: bool,
    pub(super) undated: bool,
}

impl Progress {
    pub(super) fn valid(&self) -> bool {
        self.last.iter().all(|&n| n <= MAX_COUNT)
            && self.last[1] <= self.last[0]
            && self.high <= 2 * MAX_COUNT
            && (self.active.is_empty() || crate::provider::model_name(&self.active))
            && [&self.all, &self.today].into_iter().all(|rows| {
                rows.len() <= MAX_MODELS
                    && rows.iter().all(|(k, counts)| {
                        (k.is_empty() || crate::provider::model_name(k))
                            && counts.iter().all(|&n| n <= 100_000 * MAX_COUNT)
                    })
            })
    }

    fn record(&mut self, model: &str, values: [u64; 4], today: bool) {
        if values == [0; 4] {
            return;
        }
        if values.iter().any(|&n| n > MAX_COUNT)
            || (self.all.len() >= MAX_MODELS && !self.all.contains_key(model))
        {
            self.partial = true;
            return;
        }
        self.partial |= !add(self.all.entry(model.to_owned()).or_default(), values);
        if today {
            self.partial |= !add(self.today.entry(model.to_owned()).or_default(), values);
        }
    }

    fn in_day(&mut self, day: Option<&Day>, stamp: Option<&serde_json::Value>) -> bool {
        let Some(day) = day else { return false };
        match stamp
            .and_then(|s| s.as_str())
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        {
            Some(ts) => day.contains(&ts),
            None => {
                self.undated = true;
                false
            }
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Stream {
    pub(super) progress: Progress,
    pub(super) detail: Report,
    // 直接调用与它的完成事件可能落在两次增量采样中，去重编号须随流保留。
    seen: HashSet<String>,
    codex_messages: CodexMessages,
    // Live detail only; never carry a relay's limit across a model change.
    reported_limit: Option<u64>,
    pub(super) offset: u64,
    // 子代理自己的记录：侧链行就是正文，只累计用量，不取活动明细。
    pub(super) agent: bool,
    // 主会话的 Claude 回复编号。分叉的子代理会带上主会话的最后一条回复，据此去重。
    pub(super) replies: HashSet<String>,
}

// 只匹配原生 rollout 固定开头的顶层类型。不要搜索正文中的 type（压缩记录内会嵌套旧事件）。
fn irrelevant_codex_line(line: &[u8], linked: bool) -> bool {
    let prefix = &line[..line.len().min(256)];
    let body = if let Some(ts) = prefix.strip_prefix(b"{\"timestamp\":\"") {
        let Some(end) = ts.iter().position(|&b| b == b'"') else {
            return false;
        };
        &ts[end + 1..]
    } else if let Some(body) = prefix.strip_prefix(b"{") {
        body
    } else {
        return false;
    };
    // 新版 Codex 在时间与类型之间插入递增的 ordinal。
    let body = if let Some(number) = body.strip_prefix(b",\"ordinal\":") {
        let digits = number.iter().take_while(|b| b.is_ascii_digit()).count();
        &number[digits..]
    } else {
        body
    };
    let Some(kind) = body
        .strip_prefix(b",\"type\":\"")
        .or_else(|| body.strip_prefix(b"\"type\":\""))
    else {
        return false;
    };
    kind.starts_with(b"compacted\"")
        || kind.starts_with(b"world_state\"")
        || kind.starts_with(b"token_usage_record\"")
        || (!linked && kind.starts_with(b"response_item\""))
        || kind.starts_with(b"response_item\",\"payload\":{\"type\":\"message\"")
        || kind.starts_with(b"response_item\",\"payload\":{\"type\":\"reasoning\"")
        || kind.starts_with(b"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\"")
        || kind.starts_with(b"response_item\",\"payload\":{\"type\":\"function_call_output\"")
        || (!linked && kind.starts_with(b"event_msg\",\"payload\":{\"type\":\"item_completed\""))
}

// 分段跳过巨型图片/工具行，不使用无界的 read_line。偏移只推进到已完成的换行。
impl Stream {
    pub(super) fn consume(
        &mut self,
        tool: Tool,
        input: impl Read,
        current: &impl Fn() -> bool,
        linked: Option<&str>,
        day: Option<&Day>,
    ) -> io::Result<()> {
        let result = &mut self.detail;
        let state = &mut self.progress;
        let mut last = state.last;
        let mut active = std::mem::take(&mut state.active);
        let mut messages = HashMap::new();
        let mut reader = BufReader::with_capacity(128 * 1024, input);
        let mut buffer = Vec::new();
        let mut pos = self.offset;
        let mut i = usize::from(pos != 0);
        loop {
            if !current() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            buffer.clear();
            let len = (&mut reader)
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut buffer)?;
            if len == 0 {
                break;
            }
            pos += len as u64;
            // 工具记录不含用量，过长跳过时只少计一次调用，不算用量不完整。
            let no_usage = tool == Tool::Codex && irrelevant_codex_line(&buffer, false);
            let irrelevant = no_usage && (linked.is_none() || irrelevant_codex_line(&buffer, true));
            let oversized = len > MAX_LINE;
            while oversized && !buffer.ends_with(b"\n") {
                if !current() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                buffer.clear();
                let n = (&mut reader)
                    .take(MAX_LINE as u64)
                    .read_until(b'\n', &mut buffer)?;
                if n == 0 {
                    break;
                }
                pos += n as u64;
            }
            let complete = buffer.ends_with(b"\n");
            if complete {
                self.offset = pos;
            } else if linked.is_some() || self.agent {
                break;
            }
            if oversized || irrelevant {
                state.partial |= !no_usage;
                i += 1;
                continue;
            }
            let line = if i == 0 {
                buffer.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buffer)
            } else {
                &buffer
            };
            i += 1;
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let Ok(record) = serde_json::from_slice::<Line>(line) else {
                state.partial = true;
                continue;
            };
            if record.meta || (record.side && !self.agent) {
                continue;
            }
            // 分叉记录会抄入主会话的历史和累计值，无法可靠拆分，不冒充子代理用量。
            if self.agent && tool == Tool::Codex && record.kind == "session_meta" && i != 1 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(parent) = linked {
                match (tool, record.kind.as_str()) {
                    (Tool::Claude, "user" | "assistant")
                        if record.session_id.as_deref() != Some(parent) =>
                    {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    // 首行由 discovery 校验。中途再遇到会话头，不能继续沿用之前的计数。
                    (Tool::Codex, "session_meta") if i != 1 => {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    _ => {}
                }
                result.activity(
                    tool,
                    &record,
                    line,
                    &mut self.seen,
                    &mut self.codex_messages,
                );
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
                        result.effort =
                            effort(record.payload.as_ref().and_then(|p| p.effort.as_ref()));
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
                    if linked.is_some()
                        && let Some(last) = &info.last_token_usage
                    {
                        let count = |key| last.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
                        let used = match count("total_tokens") {
                            0 => count("input_tokens").saturating_add(count("output_tokens")),
                            n => n,
                        };
                        let limit = info.model_context_window.as_ref().and_then(|v| v.as_u64());
                        result.set_context(used, limit);
                    }
                    let Some(count) = info.total_token_usage else {
                        continue;
                    };
                    let now = [
                        count.input_tokens,
                        count.cached_input_tokens,
                        count.output_tokens,
                    ];
                    // 首个累计值若大于本次用量，多出的部分继承自主会话。
                    if self.agent
                        && state.high == 0
                        && let Some(own) = &info.last_token_usage
                    {
                        let own = |key| own.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
                        last = [
                            now[0].saturating_sub(own("input_tokens")),
                            now[1].saturating_sub(own("cached_input_tokens")),
                            now[2].saturating_sub(own("output_tokens")),
                        ];
                    }
                    // 不重复计入旧快照，也不将 reasoning_output_tokens 再加到 output_tokens。
                    let high = count
                        .total_tokens
                        .unwrap_or_else(|| now[0].saturating_add(now[2]));
                    if high <= state.high {
                        continue;
                    }
                    if high > 2 * MAX_COUNT || now == last {
                        continue;
                    }
                    if now
                        .iter()
                        .zip(last)
                        .any(|(&n, old)| n < old || n > MAX_COUNT)
                        || now[1] - last[1] > now[0] - last[0]
                    {
                        state.partial = true;
                        continue;
                    }
                    let read = now[1] - last[1];
                    let included = state.in_day(day, record.timestamp.as_ref());
                    if linked.is_some() {
                        result.active_model.clone_from(&active);
                        result.trend.push(now[0] - last[0] + now[2] - last[2]);
                    }
                    state.record(
                        &active,
                        [now[0] - last[0] - read, now[2] - last[2], read, 0],
                        included,
                    );
                    last = now;
                    state.high = high;
                }
                (Tool::Claude, "assistant") => {
                    let Some(message) = record
                        .message
                        .filter(|m| m.role.as_deref() == Some("assistant"))
                    else {
                        continue;
                    };
                    let Some(c) = message.usage else { continue };
                    let counts = [
                        c.input_tokens,
                        c.output_tokens,
                        c.cache_read_input_tokens,
                        c.cache_creation_input_tokens,
                    ];
                    let label = model(message.model);
                    if linked.is_some() && counts != [0; 4] {
                        if result.active_model != label || label.is_empty() {
                            self.reported_limit = None;
                        }
                        let reported = [
                            c.context_window_size.as_ref(),
                            c.model_context_window.as_ref(),
                            c.context_window.as_ref(),
                            message.context_window.as_ref(),
                            message.model_context_window.as_ref(),
                            record.context_window.as_ref(),
                            record.model_context_window.as_ref(),
                        ]
                        .into_iter()
                        .flatten()
                        .find_map(reported_window);
                        self.reported_limit = reported.or(self.reported_limit);
                        result.active_model.clone_from(&label);
                        result.effort = effort(record.effort.as_ref());
                        let used = counts[0]
                            .saturating_add(counts[2])
                            .saturating_add(counts[3]);
                        result.set_context(
                            used,
                            self.reported_limit.or_else(|| claude_window(&label)),
                        );
                    }
                    let included = state.in_day(day, record.timestamp.as_ref());
                    if let Some(id) = message.id.filter(|s| !s.is_empty()) {
                        if self.agent && self.replies.contains(&id) {
                            continue;
                        }
                        // Claude 一个回复可多次上报，用最后的快照替换而非相加。
                        let key = (id, record.request_id);
                        if key.0.len() > 512
                            || key.1.as_ref().is_some_and(|r| r.len() > 512)
                            || (messages.len() >= 100_000 && !messages.contains_key(&key))
                        {
                            state.partial = true;
                            continue;
                        }
                        messages.insert(key, (i, label, counts, included));
                    } else {
                        if linked.is_some() && counts.iter().all(|&n| n <= MAX_COUNT) {
                            result.trend.push(counts.iter().sum());
                        }
                        state.record(&label, counts, included);
                    }
                }
                _ => {}
            }
            if result.trend.len() > 1024 {
                result.trend.drain(..512);
            }
        }
        if linked.is_some() {
            self.replies = messages.keys().map(|(id, _)| id.clone()).collect();
        }
        let mut messages: Vec<_> = messages.into_values().collect();
        if linked.is_some() {
            messages.sort_by_key(|v| v.0);
        }
        for (_, name, values, included) in messages {
            if linked.is_some() && values.iter().all(|&n| n <= MAX_COUNT) {
                result.trend.push(values.iter().sum());
            }
            state.record(&name, values, included);
        }
        result.trend.drain(..result.trend.len().saturating_sub(512));
        state.last = last;
        state.active = active;
        result.partial = state.partial;
        Ok(())
    }
}
