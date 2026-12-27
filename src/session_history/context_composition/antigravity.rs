//! Antigravity CLI 会话日志：步骤按线性顺序追加，工具结果（GENERIC）紧跟前一次模型调用。
//! 日志不包含系统提示词与工具定义，差额通过校准点归入推算分类（partial = true）。

use super::linear::LinearHistory;
use super::*;
use std::collections::{HashSet, VecDeque};

struct PendingCall {
    name: String,
    file: Option<String>,
    skill: Option<String>,
}

#[derive(Default)]
pub(super) struct AntigravityLog {
    history: LinearHistory,
    seen_steps: HashSet<i64>,
    last_planner_step: Option<i64>,
    pending_calls: VecDeque<PendingCall>,
}

fn first_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| text_at(value, key).map(str::trim).filter(|s| !s.is_empty()))
}

// 从读取类工具参数提取文件路径；指向 SKILL.md 时单独识别为技能名。
fn read_target(name: &str, args: Option<&Value>) -> (Option<String>, Option<String>) {
    if !matches!(
        name,
        "read_file" | "view_file" | "view_file_outline" | "view_code_item"
    ) {
        return (None, None);
    }
    let Some(args) = args else {
        return (None, None);
    };
    let Some(path) = first_str(args, &["Path", "path", "AbsolutePath", "file_path"]) else {
        return (None, None);
    };
    let parts: Vec<_> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if parts
        .last()
        .is_some_and(|file| file.eq_ignore_ascii_case("SKILL.md"))
    {
        let skill = parts
            .get(parts.len().saturating_sub(2))
            .copied()
            .unwrap_or("Skill");
        return (None, Some(skill.to_string()));
    }
    (Some(path.to_string()), None)
}

fn call_display_name(raw: &str, args: Option<&Value>) -> String {
    if raw == "call_mcp_tool"
        && let Some(args) = args
        && let Some(server) = first_str(args, &["ServerName", "server_name", "server"])
    {
        let tool = first_str(args, &["ToolName", "tool_name", "tool"]).unwrap_or_default();
        return if tool.is_empty() {
            format!("mcp__{server}")
        } else {
            format!("mcp__{server}__{tool}")
        };
    }
    raw.to_string()
}

fn request_input_total(record: &Value) -> u64 {
    let src = record
        .get("usage")
        .filter(|value| value.is_object())
        .unwrap_or(record);
    crate::session_history::usage::extra::parse_usage_object(src).map_or(
        0,
        |[input, _, cache_read, cache_creation]| {
            input
                .saturating_add(cache_read)
                .saturating_add(cache_creation)
        },
    )
}

impl ContextLog for AntigravityLog {
    fn push_record(&mut self, record: &Value) {
        let status = text_at(record, "status").unwrap_or_default();
        let kind = text_at(record, "type").unwrap_or_default();
        let step = record.get("step_index").and_then(Value::as_i64);
        match kind {
            "USER_INPUT" if status == "DONE" => {
                if !self.claim_step(step) {
                    return;
                }
                self.pending_calls.clear();
                let content = estimate_value(record.get("content"));
                if content > 0.0 {
                    self.history.push(Contribution::conversation("user", content));
                }
                for _ in array_at(record, "media") {
                    self.history
                        .push(Contribution::conversation("images", IMAGE_TOKENS));
                }
            }
            "PLANNER_RESPONSE" if status == "DONE" && text_at(record, "source") == Some("MODEL") => {
                let total = request_input_total(record);
                if step.is_some() && step == self.last_planner_step {
                    if total > 0 {
                        self.history.update_latest_total(total);
                    }
                    return;
                }
                if !self.claim_step(step) {
                    return;
                }
                self.last_planner_step = step;
                // 本条记录的用量是发送给本次请求的输入总量，不含本次新生成的输出。
                if total > 0 {
                    self.history.record_request(total, self.history.len(), true);
                }
                self.pending_calls.clear();
                let thinking = estimate_value(record.get("thinking"));
                if thinking > 0.0 {
                    self.history
                        .push(Contribution::conversation("thinking", thinking));
                }
                let content = estimate_value(record.get("content"));
                if content > 0.0 {
                    self.history
                        .push(Contribution::conversation("assistant", content));
                }
                for call in array_at(record, "tool_calls") {
                    let target = call.get("function").unwrap_or(call);
                    let Some(raw_name) = first_str(target, &["name", "toolName", "tool_name"])
                    else {
                        continue;
                    };
                    let args = target
                        .get("args")
                        .or_else(|| target.get("arguments"))
                        .or_else(|| target.get("input"));
                    let display = call_display_name(raw_name, args);
                    let (file, skill) = read_target(raw_name, args);
                    self.history.push(tool_call(&display, args));
                    self.pending_calls.push_back(PendingCall {
                        name: display,
                        file,
                        skill,
                    });
                }
            }
            "GENERIC" if matches!(status, "DONE" | "ERROR") => {
                if !self.claim_step(step) {
                    return;
                }
                let call = self.pending_calls.pop_front();
                let tokens =
                    estimate_value(record.get("content")) + estimate_value(record.get("error"));
                if tokens <= 0.0 {
                    return;
                }
                if let Some(skill) = call.as_ref().and_then(|c| c.skill.as_deref()) {
                    self.history
                        .push(Contribution::new(Kind::Skills, text_label(skill), tokens));
                } else {
                    self.history.push(tool_result(
                        call.as_ref().map(|c| c.name.as_str()),
                        call.as_ref().and_then(|c| c.file.as_deref()),
                        tokens,
                    ));
                }
            }
            "SYSTEM_MESSAGE" if status == "DONE" => {
                if !self.claim_step(step) {
                    return;
                }
                let tokens = estimate_value(record.get("content"));
                if tokens > 0.0 {
                    self.history.push(Contribution::new(
                        Kind::System,
                        Label::Key("environment"),
                        tokens,
                    ));
                }
            }
            _ => {}
        }
    }

    fn compose(&self) -> Option<Composition> {
        self.history.compose()
    }
}

impl AntigravityLog {
    fn claim_step(&mut self, step: Option<i64>) -> bool {
        step.is_none_or(|index| self.seen_steps.insert(index))
    }
}
