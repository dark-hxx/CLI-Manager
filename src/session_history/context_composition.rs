//! 从会话日志还原最近一次主线程请求的上下文构成，各来源的解析在同名子模块。
//! 估算值只用于分摊，总量始终等于该请求的真实 usage；仅保留计数与名称，不保留正文。

mod antigravity;
mod claude;
mod codex;
mod linear;
#[cfg(test)]
mod tests;

use crate::model::Tool;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    sync::Arc,
};

// 单行上限只防异常文件；含内嵌图片的正常记录远小于此值。
const MAX_LINE: u64 = 64 * 1024 * 1024;
const TAIL_CHECK_BYTES: usize = 256;
const IMAGE_TOKENS: f64 = 1500.0;
// 签名是加密后的思考内容；正文为空时按长度粗估，避免把思考占用算到别的分类。
const THINKING_SIGNATURE_RATIO: f64 = 0.2;
const TOOL_CALL_OVERHEAD: f64 = 8.0;
const CALIBRATION_WINDOW: usize = 12;
const CALIBRATION_DYNAMIC_SHARE: f64 = 0.03;
const MIN_DYNAMIC_SCALE_RATIO: f64 = 0.25;
const MAX_ITEMS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    System,
    Tools,
    Mcp,
    Skills,
    Memory,
    Files,
    ToolResults,
    Conversation,
    Inferred,
}

impl Kind {
    // 随会话增长的分类；其余分类在会话内基本不变，单独校准。
    fn is_dynamic(self) -> bool {
        matches!(self, Kind::Files | Kind::ToolResults | Kind::Conversation)
    }
}

// Key 由界面翻译，Text 是文件名、工具名等原样展示的名称。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Label {
    Key(&'static str),
    Text(Arc<str>),
}

#[derive(Clone)]
struct Contribution {
    kind: Kind,
    label: Label,
    tokens: f64,
}

impl Contribution {
    // 构造一条估算贡献。
    fn new(kind: Kind, label: Label, tokens: f64) -> Self {
        Self {
            kind,
            label,
            tokens,
        }
    }

    // 构造会话内容类贡献，名称由界面翻译。
    fn conversation(key: &'static str, tokens: f64) -> Self {
        Self::new(Kind::Conversation, Label::Key(key), tokens)
    }
}

type Totals = BTreeMap<Kind, BTreeMap<Label, (f64, u64)>>;

// 校准点：某个早期请求的真实总量与当时的估算。
type Calibration = (u64, Totals);

// 逐条接收日志记录，并能随时计算最近一次请求的构成。
trait ContextLog: Send {
    fn set_fixed_hints(&mut self, _hints: &[Contribution]) {}
    fn push_record(&mut self, record: &Value);
    fn compose(&self) -> Option<Composition>;
}

// 已消费的位置与末尾字节，用于只解析新增的完整行。
#[derive(Default)]
struct LogTail {
    offset: u64,
    bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) label: Label,
    pub(crate) count: u64,
    pub(crate) tokens: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Segment {
    pub(crate) kind: Kind,
    pub(crate) tokens: u64,
    pub(crate) items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub(crate) struct Composition {
    pub(crate) total: u64,
    /// 日志缺少工具定义，含推算分类。
    pub(crate) partial: bool,
    pub(crate) segments: Vec<Segment>,
}

/// 单个会话的解析状态，只解析新增的完整行。
pub(crate) struct CompositionLog {
    tool: Tool,
    tail: LogTail,
    log: Box<dyn ContextLog>,
    hints: Vec<Contribution>,
    hints_loaded: bool,
    latest: Option<Arc<Composition>>,
}

impl CompositionLog {
    /// 只支持本机能可靠关联主会话的来源。
    pub(crate) fn new(tool: Tool) -> Option<Self> {
        let log: Box<dyn ContextLog> = match tool {
            Tool::Claude => Box::new(claude::ClaudeLog::default()),
            Tool::Codex => Box::new(codex::CodexLog::default()),
            Tool::Agy => Box::new(antigravity::AntigravityLog::default()),
            _ => return None,
        };
        Some(Self {
            tool,
            tail: LogTail::default(),
            log,
            hints: Vec::new(),
            hints_loaded: false,
            latest: None,
        })
    }

    /// 在后台线程按需加载本机固定上下文线索（仅 Antigravity：工作区规则与 Skills 清单）。
    /// 只用于细拆日志缺失的固定开销，不改变 `partial` 标记，也不保留文件正文。
    pub(crate) fn ensure_local_hints(&mut self, root: &std::path::Path, cwd: &std::path::Path) {
        if self.hints_loaded {
            return;
        }
        self.hints_loaded = true;
        if self.tool == Tool::Agy {
            self.hints = antigravity::local_fixed_hints(root, cwd);
            if !self.hints.is_empty() {
                self.log.set_fixed_hints(&self.hints);
                self.latest = self.log.compose().map(Arc::new);
            }
        }
    }

    /// 返回最近一次请求的构成；尚无请求时为空。失败后从头解析。
    pub(crate) fn read(
        &mut self,
        file: &mut File,
        current: &impl Fn() -> bool,
    ) -> std::io::Result<Option<Arc<Composition>>> {
        let result = self.update(file, current);
        if result.is_err() {
            self.reset();
        }
        result?;
        Ok(self.latest.clone())
    }

    /// Parse context composition from a strictly in-memory `RemoteLogBuffer`.
    /// Explicitly skips `ensure_local_hints`.
    pub(crate) fn read_remote(
        &mut self,
        buffer: &crate::remote::RemoteLogBuffer,
        cursor: &mut crate::remote::RemoteLogCursor,
        current: &impl Fn() -> bool,
    ) -> std::io::Result<Option<Arc<Composition>>> {
        let delta = buffer.read_since(cursor, 4 * 1024 * 1024);
        let lines = match delta {
            crate::remote::LogDelta::Unchanged => return Ok(self.latest.clone()),
            crate::remote::LogDelta::Reset { lines, .. } => {
                self.reset();
                self.hints_loaded = true;
                lines
            }
            crate::remote::LogDelta::Append { lines, .. } => lines,
        };
        let mut changed = false;
        for (i, line) in lines.split(|&b| b == b'\n').enumerate() {
            if i % 64 == 0 && !current() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            if let Ok(record) = serde_json::from_slice::<Value>(line) {
                self.log.push_record(&record);
                changed = true;
            }
        }
        if changed {
            self.latest = self.log.compose().map(Arc::new);
        }
        Ok(self.latest.clone())
    }

    fn update(&mut self, file: &mut File, current: &impl Fn() -> bool) -> std::io::Result<()> {
        if !self.tail.is_append_only(file)? {
            self.reset();
        }
        let before = self.tail.offset;
        let log = &mut self.log;
        self.tail
            .read_new(file, current, |record| log.push_record(record))?;
        if self.tail.offset != before {
            self.latest = self.log.compose().map(Arc::new);
        }
        Ok(())
    }

    fn reset(&mut self) {
        let hints = std::mem::take(&mut self.hints);
        let hints_loaded = self.hints_loaded;
        if let Some(mut new) = Self::new(self.tool) {
            if !hints.is_empty() {
                new.log.set_fixed_hints(&hints);
            }
            new.hints = hints;
            new.hints_loaded = hints_loaded;
            *self = new;
        }
    }
}

impl LogTail {
    // 比较已消费位置之前的字节；文件变短或被改写时返回 false，需要重新解析。
    fn is_append_only(&self, file: &mut File) -> std::io::Result<bool> {
        if file.metadata()?.len() < self.offset {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.offset - self.bytes.len() as u64))?;
        let mut current = vec![0; self.bytes.len()];
        file.read_exact(&mut current)?;
        Ok(current == self.bytes)
    }

    // 从上次的完整行末尾续读；调用方已不再关心结果时中止。CLI 可能正在写入最后一行，未换行的内容留到下次。
    fn read_new(
        &mut self,
        file: &mut File,
        current: &impl Fn() -> bool,
        mut push: impl FnMut(&Value),
    ) -> std::io::Result<()> {
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut line = Vec::new();
        loop {
            if !current() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            line.clear();
            let read = reader
                .by_ref()
                .take(MAX_LINE)
                .read_until(b'\n', &mut line)?;
            if read as u64 == MAX_LINE {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            if read == 0 || line.last() != Some(&b'\n') {
                return Ok(());
            }
            self.offset += read as u64;
            self.bytes
                .extend_from_slice(&line[line.len().saturating_sub(TAIL_CHECK_BYTES)..]);
            let excess = self.bytes.len().saturating_sub(TAIL_CHECK_BYTES);
            self.bytes.drain(..excess);
            if let Ok(record) = serde_json::from_slice::<Value>(&line) {
                push(&record);
            }
        }
    }
}

// 估算文本 Token：CJK 约 0.9/字，其余约 3.6 字符/Token。只用于类别间的相对比例。
fn estimate(text: &str) -> f64 {
    let (mut wide, mut other) = (0u64, 0u64);
    for ch in text.chars() {
        if matches!(ch, '\u{2E80}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
        {
            wide += 1;
        } else {
            other += 1;
        }
    }
    wide as f64 * 0.9 + other as f64 / 3.6
}

// 字符串按正文估算，其他 JSON 按紧凑序列化估算，空值为 0。
fn estimate_value(value: Option<&Value>) -> f64 {
    match value {
        None | Some(Value::Null) => 0.0,
        Some(Value::String(text)) => estimate(text),
        Some(other) => estimate(&other.to_string()),
    }
}

fn text_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn array_at<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text_label(value: &str) -> Label {
    Label::Text(Arc::from(value))
}

// 从 `mcp__server__tool` 拆出服务器名与工具名，只有服务器时工具名为空；内置工具返回 None。
pub(super) fn mcp_parts(tool_name: &str) -> Option<(&str, &str)> {
    let rest = tool_name.strip_prefix("mcp__")?;
    Some(rest.split_once("__").unwrap_or((rest, "")))
}

fn mcp_server(tool_name: &str) -> Option<&str> {
    mcp_parts(tool_name).map(|(server, _)| server)
}

// 估算一项工具定义，MCP 工具按服务器归并。
fn tool_definition(tool: &Value) -> Option<Contribution> {
    let name = text_at(tool, "name")?;
    let schema = ["schema", "input_schema", "parameters"]
        .iter()
        .find_map(|key| tool.get(key));
    let tokens = estimate(name) + estimate_value(tool.get("description")) + estimate_value(schema);
    let (kind, label) = match mcp_server(name) {
        Some(server) => (Kind::Mcp, server),
        None => (Kind::Tools, name),
    };
    Some(Contribution::new(kind, text_label(label), tokens))
}

// 思考正文可见时按正文估算，否则按加密内容的长度粗估。
fn thinking_tokens(visible: Option<&Value>, hidden: Option<&str>) -> f64 {
    let visible = estimate_value(visible);
    if visible > 0.0 {
        visible
    } else {
        hidden.map_or(0, str::len) as f64 * THINKING_SIGNATURE_RATIO
    }
}

// 估算一次工具调用的名称与参数。
fn tool_call(name: &str, input: Option<&Value>) -> Contribution {
    Contribution::conversation(
        "toolCalls",
        estimate(name) + estimate_value(input) + TOOL_CALL_OVERHEAD,
    )
}

// 读取文件的结果归入文件内容，其余按工具名归入工具结果。
fn tool_result(name: Option<&str>, file: Option<&str>, tokens: f64) -> Contribution {
    match (file, name) {
        (Some(path), _) => Contribution::new(Kind::Files, text_label(path), tokens),
        (None, Some(name)) => Contribution::new(Kind::ToolResults, text_label(name), tokens),
        (None, None) => Contribution::new(Kind::ToolResults, Label::Key("otherTools"), tokens),
    }
}

// 估算工具结果内容；图片按固定值计，不使用 base64 长度。
fn tool_result_tokens(content: Option<&Value>) -> f64 {
    match content {
        Some(Value::Array(blocks)) => blocks
            .iter()
            .map(|block| match text_at(block, "type") {
                Some("image" | "document" | "input_image") => IMAGE_TOKENS,
                Some("text" | "input_text" | "output_text") => estimate_value(block.get("text")),
                _ => estimate(&block.to_string()),
            })
            .sum(),
        other => estimate_value(other),
    }
}

// 把贡献累加到对应分类与名称。
fn add_all(totals: &mut Totals, contributions: &[Contribution]) {
    for contribution in contributions {
        let items = totals.entry(contribution.kind).or_default();
        let item = items.entry(contribution.label.clone()).or_insert((0.0, 0));
        item.0 += contribution.tokens;
        item.1 += 1;
    }
}

// 在前几个请求中选择会话内容占比很低、且尽量靠后的一个，作为固定部分的校准点。
fn pick_calibration(candidates: impl Iterator<Item = Calibration>) -> Option<Calibration> {
    let mut chosen = None;
    for candidate in candidates.take(CALIBRATION_WINDOW) {
        let (fixed, dynamic) = split_sums(&candidate.1);
        if chosen.is_none() || dynamic <= (fixed + dynamic) * CALIBRATION_DYNAMIC_SHARE {
            chosen = Some(candidate);
        }
    }
    chosen
}

// 按真实总量分摊估算值；没有工具定义记录时，校准点的差额计为推算部分。
fn compose_request(
    request_total: u64,
    mut totals: Totals,
    calibration: Option<&Calibration>,
    tools_recorded: bool,
) -> Composition {
    let total = request_total as f64;
    let mut fixed_scale = 1.0;
    if let Some((real, baseline)) = calibration {
        let (fixed, dynamic) = split_sums(baseline);
        if !tools_recorded {
            let missing = (*real as f64 - fixed - dynamic).max(0.0).min(total);
            if missing > 0.0 {
                totals
                    .entry(Kind::Inferred)
                    .or_default()
                    .insert(Label::Key("inferred"), (missing, 1));
            }
        } else if fixed + dynamic > 0.0 {
            fixed_scale = *real as f64 / (fixed + dynamic);
        }
    }
    let (fixed, dynamic) = split_sums(&totals);
    let remaining = total - fixed * fixed_scale;
    let mut dynamic_scale = if dynamic > 0.0 {
        remaining / dynamic
    } else {
        0.0
    };
    if dynamic <= 0.0 || dynamic_scale < fixed_scale * MIN_DYNAMIC_SCALE_RATIO {
        // 校准点不适用（例如工具集中途缩减），退回整体等比缩放。
        fixed_scale = if fixed + dynamic > 0.0 {
            total / (fixed + dynamic)
        } else {
            0.0
        };
        dynamic_scale = fixed_scale;
    }
    Composition {
        total: request_total,
        partial: !tools_recorded,
        segments: build_segments(&totals, request_total, fixed_scale, dynamic_scale),
    }
}

// 分别合计固定类与动态类的估算值。
fn split_sums(totals: &Totals) -> (f64, f64) {
    totals
        .iter()
        .fold((0.0, 0.0), |(fixed, dynamic), (kind, items)| {
            let sum: f64 = items.values().map(|(tokens, _)| tokens).sum();
            if kind.is_dynamic() {
                (fixed, dynamic + sum)
            } else {
                (fixed + sum, dynamic)
            }
        })
}

// 按系数换算为整数 Token，舍入误差并入最大分类；明细只保留前几项，其余合并。
fn build_segments(
    totals: &Totals,
    total: u64,
    fixed_scale: f64,
    dynamic_scale: f64,
) -> Vec<Segment> {
    let mut segments: Vec<_> = totals
        .iter()
        .map(|(kind, entries)| {
            let scale = if kind.is_dynamic() {
                dynamic_scale
            } else {
                fixed_scale
            };
            let mut items: Vec<_> = entries
                .iter()
                .map(|(label, (tokens, count))| Item {
                    label: label.clone(),
                    count: *count,
                    tokens: (tokens * scale).round() as u64,
                })
                .collect();
            items.sort_by_key(|item| std::cmp::Reverse(item.tokens));
            if items.len() > MAX_ITEMS {
                let rest = items.split_off(MAX_ITEMS - 1);
                items.push(Item {
                    label: Label::Key("rest"),
                    count: rest.len() as u64,
                    tokens: rest.iter().map(|item| item.tokens).sum(),
                });
            }
            let tokens = entries
                .values()
                .map(|(tokens, _)| tokens * scale)
                .sum::<f64>()
                .round() as u64;
            Segment {
                kind: *kind,
                tokens,
                items,
            }
        })
        .collect();
    let sum: u64 = segments.iter().map(|segment| segment.tokens).sum();
    if let Some(largest) = segments.iter_mut().max_by_key(|segment| segment.tokens) {
        largest.tokens = (largest.tokens + total).saturating_sub(sum);
    }
    segments.retain(|segment| segment.tokens > 0);
    segments
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    use crate::remote::{RemoteLogBuffer, RemoteLogCursor};

    #[test]
    fn read_remote_handles_reset_and_skips_local_hints() {
        let mut buf = RemoteLogBuffer::new(Tool::Claude);
        let u = serde_json::json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "sid-1",
            "message": {"content": "hello"}
        });
        let a = serde_json::json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "sessionId": "sid-1",
            "timestamp": "2026-12-23T01:00:00Z",
            "message": {
                "id": "m1",
                "model": "claude-sonnet-4-5",
                "content": [{"type": "text", "text": "hello world"}],
                "usage": {"input_tokens": 100, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
            }
        });
        let raw = format!("{u}\n{a}\n");
        buf.push_reset(1, 0, "sid-1".into(), false, raw.as_bytes());
        let mut cur = RemoteLogCursor::default();
        let mut log = CompositionLog::new(Tool::Claude).unwrap();
        let comp = log.read_remote(&buf, &mut cur, &|| true).unwrap();
        assert!(
            log.hints_loaded,
            "hints_loaded must stay set to skip local disk"
        );
        assert!(log.hints.is_empty());
        assert!(comp.is_some());
        assert_eq!(comp.unwrap().total, 100);
        // Resetting with empty content clears stale state cleanly.
        buf.push_reset(2, 0, "sid-2".into(), false, b"");
        let after = log.read_remote(&buf, &mut cur, &|| true).unwrap();
        assert!(after.is_none());
    }
}
