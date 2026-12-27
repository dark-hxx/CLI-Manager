//! Antigravity CLI 会话日志：步骤按线性顺序追加，工具结果（GENERIC）紧跟前一次模型调用。
//! 日志不包含系统提示词与工具定义，差额通过校准点归入推算分类（partial = true）。

use super::linear::LinearHistory;
use super::*;
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::Path,
};

const MAX_RULE_BYTES: u64 = 256 * 1024;
const MAX_RULE_FILES: usize = 16;
const MAX_SKILL_FILES: usize = 64;
const MAX_SKILL_HEAD: u64 = 4096;
const SKILL_ENTRY_OVERHEAD: f64 = 20.0;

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
    fn set_fixed_hints(&mut self, hints: &[Contribution]) {
        self.history.definitions = hints.to_vec();
    }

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
                    self.history
                        .push(Contribution::conversation("user", content));
                }
                for _ in array_at(record, "media") {
                    self.history
                        .push(Contribution::conversation("images", IMAGE_TOKENS));
                }
            }
            "PLANNER_RESPONSE"
                if status == "DONE" && text_at(record, "source") == Some("MODEL") =>
            {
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

fn read_bounded_regular(base: &Path, path: &Path, limit: u64) -> Option<String> {
    if !path.starts_with(base) {
        return None;
    }
    let meta =
        crate::local_fs::local_drive_metadata(path).or_else(|| crate::wsl::metadata(path))?;
    if !meta.is_file() || crate::files::is_link(&meta) {
        return None;
    }
    #[cfg(target_os = "macos")]
    let file = crate::platform::files::open_regular(path).ok()?;
    #[cfg(not(target_os = "macos"))]
    let file = {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        options.open(path).ok()?
    };
    let opened = file.metadata().ok()?;
    if !opened.is_file() || crate::files::is_link(&opened) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn is_regular_dir(base: &Path, dir: &Path) -> bool {
    dir.starts_with(base)
        && crate::local_fs::local_drive_metadata(dir)
            .or_else(|| crate::wsl::metadata(dir))
            .is_some_and(|meta| meta.is_dir() && !crate::files::is_link(&meta))
}

// 仅提取 SKILL.md 的 YAML frontmatter（name + description），对应系统提示中注入的清单条目。
fn skill_frontmatter(text: &str) -> &str {
    let trimmed = text.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        let end = trimmed
            .char_indices()
            .nth(128)
            .map_or(trimmed.len(), |(i, _)| i);
        return &trimmed[..end];
    };
    for marker in ["\r\n---", "\n---"] {
        if let Some((head, _)) = rest.split_once(marker) {
            return head;
        }
    }
    rest
}

fn scan_skill_listing(base: &Path, dir: &Path) -> f64 {
    if !is_regular_dir(base, dir) {
        return 0.0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0.0;
    };
    let mut tokens = 0.0;
    for entry in entries.flatten().take(MAX_SKILL_FILES) {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() || crate::files::is_link(&meta) {
            continue;
        }
        let skill_md = entry.path().join("SKILL.md");
        if let Some(head) = read_bounded_regular(base, &skill_md, MAX_SKILL_HEAD) {
            let listing = estimate(skill_frontmatter(&head));
            if listing > 0.0 {
                tokens += listing + SKILL_ENTRY_OVERHEAD;
            }
        }
    }
    tokens
}

/// 从工作区和 Antigravity 根目录安全读取确定注入的固定上下文线索：
/// 1) 工作区规则文件（AGENTS.md / GEMINI.md / .agents/rules/*.md）→ 记忆与规则；
/// 2) 工作区与内置 Skills 的 frontmatter 清单 → Skills 清单。
/// 不读取 MCP 全量缓存（无 Eager/Lazy 区分，避免高估），不保留正文。
pub(super) fn local_fixed_hints(root: &Path, cwd: &Path) -> Vec<Contribution> {
    let mut out = Vec::new();
    for name in ["AGENTS.md", "GEMINI.md"] {
        let path = cwd.join(name);
        if let Some(text) = read_bounded_regular(cwd, &path, MAX_RULE_BYTES) {
            let tokens = estimate(&text);
            if tokens > 0.0 {
                out.push(Contribution::new(Kind::Memory, text_label(name), tokens));
            }
        }
    }
    let rules_dir = cwd.join(".agents").join("rules");
    if is_regular_dir(cwd, &rules_dir)
        && let Ok(entries) = fs::read_dir(&rules_dir)
    {
        for entry in entries.flatten().take(MAX_RULE_FILES) {
            let path = entry.path();
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                continue;
            }
            if let Some(text) = read_bounded_regular(cwd, &path, MAX_RULE_BYTES) {
                let tokens = estimate(&text);
                if tokens > 0.0 {
                    let label = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| format!(".agents/rules/{n}"))
                        .unwrap_or_else(|| ".agents/rules".to_string());
                    out.push(Contribution::new(Kind::Memory, text_label(&label), tokens));
                }
            }
        }
    }
    let builtin_skills = root.join("builtin").join("skills");
    let nested_builtin = root.join("antigravity-cli").join("builtin").join("skills");
    let builtin_tokens = if is_regular_dir(root, &builtin_skills) {
        scan_skill_listing(root, &builtin_skills)
    } else {
        scan_skill_listing(root, &nested_builtin)
    };
    let skill_tokens =
        scan_skill_listing(cwd, &cwd.join(".agents").join("skills")) + builtin_tokens;
    if skill_tokens > 0.0 {
        out.push(Contribution::new(
            Kind::Skills,
            Label::Key("skillListing"),
            skill_tokens,
        ));
    }
    out
}
