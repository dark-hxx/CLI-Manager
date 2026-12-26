//! Codex rollout 日志：内容按顺序追加，`compacted` 替换历史，`thread_rolled_back` 回退。
//! 总量含本次输出，与 token_count 的 total_tokens 一致。

use super::linear::LinearHistory;
use super::*;

// 固定提示词以英文说明为主，通用估算约偏高两成（用 o200k 分词对照得出）。
const PROSE_RATIO: f64 = 0.8;

struct Call {
    name: String,
    file: Option<String>,
    result: Option<usize>,
}

#[derive(Default)]
pub(super) struct CodexLog {
    history: LinearHistory,
    started: bool,
    calls: HashMap<String, Call>,
    turn_starts: Vec<usize>,
    // 最后一条模型输出之后的位置；用量事件之前写入的工具结果不属于该请求。
    model_end: usize,
    reasoning: Option<usize>,
    last_usage_info: Option<Value>,
}

// 识别注入文本的分类：新版日志带 content_item_kinds，旧版只能看开头的标签。
fn message_label(role: &str, kind: &str, text: &str) -> (Kind, Label) {
    let text = text.trim_start();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| text.starts_with(prefix));
    let environment = (Kind::System, Label::Key("environment"));
    if role == "assistant" {
        (Kind::Conversation, Label::Key("assistant"))
    } else if kind.starts_with("compaction.")
        || text.starts_with("Another language model started to solve this problem")
    {
        (Kind::Conversation, Label::Key("summary"))
    } else if kind.starts_with("user.") {
        (Kind::Conversation, Label::Key("user"))
    } else if kind.starts_with("agents_md") || starts(&["# AGENTS.md", "<user_instructions>"]) {
        (Kind::Memory, text_label("AGENTS.md"))
    } else if kind.starts_with("host_skills") || text.starts_with("<skills_instructions>") {
        (Kind::Skills, Label::Key("skillListing"))
    } else if text.starts_with("<skill>") {
        let name = text
            .split_once("<name>")
            .and_then(|(_, rest)| rest.split_once("</name>"));
        (
            Kind::Skills,
            text_label(name.map_or("Skill", |(name, _)| name.trim())),
        )
    } else if kind.starts_with("model_switch") || text.starts_with("<model_switch>") {
        (Kind::System, Label::Key("systemPrompt"))
    } else if kind.starts_with("hooks.") || text.starts_with("<hook_") {
        (Kind::System, Label::Key("hookContext"))
    } else if !kind.is_empty()
        || role == "developer"
        || role == "system"
        || starts(&[
            "<environment_context>",
            "<permissions",
            "<turn_aborted>",
            "<collaboration_mode>",
            "<subagent_notification>",
        ])
    {
        environment
    } else {
        (Kind::Conversation, Label::Key("user"))
    }
}

// 展开 namespace 内的工具定义；MCP 按服务器归并，其余按工具名。
fn tool_definitions(tools: &[Value]) -> Vec<Contribution> {
    let mut out = Vec::new();
    for tool in tools {
        let name = text_at(tool, "name")
            .or_else(|| text_at(tool, "type"))
            .unwrap_or_default();
        let nested = array_at(tool, "tools");
        if let Some(server) = mcp_server(name) {
            out.push(Contribution::new(
                Kind::Mcp,
                text_label(server),
                estimate(&tool.to_string()),
            ));
        } else if nested.is_empty() {
            out.push(Contribution::new(
                Kind::Tools,
                text_label(name),
                estimate(&tool.to_string()),
            ));
        } else {
            out.extend(nested.iter().filter_map(tool_definition));
        }
    }
    out
}

// 从已解析的命令中取文件路径；只有全部动作都是读取时才算文件内容。
fn read_target(item: &Value) -> Option<String> {
    let actions = array_at(item, "parsed_cmd");
    if actions.is_empty()
        || actions
            .iter()
            .any(|action| text_at(action, "type") != Some("read"))
    {
        return None;
    }
    text_at(&actions[0], "path")
        .or_else(|| text_at(&actions[0], "name"))
        .map(str::to_string)
}

impl ContextLog for CodexLog {
    // 分派一条 rollout 记录。
    fn push_record(&mut self, record: &Value) {
        let Some(payload) = record.get("payload") else {
            return;
        };
        match text_at(record, "type").unwrap_or_default() {
            // 分叉会话会附带父会话的 session_meta，只认第一条。
            "session_meta" if !self.started => {
                self.started = true;
                let tokens =
                    estimate_value(payload.pointer("/base_instructions/text")) * PROSE_RATIO;
                if tokens > 0.0 {
                    self.history.definitions.push(Contribution::new(
                        Kind::System,
                        Label::Key("systemPrompt"),
                        tokens,
                    ));
                }
            }
            "response_item" => self.push_item(payload),
            "compacted" => self.compact(payload),
            "event_msg" => match text_at(payload, "type").unwrap_or_default() {
                "token_count" => self.push_usage(payload),
                "thread_rolled_back" => self.roll_back(payload),
                "item_completed" => {
                    self.push_command(payload.get("item").unwrap_or(&Value::Null), "id")
                }
                "exec_command_end" => self.push_command(payload, "call_id"),
                _ => {}
            },
            _ => {}
        }
    }

    fn compose(&self) -> Option<Composition> {
        self.history.compose()
    }
}

impl CodexLog {
    // 收录一条发送给模型或由模型产生的内容。
    fn push_item(&mut self, item: &Value) {
        let kind = text_at(item, "type").unwrap_or_default();
        match kind {
            "message" => self.push_message(item),
            "agent_message" => {
                let tokens = tool_result_tokens(item.get("content"));
                self.history
                    .push(Contribution::conversation("user", tokens));
            }
            "reasoning" => {
                // 推理内容已加密，实际 Token 由随后的用量事件补上。
                self.reasoning = Some(
                    self.history
                        .push(Contribution::conversation("thinking", 0.0)),
                );
                self.model_end = self.history.len();
            }
            "function_call" | "custom_tool_call" | "local_shell_call" | "tool_search_call"
            | "web_search_call" => {
                let base = text_at(item, "name").unwrap_or(kind.trim_end_matches("_call"));
                let name = match text_at(item, "namespace")
                    .filter(|namespace| mcp_server(namespace).is_some())
                {
                    Some(namespace) => format!("{namespace}__{base}"),
                    None => base.to_string(),
                };
                let input = ["arguments", "input", "action"]
                    .iter()
                    .find_map(|key| item.get(key));
                self.history.push(tool_call(&name, input));
                self.model_end = self.history.len();
                if let Some(id) = text_at(item, "call_id") {
                    self.calls.insert(
                        id.to_string(),
                        Call {
                            name,
                            file: None,
                            result: None,
                        },
                    );
                }
            }
            "function_call_output" | "custom_tool_call_output" => {
                let tokens = tool_result_tokens(item.get("output"));
                let call = text_at(item, "call_id").and_then(|id| self.calls.get_mut(id));
                let (name, file) = call.as_ref().map_or((None, None), |call| {
                    (Some(call.name.as_str()), call.file.as_deref())
                });
                let position = self.history.push(tool_result(name, file, tokens));
                if let Some(call) = call {
                    call.result = Some(position);
                }
            }
            "tool_search_output" => {
                for definition in tool_definitions(array_at(item, "tools")) {
                    self.history.push(definition);
                }
            }
            "additional_tools" => {
                let added = tool_definitions(array_at(item, "tools"));
                // 重复记录的同名工具以最新一份为准。
                self.history.definitions.retain(|old| {
                    !added
                        .iter()
                        .any(|new| new.kind == old.kind && new.label == old.label)
                });
                self.history.tools_recorded |= !added.is_empty();
                self.history.definitions.extend(added);
            }
            "compaction" | "compaction_summary" | "context_compaction" => {
                let tokens = thinking_tokens(None, text_at(item, "encrypted_content"));
                self.history
                    .push(Contribution::conversation("summary", tokens));
            }
            _ => {}
        }
    }

    // 逐段归类消息；含用户正文的消息是回退的起点。
    fn push_message(&mut self, item: &Value) {
        let role = text_at(item, "role").unwrap_or_default();
        let kinds = item
            .pointer("/internal_chat_message_metadata_passthrough/content_item_kinds")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let start = self.history.len();
        let mut is_turn = false;
        for (position, part) in array_at(item, "content").iter().enumerate() {
            if text_at(part, "type") == Some("input_image") {
                self.history
                    .push(Contribution::conversation("images", IMAGE_TOKENS));
                continue;
            }
            let text = text_at(part, "text").unwrap_or_default();
            let (kind, label) = message_label(
                role,
                kinds
                    .get(position)
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                text,
            );
            is_turn |= matches!(label, Label::Key("user"));
            let ratio = if kind.is_dynamic() { 1.0 } else { PROSE_RATIO };
            self.history
                .push(Contribution::new(kind, label, estimate(text) * ratio));
        }
        if is_turn {
            self.turn_starts.push(start);
        }
        if role == "assistant" {
            self.model_end = self.history.len();
        }
    }

    // 命令解析结果可能晚于工具输出写入，此时把已收录的结果改归文件内容。
    fn push_command(&mut self, item: &Value, id_key: &str) {
        let Some(call) = text_at(item, id_key).and_then(|id| self.calls.get_mut(id)) else {
            return;
        };
        let Some(path) = read_target(item) else {
            return;
        };
        if let Some(result) = call
            .result
            .and_then(|position| self.history.item_mut(position))
        {
            result.kind = Kind::Files;
            result.label = text_label(&path);
        }
        call.file = Some(path);
    }

    // 登记一次请求用量；同一用量会随限额刷新重复写入，需去重。
    fn push_usage(&mut self, payload: &Value) {
        let Some(info) = payload.get("info").filter(|info| info.is_object()) else {
            return;
        };
        if self.last_usage_info.as_ref() == Some(info) {
            return;
        }
        self.last_usage_info = Some(info.clone());
        let usage = |key: &str| {
            info.pointer(&format!("/last_token_usage/{key}"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        let total = usage("total_tokens");
        if total == 0 {
            return;
        }
        let reasoning = usage("reasoning_output_tokens");
        if let Some(item) = self
            .reasoning
            .take()
            .and_then(|position| self.history.item_mut(position))
        {
            item.tokens = reasoning as f64;
        }
        // 压缩后的用量没有输入部分，是对剩余历史的估算，不能用于校准。
        let measured = usage("input_tokens") > 0;
        let end = if measured && self.model_end > 0 {
            self.model_end
        } else {
            self.history.len()
        };
        self.history.record_request(total, end, measured);
    }

    // 用压缩后的历史替换原内容；旧版日志只有摘要文本。
    fn compact(&mut self, payload: &Value) {
        self.history.replace(Vec::new());
        self.reset_positions();
        let replacement = array_at(payload, "replacement_history");
        if replacement.is_empty() {
            self.history.push(Contribution::conversation(
                "summary",
                estimate_value(payload.get("message")),
            ));
        }
        for item in replacement {
            self.push_item(item);
        }
        self.model_end = 0;
        self.reasoning = None;
    }

    // 丢弃最近若干轮用户消息及其后的内容。
    fn roll_back(&mut self, payload: &Value) {
        let turns = payload
            .get("num_turns")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let keep = self.turn_starts.len().saturating_sub(turns);
        let Some(start) = self.turn_starts.get(keep).copied() else {
            return;
        };
        self.history.truncate(start);
        self.turn_starts.truncate(keep);
        self.calls.clear();
        self.reasoning = None;
        self.model_end = self.model_end.min(start);
    }

    fn reset_positions(&mut self) {
        self.calls.clear();
        self.turn_starts.clear();
        self.reasoning = None;
        self.model_end = 0;
    }
}
