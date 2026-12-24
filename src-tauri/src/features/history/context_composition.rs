//! 从会话日志还原最近一次主线程请求的上下文构成，各来源的解析在同名子模块。
//! 估算值只用于分摊，总量始终等于该请求的真实 usage；仅返回计数与名称，不返回正文。

mod antigravity;
mod claude;
mod codex;
mod grok;
mod linear;
mod opencode;
mod pi;

use super::{history_roots, opencode_locator_in_default_scope, parse_opencode_session_locator, validate_session_file_ref};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CACHE_MAX: usize = 4;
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
enum Kind {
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
    // 返回前端用于选取文案与颜色的稳定键。
    fn key(self) -> &'static str {
        match self {
            Kind::System => "system",
            Kind::Tools => "tools",
            Kind::Mcp => "mcp",
            Kind::Skills => "skills",
            Kind::Memory => "memory",
            Kind::Files => "files",
            Kind::ToolResults => "toolResults",
            Kind::Conversation => "conversation",
            Kind::Inferred => "inferred",
        }
    }

    // 随会话增长的分类；其余分类在会话内基本不变，单独校准。
    fn is_dynamic(self) -> bool {
        matches!(self, Kind::Files | Kind::ToolResults | Kind::Conversation)
    }
}

// Key 由前端翻译，Text 是文件名、工具名等原样展示的名称。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Label {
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
        Self { kind, label, tokens }
    }

    // 构造会话内容类贡献，名称由前端翻译。
    fn conversation(key: &'static str, tokens: f64) -> Self {
        Self::new(Kind::Conversation, Label::Key(key), tokens)
    }
}

type Totals = BTreeMap<Kind, BTreeMap<Label, (f64, u64)>>;

// 校准点：某个早期请求的真实总量与当时的估算。
type Calibration = (u64, Totals);

// 一次请求的真实用量；总量口径与“当前上下文”卡片一致。
#[derive(Clone)]
struct RequestUsage {
    model: Option<String>,
    total: u64,
    at: Option<String>,
}

// 逐条接收日志记录，并能随时计算最近一次请求的构成。
trait ContextLog: Send {
    fn push_record(&mut self, record: &Value);
    fn compose(&self) -> HistoryContextComposition;
}

// 按来源创建解析器；未支持的来源返回空。
fn new_log(source: &str, session_path: &Path) -> Option<Box<dyn ContextLog>> {
    Some(match source {
        "claude" => Box::new(claude::ClaudeLog::default()),
        "codex" => Box::new(codex::CodexLog::default()),
        "pi" => Box::new(pi::PiLog::default()),
        "grok" => Box::new(grok::GrokLog::new(session_path)),
        "antigravity" => Box::new(antigravity::AntigravityLog::new(session_path)),
        _ => return None,
    })
}

// 返回实际记录请求内容的文件：Grok 与 Antigravity 的会话文件不含完整正文，需改读同目录的另一份。
fn content_path(source: &str, session_path: &Path) -> PathBuf {
    match source {
        "grok" => session_path.with_file_name("chat_history.jsonl"),
        "antigravity" => super::antigravity::full_transcript_path(session_path).unwrap_or_else(|| session_path.to_path_buf()),
        _ => session_path.to_path_buf(),
    }
}

// 已消费的位置与末尾字节，用于只解析新增的完整行。
#[derive(Default)]
struct LogTail {
    offset: u64,
    bytes: Vec<u8>,
}

struct CachedLog {
    tail: LogTail,
    log: Box<dyn ContextLog>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextCompositionItem {
    /// 需要前端翻译的固定名称；存在时 label 为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<&'static str>,
    pub label: String,
    pub count: u64,
    pub tokens: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextCompositionSegment {
    pub kind: &'static str,
    pub tokens: u64,
    pub items: Vec<ContextCompositionItem>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryContextComposition {
    /// ready | noRequest | unsupported
    pub status: &'static str,
    /// full | partial；partial 表示日志缺少工具快照，含推算分类。
    pub coverage: &'static str,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub request_at: Option<String>,
    pub total_tokens: u64,
    pub segments: Vec<ContextCompositionSegment>,
}

impl HistoryContextComposition {
    // 构造没有构成数据的状态响应。
    fn empty(status: &'static str, session_id: Option<String>) -> Self {
        Self {
            status,
            coverage: "full",
            session_id,
            model: None,
            request_at: None,
            total_tokens: 0,
            segments: Vec::new(),
        }
    }
}

// 按最近使用排序的解析状态；续读时独占取出，避免持锁执行文件 I/O。
static LOG_CACHE: Mutex<Vec<(PathBuf, CachedLog)>> = Mutex::new(Vec::new());

// 校验会话文件归属后返回上下文构成；暂不支持的来源不读文件。
#[tauri::command]
pub async fn history_get_context_composition(
    file_path: String,
    claude_config_dir: Option<String>,
    codex_config_dir: Option<String>,
    grok_session_root: Option<String>,
    kimi_config_dir: Option<String>,
    antigravity_config_dir: Option<String>,
    source: String,
    project_key: String,
) -> Result<HistoryContextComposition, String> {
    let source = source.trim().to_lowercase();
    if source == "opencode" {
        // 与会话详情一致：只允许读取默认位置的数据库。
        let (db_path, session_id) = parse_opencode_session_locator(&file_path)
            .filter(|_| opencode_locator_in_default_scope(&file_path))
            .ok_or_else(|| "session_file_outside_history_scope".to_string())?;
        return load_opencode_composition(&db_path, &session_id).await;
    }
    if new_log(&source, Path::new("")).is_none() {
        return Ok(HistoryContextComposition::empty("unsupported", None));
    }
    tokio::task::spawn_blocking(move || {
        let roots = history_roots(claude_config_dir, codex_config_dir, grok_session_root)
            .with_kimi_config_dir(kimi_config_dir)
            .with_antigravity_config_dir(antigravity_config_dir);
        let file_ref = validate_session_file_ref(&file_path, &source, &project_key, &roots)?;
        load_context_composition(&source, &file_ref.path)
    })
    .await
    .map_err(|err| err.to_string())?
}

// 读取 OpenCode 数据库中的单个会话；调用方负责校验数据库位置。
pub(super) async fn load_opencode_composition(db_path: &Path, session_id: &str) -> Result<HistoryContextComposition, String> {
    opencode::load(db_path, session_id).await
}

// 复用缓存的解析状态续读日志并计算构成；读取失败时丢弃该状态，下次从头解析。
pub(super) fn load_context_composition(source: &str, session_path: &Path) -> Result<HistoryContextComposition, String> {
    let path = content_path(source, session_path);
    if source == "grok" && !path.is_file() {
        return Ok(HistoryContextComposition::empty("noRequest", None));
    }
    let create = || new_log(source, session_path).ok_or_else(|| "unsupported_history_source".to_string());
    let cached = LOG_CACHE.lock().ok().and_then(|mut cache| {
        let position = cache.iter().position(|(key, _)| *key == path)?;
        Some(cache.remove(position).1)
    });
    let mut state = match cached {
        Some(state) => state,
        None => CachedLog { tail: LogTail::default(), log: create()? },
    };
    let read_error = |err: std::io::Error| format!("context_composition_read_failed: {err}");
    let mut file = fs::File::open(&path).map_err(read_error)?;
    if !state.tail.is_append_only(&mut file).map_err(read_error)? {
        state = CachedLog { tail: LogTail::default(), log: create()? };
    }
    let CachedLog { tail, log } = &mut state;
    tail.read_new(file, |record| log.push_record(record)).map_err(read_error)?;
    let result = log.compose();
    if let Ok(mut cache) = LOG_CACHE.lock() {
        cache.retain(|(key, _)| *key != path);
        cache.insert(0, (path, state));
        cache.truncate(CACHE_MAX);
    }
    Ok(result)
}

impl LogTail {
    // 比较已消费位置之前的字节；文件变短或被改写时返回 false，需要重新解析。
    fn is_append_only(&self, file: &mut fs::File) -> std::io::Result<bool> {
        if file.metadata()?.len() < self.offset {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.offset - self.bytes.len() as u64))?;
        let mut current = vec![0; self.bytes.len()];
        file.read_exact(&mut current)?;
        Ok(current == self.bytes)
    }

    // 从上次的完整行末尾续读。CLI 可能正在写入最后一行，未换行的内容留到下次。
    fn read_new(&mut self, mut file: fs::File, mut push: impl FnMut(&Value)) -> std::io::Result<()> {
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if read == 0 || line.last() != Some(&b'\n') {
                return Ok(());
            }
            self.offset += read as u64;
            self.bytes.extend_from_slice(&line[line.len().saturating_sub(TAIL_CHECK_BYTES)..]);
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
    value.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text_label(value: &str) -> Label {
    Label::Text(Arc::from(value))
}

// 从 `mcp__server__tool` 提取服务器名；内置工具返回 None。
fn mcp_server(tool_name: &str) -> Option<&str> {
    let rest = tool_name.strip_prefix("mcp__")?;
    Some(rest.split_once("__").map_or(rest, |(server, _)| server))
}

// 估算一项工具定义，MCP 工具按服务器归并。
fn tool_definition(tool: &Value) -> Option<Contribution> {
    let name = text_at(tool, "name")?;
    let schema = ["schema", "input_schema", "parameters"].iter().find_map(|key| tool.get(key));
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
    if visible > 0.0 { visible } else { hidden.map_or(0, str::len) as f64 * THINKING_SIGNATURE_RATIO }
}

// 估算一次工具调用的名称与参数。
fn tool_call(name: &str, input: Option<&Value>) -> Contribution {
    Contribution::conversation("toolCalls", estimate(name) + estimate_value(input) + TOOL_CALL_OVERHEAD)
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
    session_id: Option<String>,
    usage: &RequestUsage,
    mut totals: Totals,
    calibration: Option<&Calibration>,
    tools_recorded: bool,
) -> HistoryContextComposition {
    let total = usage.total as f64;
    let mut fixed_scale = 1.0;
    if let Some((real, baseline)) = calibration {
        let (fixed, dynamic) = split_sums(baseline);
        if !tools_recorded {
            let missing = (*real as f64 - fixed - dynamic).max(0.0).min(total);
            if missing > 0.0 {
                totals.entry(Kind::Inferred).or_default().insert(Label::Key("inferred"), (missing, 1));
            }
        } else if fixed + dynamic > 0.0 {
            fixed_scale = *real as f64 / (fixed + dynamic);
        }
    }
    let (fixed, dynamic) = split_sums(&totals);
    let remaining = total - fixed * fixed_scale;
    let mut dynamic_scale = if dynamic > 0.0 { remaining / dynamic } else { 0.0 };
    if dynamic <= 0.0 || dynamic_scale < fixed_scale * MIN_DYNAMIC_SCALE_RATIO {
        // 校准点不适用（例如工具集中途缩减），退回整体等比缩放。
        fixed_scale = if fixed + dynamic > 0.0 { total / (fixed + dynamic) } else { 0.0 };
        dynamic_scale = fixed_scale;
    }
    HistoryContextComposition {
        status: "ready",
        coverage: if tools_recorded { "full" } else { "partial" },
        session_id,
        model: usage.model.clone(),
        request_at: usage.at.clone(),
        total_tokens: usage.total,
        segments: build_segments(&totals, usage.total, fixed_scale, dynamic_scale),
    }
}

// 分别合计固定类与动态类的估算值。
fn split_sums(totals: &Totals) -> (f64, f64) {
    totals.iter().fold((0.0, 0.0), |(fixed, dynamic), (kind, items)| {
        let sum: f64 = items.values().map(|(tokens, _)| tokens).sum();
        if kind.is_dynamic() { (fixed, dynamic + sum) } else { (fixed + sum, dynamic) }
    })
}

// 按系数换算为整数 Token，舍入误差并入最大分类；明细只保留前几项，其余合并。
fn build_segments(totals: &Totals, total: u64, fixed_scale: f64, dynamic_scale: f64) -> Vec<ContextCompositionSegment> {
    let mut segments: Vec<_> = totals
        .iter()
        .map(|(kind, entries)| {
            let scale = if kind.is_dynamic() { dynamic_scale } else { fixed_scale };
            let mut items: Vec<_> = entries
                .iter()
                .map(|(label, (tokens, count))| {
                    let (key, label) = match label {
                        Label::Key(key) => (Some(*key), String::new()),
                        Label::Text(text) => (None, text.to_string()),
                    };
                    ContextCompositionItem { key, label, count: *count, tokens: (tokens * scale).round() as u64 }
                })
                .collect();
            items.sort_by(|left, right| right.tokens.cmp(&left.tokens));
            if items.len() > MAX_ITEMS {
                let rest = items.split_off(MAX_ITEMS - 1);
                items.push(ContextCompositionItem {
                    key: Some("rest"),
                    label: String::new(),
                    count: rest.len() as u64,
                    tokens: rest.iter().map(|item| item.tokens).sum(),
                });
            }
            let tokens = entries.values().map(|(tokens, _)| tokens * scale).sum::<f64>().round() as u64;
            ContextCompositionSegment { kind: kind.key(), tokens, items }
        })
        .collect();
    let sum: u64 = segments.iter().map(|segment| segment.tokens).sum();
    if let Some(largest) = segments.iter_mut().max_by_key(|segment| segment.tokens) {
        largest.tokens = (largest.tokens + total).saturating_sub(sum);
    }
    segments.retain(|segment| segment.tokens > 0);
    segments
}
