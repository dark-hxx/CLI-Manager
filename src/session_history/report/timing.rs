//! 按会话日志的时间戳估算请求耗时、首字与输出速度。
//!
//! 口径参照 cc-switch（MIT，github.com/farion1231/cc-switch）的会话日志估算：日志没有
//! 请求级计时，只能用时间戳相减；推不出来或结果不合理就留空，不补猜测值。
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

/// 合理耗时范围：过短多半是起点取错，过长多半夹了休眠或长时间重试。
const LATENCY_MS: std::ops::RangeInclusive<i64> = 100..=60 * 60 * 1000;
/// 输出越少，等待占比越大，速度越不可信。
const MIN_OUTPUT: u64 = 200;
const MIN_LATENCY_MS: i64 = 1_000;
const MIN_GENERATION_MS: i64 = 100;
/// 超过此值属于整包突发，不算生成速度。
const MAX_TPS: f64 = 10_000.;
const MAX_NODES: usize = 200_000;
const MAX_HOPS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub(super) struct Timing {
    /// 发出请求到回复结束，含首字等待。
    pub latency_ms: i64,
    pub first_token_ms: Option<i64>,
}

impl Timing {
    fn new(start_ms: i64, end_ms: i64, first_output_ms: Option<i64>) -> Option<Self> {
        let latency_ms = end_ms.checked_sub(start_ms)?;
        LATENCY_MS.contains(&latency_ms).then(|| Self {
            latency_ms,
            first_token_ms: first_output_ms
                .and_then(|at| at.checked_sub(start_ms))
                .filter(|ms| (1..=latency_ms).contains(ms)),
        })
    }

    /// 来源只给出整段耗时、没有首字时使用。
    pub(super) fn total(latency_ms: i64) -> Option<Self> {
        (latency_ms > 0).then_some(Self {
            latency_ms,
            first_token_ms: None,
        })
    }

    /// 每秒输出 Token。能推出首字时扣除等待，否则按整段耗时算，结果偏低。
    pub(super) fn speed(self, output: u64) -> Option<f64> {
        if output < MIN_OUTPUT || self.latency_ms < MIN_LATENCY_MS {
            return None;
        }
        let tps = |ms: i64| output as f64 * 1000. / ms as f64;
        let whole = tps(self.latency_ms);
        if whole > MAX_TPS {
            return None;
        }
        Some(
            self.first_token_ms
                .map(|first| self.latency_ms - first)
                .filter(|&ms| ms >= MIN_GENERATION_MS && tps(ms) <= MAX_TPS)
                .map_or(whole, tps),
        )
    }
}

fn stamp(raw: &str) -> Option<i64> {
    raw.parse::<jiff::Timestamp>()
        .ok()
        .map(|t| t.as_millisecond())
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    uuid: Option<String>,
    #[serde(rename = "parentUuid")]
    parent: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "requestRef")]
    request: Option<String>,
    #[serde(rename = "apiBlockIndex")]
    block: Option<u64>,
    #[serde(rename = "thinkingDurationMs")]
    thinking: Option<Value>,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    id: Option<String>,
    stop_reason: Option<String>,
}

struct Node {
    parent: Option<String>,
    at: Option<i64>,
    /// 附件行可能在回复开始后才补记，找起点时跳过。
    attachment: bool,
}

struct Reply {
    parent: Option<String>,
    request: Option<String>,
    from_first_block: bool,
    first_output: Option<i64>,
    end: Option<i64>,
    finished: bool,
}

/// Claude Code：一条回复分多行写入，起点沿父链查找，结束取最晚的内容块。
#[derive(Default)]
pub(super) struct ClaudeTimer {
    nodes: HashMap<String, Node>,
    requests: HashMap<String, i64>,
    replies: HashMap<String, Reply>,
}

impl ClaudeTimer {
    pub(super) fn observe(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<ClaudeLine>(line) else {
            return;
        };
        let at = row.timestamp.as_deref().and_then(stamp);
        let kind = row.kind.as_deref().unwrap_or_default();
        if kind == "api-request" {
            if let (Some(id), Some(at)) = (row.id, at)
                && self.requests.len() < MAX_NODES
            {
                self.requests.insert(id, at);
            }
            return;
        }
        if let Some(uuid) = row.uuid
            && self.nodes.len() < MAX_NODES
        {
            self.nodes.insert(
                uuid,
                Node {
                    parent: row.parent.clone(),
                    at,
                    attachment: kind == "attachment",
                },
            );
        }
        let Some(message) = row.message.filter(|_| kind == "assistant") else {
            return;
        };
        let Some(id) = message.id.filter(|id| !id.is_empty()) else {
            return;
        };
        if self.replies.len() >= MAX_NODES && !self.replies.contains_key(&id) {
            return;
        }
        let reply = self.replies.entry(id).or_insert_with(|| {
            // 旧版日志没有块序号，按首块处理。
            let from_first_block = row.block.is_none_or(|n| n == 0);
            // 只有思考块带生成时长；文字和工具块仅有写完的时刻，推不出首字。
            let thinking = row
                .thinking
                .as_ref()
                .and_then(Value::as_i64)
                .filter(|&ms| from_first_block && ms > 0);
            Reply {
                parent: row.parent,
                request: row.request,
                from_first_block,
                first_output: at.zip(thinking).map(|(at, ms)| at - ms),
                end: None,
                finished: false,
            }
        });
        reply.end = reply.end.max(at);
        reply.finished |= message.stop_reason.is_some();
    }

    pub(super) fn timing(&self, message_id: &str) -> Option<Timing> {
        let reply = self
            .replies
            .get(message_id)
            .filter(|r| r.finished && r.from_first_block)?;
        // 请求卡住后会原样重发，以实际发出时刻为准，不计卡住的时间。
        let sent = reply
            .request
            .as_ref()
            .and_then(|id| self.requests.get(id).copied());
        Timing::new(
            self.chain_start(reply.parent.as_deref()).max(sent)?,
            reply.end?,
            reply.first_output,
        )
    }

    fn chain_start(&self, parent: Option<&str>) -> Option<i64> {
        let mut cursor = parent?;
        for _ in 0..MAX_HOPS {
            let node = self.nodes.get(cursor)?;
            if !node.attachment {
                return node.at;
            }
            cursor = node.parent.as_deref()?;
        }
        None
    }
}

/// 只看行首就能判断种类，不解析可能很大的正文。
const HEAD: usize = 512;
/// 时间差不超过此值视为同一批写出。
const SAME_FLUSH_MS: i64 = 100;

enum CodexLine {
    /// 用户消息或轮次上下文：下一次请求只会在它之后发出。
    Boundary,
    ToolOutput,
    ModelOutput,
    /// 响应结束时写入的用量 `[输入, 缓存, 输出]`。
    Usage(Option<[u64; 3]>),
    /// 模型输出项开始生成的时刻。
    OutputStarted(i64),
    TurnReset,
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(haystack, needle)
}

fn head_str<'a>(head: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let rest = &head[find(head, key)? + key.len()..];
    std::str::from_utf8(&rest[..rest.iter().position(|&b| b == b'"')?]).ok()
}

pub(super) fn codex_counts(usage: &Value) -> Option<[u64; 3]> {
    Some([
        usage["input_tokens"].as_u64()?,
        usage["cached_input_tokens"].as_u64().unwrap_or(0),
        usage["output_tokens"].as_u64()?,
    ])
}

fn codex_line(line: &[u8]) -> Option<(i64, CodexLine)> {
    let head = &line[..line.len().min(HEAD)];
    let (envelope, payload) = head.split_at(find(head, b"\"payload\":{").unwrap_or(head.len()));
    let payload_type = || head_str(payload, b"\"type\":\"");
    let kind = match head_str(envelope, b"\"type\":\"")? {
        "turn_context" => CodexLine::Boundary,
        "token_usage_record" => CodexLine::Usage(
            serde_json::from_slice::<Value>(line)
                .ok()
                .and_then(|row| codex_counts(&row["payload"]["usage"])),
        ),
        "response_item" => match payload_type()? {
            "message" if head_str(payload, b"\"role\":\"")? == "assistant" => {
                CodexLine::ModelOutput
            }
            "message" => CodexLine::Boundary,
            "reasoning" => CodexLine::ModelOutput,
            item if item.ends_with("_output") => CodexLine::ToolOutput,
            item if item.ends_with("_call") => CodexLine::ModelOutput,
            _ => return None,
        },
        "event_msg" => match payload_type()? {
            "task_started" | "turn_aborted" => CodexLine::TurnReset,
            "item_completed" => {
                let item = &payload[find(payload, b"\"item\":{")?..];
                if !matches!(
                    head_str(item, b"\"type\":\"")?,
                    "Reasoning" | "AgentMessage"
                ) {
                    return None;
                }
                let row = serde_json::from_slice::<Value>(line).ok()?;
                CodexLine::OutputStarted(row["payload"]["started_at_ms"].as_i64()?)
            }
            _ => return None,
        },
        _ => return None,
    };
    Some((stamp(head_str(envelope, b"\"timestamp\":\"")?)?, kind))
}

/// Codex：按事件顺序估算，兼容用量在响应结束或工具跑完后才写入的版本。
#[derive(Default)]
pub(super) struct CodexTimer {
    boundary: Option<i64>,
    counted: Option<i64>,
    start: Option<i64>,
    last_output: Option<i64>,
    tool_after_output: Option<i64>,
    usage: Option<(i64, [u64; 3])>,
    first_output: Option<i64>,
}

impl CodexTimer {
    pub(super) fn observe(&mut self, line: &[u8]) {
        let Some((at, kind)) = codex_line(line) else {
            return;
        };
        match kind {
            CodexLine::Boundary => self.boundary = self.boundary.max(Some(at)),
            CodexLine::ToolOutput => {
                self.boundary = self.boundary.max(Some(at));
                if self.last_output.is_some() {
                    self.tool_after_output = Some(at);
                }
            }
            CodexLine::ModelOutput => {
                if self.start.is_none() {
                    // 旧版会在用量之后补写上一次的输出，不属于下一次请求。
                    if self.counted.is_some_and(|t| at - t <= SAME_FLUSH_MS) {
                        return;
                    }
                    self.start = self.boundary;
                }
                self.last_output = Some(at);
                self.tool_after_output = None;
            }
            CodexLine::Usage(counts) => self.usage = counts.map(|counts| (at, counts)),
            CodexLine::OutputStarted(started) => {
                self.first_output = Some(self.first_output.map_or(started, |t| t.min(started)));
            }
            CodexLine::TurnReset => {
                *self = Self {
                    boundary: self.boundary.max(Some(at)),
                    counted: self.counted,
                    ..Self::default()
                };
            }
        }
    }

    /// 遇到一次有效用量时结算，并以此作为下一次请求的起点。
    pub(super) fn finish(&mut self, at: Option<i64>, last: Option<[u64; 3]>) -> Option<Timing> {
        let done = std::mem::take(self);
        self.boundary = done.boundary.max(at);
        self.counted = at;

        let recorded = done
            .usage
            .filter(|(_, counts)| last.is_none_or(|last| last == *counts))
            .map(|(at, _)| at);
        let waited_for_tools = done
            .tool_after_output
            .is_some_and(|tool| at.is_none_or(|at| at - tool <= SAME_FLUSH_MS));
        let end = recorded.or(if waited_for_tools {
            done.last_output
        } else {
            at
        })?;
        Timing::new(done.start.or(done.boundary)?, end, done.first_output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude(rows: &[Value]) -> ClaudeTimer {
        let mut timer = ClaudeTimer::default();
        for row in rows {
            timer.observe(row.to_string().as_bytes());
        }
        timer
    }

    fn block(parent: &str, uuid: &str, at: &str, index: u64) -> Value {
        json!({"type":"assistant","uuid":uuid,"parentUuid":parent,"timestamp":at,
            "requestRef":"r1","apiBlockIndex":index,"message":{"id":"m1","stop_reason":"end_turn"}})
    }

    #[test]
    fn claude_times_from_resent_request_to_last_block() {
        let mut thinking = block("a1", "b1", "2026-12-26T01:00:15Z", 0);
        thinking["thinkingDurationMs"] = json!(3000);
        let rows = [
            json!({"type":"user","uuid":"u1","timestamp":"2026-12-26T01:00:00Z","message":{"content":"hi"}}),
            json!({"type":"attachment","uuid":"a1","parentUuid":"u1","timestamp":"2026-12-26T01:00:14Z"}),
            json!({"type":"api-request","id":"r1","timestamp":"2026-12-26T01:00:10Z"}),
            thinking,
            block("b1", "b2", "2026-12-26T01:00:20Z", 1),
        ];
        let timing = claude(&rows).timing("m1").unwrap();
        assert_eq!(timing.latency_ms, 10_000);
        assert_eq!(timing.first_token_ms, Some(2_000));
        assert_eq!(timing.speed(800), Some(100.));

        // 没有请求记录时退回父链，并跳过附件行。
        let old = claude(&[rows[0].clone(), rows[1].clone(), rows[4].clone()]);
        assert_eq!(old.timing("m1"), None, "首块缺失时不估算");
        let old = claude(&[
            rows[0].clone(),
            rows[1].clone(),
            block("a1", "b1", "2026-12-26T01:00:20Z", 0),
        ]);
        let timing = old.timing("m1").unwrap();
        assert_eq!((timing.latency_ms, timing.first_token_ms), (20_000, None));
    }

    #[test]
    fn codex_handles_usage_records_late_counts_and_resets() {
        let feed = |timer: &mut CodexTimer, rows: &[Value]| {
            for row in rows {
                // 真实日志按 timestamp、type、payload 排列，键序不能打乱。
                let line = format!(
                    r#"{{"timestamp":{},"type":{},"payload":{}}}"#,
                    row[0],
                    row[1],
                    row[2].as_str().unwrap()
                );
                timer.observe(line.as_bytes());
            }
        };
        let user = json!([
            "2026-12-26T01:00:00Z",
            "response_item",
            r#"{"type":"message","role":"user"}"#
        ]);
        let call = json!([
            "2026-12-26T01:00:10Z",
            "response_item",
            r#"{"type":"custom_tool_call"}"#
        ]);
        let output = json!([
            "2026-12-26T01:00:40Z",
            "response_item",
            r#"{"type":"custom_tool_call_output"}"#
        ]);
        let at = stamp("2026-12-26T01:00:40.010Z");
        let started = stamp("2026-12-26T01:00:04Z").unwrap();
        let item = json!([
            "2026-12-26T01:00:09Z",
            "event_msg",
            format!(
                r#"{{"type":"item_completed","item":{{"type":"AgentMessage"}},"started_at_ms":{started}}}"#
            )
        ]);
        let usage = json!([
            "2026-12-26T01:00:12Z",
            "token_usage_record",
            r#"{"usage":{"input_tokens":9,"cached_input_tokens":1,"output_tokens":5}}"#
        ]);

        let mut timer = CodexTimer::default();
        feed(
            &mut timer,
            &[user.clone(), item, call.clone(), usage, output.clone()],
        );
        assert_eq!(
            timer.finish(at, Some([9, 1, 5])),
            Some(Timing {
                latency_ms: 12_000,
                first_token_ms: Some(4_000)
            })
        );

        // 旧版等工具跑完才写用量：以最后一个输出项为结束，不计工具耗时。
        let mut timer = CodexTimer::default();
        feed(&mut timer, &[user.clone(), call, output]);
        assert_eq!(timer.finish(at, None), Timing::total(10_000));

        // 中断的一轮不沿用旧起点。
        let mut timer = CodexTimer::default();
        feed(
            &mut timer,
            &[
                user,
                json!([
                    "2026-12-26T01:00:30Z",
                    "event_msg",
                    r#"{"type":"turn_aborted"}"#
                ]),
            ],
        );
        assert_eq!(timer.finish(at, None), Timing::total(10_010));
    }

    #[test]
    fn speed_skips_short_or_bursty_replies() {
        let timing = |latency_ms, first_token_ms| Timing {
            latency_ms,
            first_token_ms,
        };
        assert_eq!(timing(10_000, None).speed(199), None);
        assert_eq!(timing(999, None).speed(500), None);
        assert_eq!(timing(1_000, None).speed(20_000), None);
        // 扣除首字后不合理时退回整段耗时。
        assert_eq!(timing(10_000, Some(9_990)).speed(1_000), Some(100.));
        assert_eq!(Timing::new(0, 50, None), None);
        assert_eq!(
            Timing::new(0, 5_000, Some(6_000)).unwrap().first_token_ms,
            None
        );
    }
}
