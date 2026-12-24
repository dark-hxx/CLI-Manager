//! Grok 会话：`chat_history.jsonl` 是发给模型的消息，总量来自同目录的 `signals.json`。
//! 助手与工具记录的字段名取自 CLI 内置类型定义，本机没有成功会话可对照，未知记录直接忽略。

use super::linear::LinearHistory;
use super::*;

pub(super) struct GrokLog {
    history: LinearHistory,
    signals_path: PathBuf,
    calls: HashMap<String, (String, Option<String>)>,
}

// 识别注入的用户消息：优先看 synthetic_reason，其次看开头的标签。
fn user_label(record: &Value, text: &str) -> (Kind, Label) {
    let text = text.trim_start();
    match text_at(record, "synthetic_reason") {
        Some("compaction_meta") => (Kind::Conversation, Label::Key("summary")),
        Some("project_instructions") => (Kind::Memory, text_label("AGENTS.md")),
        Some("interjection") => (Kind::Conversation, Label::Key("user")),
        Some(_) => (Kind::System, Label::Key("environment")),
        None if text.starts_with("<user_info>") || text.starts_with("<system-reminder>") => {
            (Kind::System, Label::Key("environment"))
        }
        None => (Kind::Conversation, Label::Key("user")),
    }
}

impl GrokLog {
    pub(super) fn new(session_path: &Path) -> Self {
        let mut history = LinearHistory::default();
        history.session_id = session_path
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned());
        Self { history, signals_path: session_path.with_file_name("signals.json"), calls: HashMap::new() }
    }

    // 读取最近一次请求的上下文用量；没有成功请求时该文件不存在。
    fn read_usage(&self) -> Option<RequestUsage> {
        let signals: Value = serde_json::from_str(&fs::read_to_string(&self.signals_path).ok()?).ok()?;
        let total = ["contextTokensUsed", "context_tokens_used"]
            .iter()
            .find_map(|key| signals.get(key).and_then(Value::as_u64))
            .filter(|total| *total > 0)?;
        let model = text_at(&signals, "primaryModelId").map(str::to_string);
        Some(RequestUsage { model, total, at: None })
    }

    // 收录助手正文与工具调用；参数可能直接在调用上，也可能嵌套在 function 内。
    fn push_assistant(&mut self, record: &Value) {
        self.history.push(Contribution::conversation("assistant", tool_result_tokens(record.get("content"))));
        for call in array_at(record, "tool_calls") {
            let body = call.get("function").unwrap_or(call);
            let name = text_at(body, "name").unwrap_or_default();
            let arguments = body.get("arguments");
            self.history.push(tool_call(name, arguments));
            // 参数通常是 JSON 字符串，解析失败时只影响文件名。
            let parsed = arguments.and_then(Value::as_str).and_then(|text| serde_json::from_str::<Value>(text).ok());
            let input = parsed.as_ref().or(arguments);
            let file = input
                .filter(|_| name == "read_file")
                .and_then(|input| ["target_file", "file_path", "path"].iter().find_map(|key| text_at(input, key)));
            if let Some(id) = text_at(call, "id") {
                self.calls.insert(id.to_string(), (name.to_string(), file.map(str::to_string)));
            }
        }
    }
}

impl ContextLog for GrokLog {
    fn push_record(&mut self, record: &Value) {
        let content = record.get("content");
        match text_at(record, "type").unwrap_or_default() {
            "system" => {
                let tokens = tool_result_tokens(content);
                self.history.push(Contribution::new(Kind::System, Label::Key("systemPrompt"), tokens));
            }
            "user" => {
                let first = content.and_then(|content| content.as_str().or_else(|| text_at(content.get(0)?, "text")));
                let (kind, label) = user_label(record, first.unwrap_or_default());
                self.history.push(Contribution::new(kind, label, tool_result_tokens(content)));
            }
            "assistant" => self.push_assistant(record),
            "reasoning" => {
                let visible = record.get("content").or_else(|| record.get("summary"));
                let tokens = thinking_tokens(visible, text_at(record, "encrypted_content"));
                self.history.push(Contribution::conversation("thinking", tokens));
            }
            "tool_result" => {
                let call = text_at(record, "tool_call_id").and_then(|id| self.calls.get(id));
                let name = call.map(|(name, _)| name.as_str());
                let file = call.and_then(|(_, file)| file.as_deref());
                let images = array_at(record, "images").len() as f64 * IMAGE_TOKENS;
                self.history.push(tool_result(name, file, tool_result_tokens(content) + images));
            }
            "backend_tool_call" => {
                let name = text_at(record, "tool_type").unwrap_or("backend_tool");
                self.history.push(tool_result(Some(name), None, estimate(&record.to_string())));
            }
            _ => {}
        }
    }

    // 日志没有逐次用量，无法用早期请求校准，差额整体计为推算。
    fn compose(&self) -> HistoryContextComposition {
        let Some(usage) = self.read_usage() else {
            return HistoryContextComposition::empty("noRequest", self.history.session_id.clone());
        };
        self.history.compose_with(&usage)
    }
}
