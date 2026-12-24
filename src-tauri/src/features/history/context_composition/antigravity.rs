//! Antigravity transcript：步骤按顺序追加，不记录系统提示词与工具定义。

use super::linear::LinearHistory;
use super::*;
use std::collections::VecDeque;

// 压缩生效时用量会骤降；低于此比例才认为历史已被摘要替换。
const COMPACTED_USAGE_RATIO: f64 = 0.7;

struct PendingCall {
    name: String,
    file: Option<String>,
}

#[derive(Default)]
pub(super) struct AntigravityLog {
    history: LinearHistory,
    // 结果步骤没有调用 id，按顺序对应最近一次回复中的工具调用。
    calls: VecDeque<PendingCall>,
    // 最近写入的压缩摘要及其位置，等待用量确认生效。
    checkpoint: Option<(usize, f64)>,
}

impl AntigravityLog {
    // 会话 ID 取自 `<id>/.system_generated/logs/transcript.jsonl` 的目录名。
    pub(super) fn new(session_path: &Path) -> Self {
        let mut log = Self::default();
        log.history.session_id = session_path
            .ancestors()
            .nth(3)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned());
        log
    }

    // 登记回复携带的用量，并收录回复自身的内容。
    fn push_response(&mut self, record: &Value) {
        let usage = |key: &str| record.get(key).and_then(Value::as_u64).unwrap_or(0);
        let total = usage("input_tokens") + usage("cache_read_tokens") + usage("cache_creation_tokens");
        if total > 0 {
            self.apply_checkpoint(total);
            let usage = RequestUsage {
                model: text_at(record, "model").map(str::to_string),
                total,
                at: text_at(record, "created_at").map(str::to_string),
            };
            self.history.record_request(usage, self.history.len(), true);
        }
        self.calls.clear();
        for (key, field) in [("thinking", "thinking"), ("assistant", "content")] {
            let tokens = estimate_value(record.get(field));
            if tokens > 0.0 {
                self.history.push(Contribution::conversation(key, tokens));
            }
        }
        for call in array_at(record, "tool_calls") {
            let name = text_at(call, "name").unwrap_or_default();
            let args = call.get("args");
            self.history.push(tool_call(name, args));
            let path = args.and_then(|args| text_at(args, "Path")).filter(|_| name == "read_file");
            // 截断版日志的参数值自带引号。
            let file = path.map(|path| path.trim_matches('"').to_string());
            self.calls.push_back(PendingCall { name: name.to_string(), file });
        }
    }

    // 摘要写入后通常还有一两个请求沿用旧历史，等用量骤降再丢弃摘要之前的内容。
    fn apply_checkpoint(&mut self, total: u64) {
        let Some((position, tokens)) = self.checkpoint else { return };
        let dropped = self.history.latest_total().is_some_and(|last| (total as f64) < last as f64 * COMPACTED_USAGE_RATIO);
        if dropped {
            let mut items = vec![Contribution::conversation("summary", tokens)];
            items.extend(self.history.tail_from(position));
            self.history.replace(items);
            self.checkpoint = None;
        }
    }
}

impl ContextLog for AntigravityLog {
    // 按步骤类型归类；图片等媒体按固定值计。
    fn push_record(&mut self, record: &Value) {
        let tokens = estimate_value(record.get("content"));
        match text_at(record, "type").unwrap_or_default() {
            "PLANNER_RESPONSE" => self.push_response(record),
            "USER_INPUT" => {
                self.history.push(Contribution::conversation("user", tokens));
            }
            "CHECKPOINT" => self.checkpoint = Some((self.history.len(), tokens)),
            "SYSTEM_MESSAGE" | "ERROR_MESSAGE" => {
                self.history.push(Contribution::new(Kind::System, Label::Key("environment"), tokens));
            }
            _ if text_at(record, "source") == Some("MODEL") => {
                let call = self.calls.pop_front();
                let name = call.as_ref().map(|call| call.name.as_str());
                let file = call.as_ref().and_then(|call| call.file.as_deref());
                self.history.push(tool_result(name, file, tokens));
            }
            _ => {}
        }
        let media = array_at(record, "media").len();
        if media > 0 {
            self.history.push(Contribution::conversation("images", media as f64 * IMAGE_TOKENS));
        }
    }

    fn compose(&self) -> HistoryContextComposition {
        self.history.compose()
    }
}
