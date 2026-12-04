use super::live_transcript_projection::{
    clean_recap_text, is_local_command_xml_only, project, project_recap, text_only,
    TranscriptMessage,
};
use super::{
    extract_cwd, extract_model, extract_reasoning_effort, extract_session_meta_id,
    extract_timestamp, is_synthetic_model, normalize_history_path, parse_message, HistoryMessage,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::{File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

const MAX_LINE: usize = 8 * 1024 * 1024;
const CACHE_BYTES: usize = 1024 * 1024;
const PAGE_BYTES: usize = 512 * 1024;

// 严格按项目根目录语义比较会话 cwd 与请求 cwd，同时兼容 Windows 盘符、/mnt/<drive> 与 WSL UNC 互转。
pub(super) fn cwd_matches_live_project(project_cwd: &str, target_cwd: &str) -> bool {
    let norm_project = normalize_history_path(project_cwd);
    let norm_target = normalize_history_path(target_cwd);
    if norm_project.is_empty() || norm_target.is_empty() {
        return false;
    }
    if norm_project == norm_target {
        return true;
    }
    if crate::wsl::windows_path_to_wsl(target_cwd)
        .is_some_and(|wsl| normalize_history_path(&wsl) == norm_project)
    {
        return true;
    }
    if crate::wsl::windows_path_to_wsl(project_cwd)
        .is_some_and(|wsl| normalize_history_path(&wsl) == norm_target)
    {
        return true;
    }
    if crate::wsl::parse_wsl_unc_path(target_cwd)
        .is_some_and(|(_, linux)| normalize_history_path(&linux) == norm_project)
    {
        return true;
    }
    if crate::wsl::parse_wsl_unc_path(project_cwd)
        .is_some_and(|(_, linux)| normalize_history_path(&linux) == norm_target)
    {
        return true;
    }
    false
}

pub(super) fn split_parenthesized_effort(model: &str) -> (&str, Option<String>) {
    let trimmed = model.trim();
    if let Some(open) = trimmed.rfind('(') {
        if trimmed.ends_with(')') {
            let base = trimmed[..open].trim_end();
            let inner = trimmed[open + 1..trimmed.len() - 1].trim();
            if !base.is_empty() && !inner.is_empty() {
                return (base, Some(inner.to_ascii_lowercase()));
            }
        }
    }
    (trimmed, None)
}

fn is_turn_aborted_message(message: &HistoryMessage) -> bool {
    if message.role != "user" {
        return false;
    }
    let lower = message.content.trim().to_ascii_lowercase();
    lower.starts_with("<turn_aborted>") && lower.ends_with("</turn_aborted>")
}

fn is_claude_interrupt_message(message: &HistoryMessage) -> bool {
    if message.role != "user" {
        return false;
    }
    message
        .content
        .trim()
        .to_ascii_lowercase()
        .starts_with("[request interrupted by user")
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
}
impl From<&Metadata> for Stamp {
    fn from(meta: &Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            created: meta.created().ok(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPage {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub cli_session_id: String,
    pub revision: String,
    pub epoch: String,
    pub unchanged: bool,
    pub start: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_settled_seq: Option<u64>,
    pub messages: Vec<TranscriptMessage>,
}

fn strip_ansi_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.peek() == Some(&'\\')) {
                            if c == '\x1b' {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn normalize_effort_token(raw: &str) -> Option<String> {
    let token = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | ';'))
        .to_ascii_lowercase();
    matches!(
        token.as_str(),
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
    .then_some(token)
}

fn strip_context_window_suffix(value: &str) -> &str {
    let trimmed = value.trim();
    if let Some(open) = trimmed.rfind('[') {
        if open > 0 && trimmed.ends_with(']') {
            let suffix = &trimmed[open + 1..trimmed.len() - 1];
            if !suffix.is_empty()
                && suffix.len() <= 16
                && suffix.chars().all(|c| c.is_ascii_alphanumeric())
            {
                return trimmed[..open].trim_end();
            }
        }
    }
    trimmed
}

fn sanitize_model_candidate(raw: &str) -> Option<String> {
    let cleaned = strip_context_window_suffix(
        raw.trim()
            .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '.')),
    )
    .trim();
    if !cleaned.is_empty()
        && cleaned.len() <= 256
        && !cleaned.chars().any(char::is_control)
        && !cleaned.chars().any(char::is_whitespace)
    {
        Some(cleaned.to_string())
    } else {
        None
    }
}

fn extract_xml_tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let needle = format!("<{tag}");
    let open_idx = lower.find(&needle)?;
    let after_name = *lower.get(open_idx + needle.len()..)?.as_bytes().first()?;
    if after_name != b'>' && !after_name.is_ascii_whitespace() {
        return None;
    }
    let gt_rel = lower[open_idx..].find('>')?;
    let body_start = open_idx + gt_rel + 1;
    let close_tag = format!("</{tag}>");
    let body_end = lower[body_start..]
        .find(&close_tag)
        .map_or(text.len(), |rel| body_start + rel);
    Some(&text[body_start..body_end])
}

fn parse_local_command_args(text: &str) -> (Option<String>, Option<String>) {
    let Some(name_raw) = extract_xml_tag_body(text, "command-name") else {
        return (None, None);
    };
    let name = strip_ansi_escapes(name_raw).trim().to_ascii_lowercase();
    let Some(args_raw) = extract_xml_tag_body(text, "command-args") else {
        return (None, None);
    };
    let args = strip_ansi_escapes(args_raw);
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    match name.as_str() {
        "/model" => {
            let mut tokens = trimmed.split_whitespace();
            let first = tokens.next();
            let second = tokens.next();
            let effort = second.and_then(normalize_effort_token);
            let model = first.and_then(sanitize_model_candidate);
            (model, effort)
        }
        "/effort" => (
            None,
            trimmed.split_whitespace().next().and_then(normalize_effort_token),
        ),
        _ => (None, None),
    }
}

fn extract_stdout_model_token(value: &str) -> (&str, &str) {
    let trimmed = value.trim();
    if let Some(after_tick) = trimmed.strip_prefix('`') {
        if let Some(end_tick) = after_tick.find('`') {
            let inner = after_tick[..end_tick].trim();
            let primary = inner.split(" · ").next().unwrap_or(inner).trim();
            return (primary, after_tick[end_tick + 1..].trim());
        }
    }
    let primary = if trimmed.ends_with(')') {
        if let Some(open_paren) = trimmed.rfind('(') {
            let inner = trimmed[open_paren + 1..trimmed.len() - 1].trim();
            if !inner.is_empty() && !inner.chars().any(char::is_whitespace) {
                inner
            } else {
                trimmed.split_whitespace().next().unwrap_or("")
            }
        } else {
            trimmed.split_whitespace().next().unwrap_or("")
        }
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    };
    (primary, "")
}

fn parse_local_command_model_update(
    text: &str,
    pending_model: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Some(stdout_raw) = extract_xml_tag_body(text, "local-command-stdout") else {
        return (None, None);
    };
    let cleaned = strip_ansi_escapes(stdout_raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return (None, None);
    }

    let mut model = None;
    let mut effort = None;
    for line in trimmed.lines() {
        let line = line.trim();
        let line_lower = line.to_ascii_lowercase();
        for prefix in ["set model to ", "kept model as "] {
            if let Some(pos) = line_lower.find(prefix) {
                let mut value = line[pos + prefix.len()..].trim();
                value = value.trim_end_matches('.');
                let value_lower = value.to_ascii_lowercase();
                if let Some(with_pos) = value_lower.rfind(" with ") {
                    let tail = value[with_pos + " with ".len()..].trim();
                    let tail_lower = tail.to_ascii_lowercase();
                    if let Some(stripped) = tail_lower.strip_suffix(" effort") {
                        if let Some(found) = normalize_effort_token(stripped) {
                            effort = Some(found);
                            value = value[..with_pos].trim();
                        }
                    }
                }
                let (token, trailing) = extract_stdout_model_token(value);
                if effort.is_none() && !trailing.is_empty() {
                    let trailing_lower = trailing.to_ascii_lowercase();
                    if let Some(with_pos) = trailing_lower.find(" with ") {
                        let tail = trailing[with_pos + " with ".len()..].trim();
                        if let Some(stripped) = tail.to_ascii_lowercase().strip_suffix(" effort") {
                            if let Some(found) = normalize_effort_token(stripped) {
                                effort = Some(found);
                            }
                        }
                    }
                }
                if let Some(candidate) = sanitize_model_candidate(token) {
                    let resolved = match pending_model.and_then(sanitize_model_candidate) {
                        Some(pm) => {
                            let pm_lower = pm.to_ascii_lowercase();
                            let cand_lower = candidate.to_ascii_lowercase();
                            if pm_lower == cand_lower
                                || pm_lower.ends_with(&format!("/{cand_lower}"))
                            {
                                pm
                            } else {
                                candidate
                            }
                        }
                        None => candidate,
                    };
                    model = Some(resolved);
                }
            }
        }
        for prefix in [
            "set reasoning effort to ",
            "set effort level to ",
            "set effort to ",
        ] {
            if let Some(pos) = line_lower.find(prefix) {
                let rest = line[pos + prefix.len()..].trim();
                if let Some(token) = rest.split_whitespace().next().and_then(normalize_effort_token) {
                    effort = Some(token);
                }
            }
        }
    }
    (model, effort)
}

pub(super) struct Reader {
    pub id: String,
    pub cwd: String,
    pub offset: u64,
    pub stamp: Option<Stamp>,
    pub epoch: String,
    pending: Vec<u8>,
    base_model: Option<String>,
    reasoning_effort: Option<String>,
    pending_command_model: Option<String>,
    turn_state: Option<&'static str>,
    turn_settled_seq: u64,
    state_version: u64,
    last_was_turn_aborted: bool,
    identity: Option<String>,
    project: Option<String>,
    total: usize,
    ring: VecDeque<(usize, Option<TranscriptMessage>, usize)>,
    bytes: usize,
    // Detect replacement/overwrite around the old EOF even when the file grows.
    boundary: Vec<u8>,
    prefix: Vec<u8>,
    committed_tail: bool,
    pub read_bytes: u64,
    pub probe_bytes: u64,
}
impl Reader {
    pub fn new(id: &str, cwd: &str) -> Self {
        Self {
            id: id.into(),
            cwd: cwd.trim().to_string(),
            offset: 0,
            stamp: None,
            epoch: uuid::Uuid::new_v4().to_string(),
            pending: Vec::new(),
            base_model: None,
            reasoning_effort: None,
            pending_command_model: None,
            turn_state: None,
            turn_settled_seq: 0,
            state_version: 0,
            last_was_turn_aborted: false,
            identity: None,
            project: None,
            total: 0,
            ring: VecDeque::new(),
            bytes: 0,
            boundary: Vec::new(),
            prefix: Vec::new(),
            committed_tail: false,
            read_bytes: 0,
            probe_bytes: 0,
        }
    }

    fn set_turn_running(&mut self) {
        if self.turn_state != Some("running") {
            self.turn_state = Some("running");
            self.state_version += 1;
        }
    }

    fn set_turn_idle(&mut self) {
        if self.turn_state != Some("idle") {
            self.turn_state = Some("idle");
            self.turn_settled_seq += 1;
            self.state_version += 1;
        }
    }

    fn set_base_model(&mut self, next: Option<String>) {
        if self.base_model != next {
            self.base_model = next;
            self.state_version += 1;
        }
    }

    fn set_reasoning_effort(&mut self, next: Option<String>) {
        if self.reasoning_effort != next {
            self.reasoning_effort = next;
            self.state_version += 1;
        }
    }

    fn push_projected(&mut self, projected: Option<TranscriptMessage>) {
        let bytes = projected
            .as_ref()
            .map(|p| serde_json::to_vec(p).unwrap().len())
            .unwrap_or(0);
        self.ring.push_back((self.total, projected, bytes));
        self.total += 1;
        self.bytes += bytes;
        while self.ring.len() > 40 || (self.ring.len() > 1 && self.bytes > CACHE_BYTES) {
            if let Some((_, _, size)) = self.ring.pop_front() {
                self.bytes -= size;
            }
        }
    }

    fn runtime_model(&self) -> Option<String> {
        let base = self.base_model.as_deref()?.trim();
        if base.is_empty() {
            return None;
        }
        match self
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(effort) if !base.contains('(') => Some(format!("{base}({effort})")),
            _ => Some(base.to_string()),
        }
    }

    fn line(&mut self, raw: &[u8]) {
        let Ok(value) = serde_json::from_slice::<Value>(raw) else {
            return;
        };
        if self.identity.is_none() {
            self.identity = extract_session_meta_id(&value).or_else(|| {
                value
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        }
        if self.project.is_none() {
            self.project = extract_cwd(&value);
        }
        let extracted_model = extract_model(&value).filter(|m| !is_synthetic_model(m));
        let extracted_effort = extract_reasoning_effort(&value);
        if let Some(model) = extracted_model {
            let (base, embedded_effort) = split_parenthesized_effort(&model);
            if !base.is_empty() {
                self.set_base_model(Some(base.to_string()));
            }
            if let Some(effort) = extracted_effort.or(embedded_effort) {
                self.set_reasoning_effort(Some(effort));
            } else if value.get("type").and_then(Value::as_str) == Some("turn_context") {
                self.set_reasoning_effort(None);
            }
        } else if let Some(effort) = extracted_effort {
            self.set_reasoning_effort(Some(effort));
        }

        let root_type = value.get("type").and_then(Value::as_str);
        if root_type == Some("system") {
            let subtype = value.get("subtype").and_then(Value::as_str);
            match subtype {
                Some("away_summary") => {
                    if let Some(raw_recap) = value.get("content").and_then(Value::as_str) {
                        let cleaned = clean_recap_text(raw_recap);
                        if !cleaned.is_empty() {
                            let recap = project_recap(
                                &self.id,
                                self.total,
                                &cleaned,
                                extract_timestamp(&value),
                            );
                            self.push_projected(Some(recap));
                        }
                    }
                    self.set_turn_idle();
                    return;
                }
                Some("turn_duration") => {
                    self.set_turn_idle();
                    return;
                }
                Some("stop_hook_summary") => {
                    if value.get("preventedContinuation").and_then(Value::as_bool) != Some(true) {
                        self.set_turn_idle();
                    }
                    return;
                }
                _ => return,
            }
        }
        if root_type == Some("event_msg") {
            match value
                .get("payload")
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
            {
                Some("task_started") => {
                    self.set_turn_running();
                    return;
                }
                Some("task_complete") => {
                    self.set_turn_idle();
                    return;
                }
                Some("turn_aborted") => {
                    self.set_turn_idle();
                }
                _ => {}
            }
        }

        let Some(mut message) = parse_message(&value) else {
            return;
        };
        if is_turn_aborted_message(&message) {
            self.set_turn_idle();
            if self.last_was_turn_aborted {
                return;
            }
            self.last_was_turn_aborted = true;
        } else {
            self.last_was_turn_aborted = false;
        }
        if is_claude_interrupt_message(&message) {
            self.set_turn_idle();
        } else if message.role == "user" {
            let combined = if message.parts.is_empty() {
                message.content.clone()
            } else {
                message
                    .parts
                    .iter()
                    .map(|p| p.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let (arg_model, arg_effort) = parse_local_command_args(&combined);
            if arg_model.is_some() {
                self.pending_command_model = arg_model;
            }
            if let Some(effort) = arg_effort {
                self.set_reasoning_effort(Some(effort));
            }
            let (cmd_model, cmd_effort) =
                parse_local_command_model_update(&combined, self.pending_command_model.as_deref());
            if let Some(model) = cmd_model {
                let (base, embedded) = split_parenthesized_effort(&model);
                if !base.is_empty() {
                    self.set_base_model(Some(base.to_string()));
                }
                if let Some(effort) = embedded {
                    self.set_reasoning_effort(Some(effort));
                }
            }
            if let Some(effort) = cmd_effort {
                self.set_reasoning_effort(Some(effort));
            }
            let combined_lower = combined.to_ascii_lowercase();
            if combined_lower.contains("<local-command-stdout") {
                self.pending_command_model = None;
            }
            let is_non_turn_control = is_turn_aborted_message(&message)
                || is_local_command_xml_only(&combined)
                || combined
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("<task-notification");
            if !is_non_turn_control && !combined.trim().is_empty() {
                self.pending_command_model = None;
                self.set_turn_running();
            }
        }
        if message.role == "assistant" {
            if message
                .parts
                .iter()
                .any(|p| matches!(p.kind.as_str(), "tool_call" | "reasoning"))
                || value
                    .get("message")
                    .and_then(|m| m.get("stop_reason"))
                    .and_then(Value::as_str)
                    == Some("tool_use")
            {
                self.set_turn_running();
            }
            match &message.model {
                None => {
                    message.model = self.runtime_model();
                }
                Some(existing) if !existing.contains('(') => {
                    if let Some(effort) = &self.reasoning_effort {
                        if self
                            .base_model
                            .as_deref()
                            .is_some_and(|base| base.eq_ignore_ascii_case(existing))
                        {
                            message.model = Some(format!("{existing}({effort})"));
                        }
                    }
                }
                _ => {}
            }
        }
        let projected = project(&self.id, self.total, &message);
        self.push_projected(projected);
    }

    pub fn update(&mut self, path: &Path, stop: Option<usize>) -> Result<bool, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let stamp = Stamp::from(&file.metadata().map_err(|e| e.to_string())?);
        if stop.is_none() && self.stamp.as_ref() == Some(&stamp) {
            return Ok(false);
        }
        let mut reset = self.stamp.as_ref().is_some_and(|old| {
            stamp.created != old.created
                || stamp.len < self.offset
                || (stamp.len == old.len && stamp.modified != old.modified)
        });
        if !reset && self.offset > 0 {
            let mut head = vec![0; self.prefix.len()];
            self.probe_bytes += head.len() as u64;
            if file.read_exact(&mut head).is_err() || head != self.prefix {
                reset = true;
            }
            file.seek(SeekFrom::Start(self.offset - self.boundary.len() as u64))
                .map_err(|e| e.to_string())?;
            let mut tail = vec![0; self.boundary.len()];
            self.probe_bytes += tail.len() as u64;
            if file.read_exact(&mut tail).is_err() || tail != self.boundary {
                reset = true;
            }
        }
        if reset {
            *self = Self::new(&self.id, &self.cwd);
        }
        file.seek(SeekFrom::Start(self.offset))
            .map_err(|e| e.to_string())?;
        if self.committed_tail && stamp.len > self.offset {
            let mut byte = [0];
            file.read_exact(&mut byte).map_err(|e| e.to_string())?;
            if matches!(byte[0], b'\n' | b'\r') {
                self.offset += 1;
                self.read_bytes += 1;
                if self.prefix.len() < 256 {
                    self.prefix.push(byte[0]);
                }
                self.boundary.push(byte[0]);
                if self.boundary.len() > 64 {
                    self.boundary.remove(0);
                }
                self.committed_tail = false;
            } else {
                // A previously valid no-newline tail was extended, not a new record.
                *self = Self::new(&self.id, &self.cwd);
                file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            }
        }
        // A snapshot has a fixed EOF; a busy CLI cannot keep this request open forever.
        let mut input =
            BufReader::with_capacity(64 * 1024, file.take(stamp.len.saturating_sub(self.offset)));
        loop {
            let chunk = input.fill_buf().map_err(|e| e.to_string())?;
            if chunk.is_empty() {
                break;
            }
            let size = chunk
                .iter()
                .position(|b| *b == b'\n')
                .map_or(chunk.len(), |n| n + 1);
            if self.pending.len() + size > MAX_LINE {
                return Err("transcript_record_too_large".into());
            }
            self.pending.extend_from_slice(&chunk[..size]);
            self.offset += size as u64;
            self.read_bytes += size as u64;
            if self.prefix.len() < 256 {
                self.prefix
                    .extend_from_slice(&chunk[..size.min(256 - self.prefix.len())]);
            }
            self.boundary.extend_from_slice(&chunk[..size]);
            if self.boundary.len() > 64 {
                self.boundary.drain(..self.boundary.len() - 64);
            }
            let complete = self.pending.last() == Some(&b'\n');
            input.consume(size);
            if complete {
                let raw = std::mem::take(&mut self.pending);
                self.line(&raw);
                if stop.is_some_and(|end| self.total >= end) {
                    break;
                }
            }
        }
        if !self.pending.is_empty() && serde_json::from_slice::<Value>(&self.pending).is_ok() {
            let raw = std::mem::take(&mut self.pending);
            self.line(&raw);
            self.committed_tail = true;
        }
        self.stamp = Some(stamp);
        Ok(true)
    }

    pub fn page(
        &self,
        before: Option<usize>,
        detailed: bool,
        revision: Option<&str>,
    ) -> TranscriptPage {
        let revision_now = format!("{}:{}:{}", self.epoch, self.total, self.state_version);
        let available = self.identity.as_deref() == Some(&self.id)
            && self
                .project
                .as_deref()
                .is_some_and(|project| cwd_matches_live_project(project, &self.cwd));
        let unchanged = available && before.is_none() && revision == Some(&revision_now);
        let end = before.unwrap_or(self.total).min(self.total);
        let mut start = end;
        let mut messages = Vec::new();
        let mut bytes = 1024;
        if available && !unchanged {
            for (index, entry, _) in self.ring.iter().rev().filter(|(i, _, _)| *i < end).take(40) {
                let entry = entry
                    .clone()
                    .and_then(|m| if detailed { Some(m) } else { text_only(m) });
                if let Some(message) = entry {
                    let size = serde_json::to_vec(&message).unwrap().len() + 1;
                    if !messages.is_empty() && bytes + size > PAGE_BYTES {
                        break;
                    }
                    bytes += size;
                    messages.push(message);
                }
                start = *index;
            }
            messages.reverse();
        }
        TranscriptPage {
            available,
            reason: (!available).then(|| "missing".into()),
            cli_session_id: self.id.clone(),
            revision: revision_now,
            epoch: self.epoch.clone(),
            unchanged,
            start,
            total: self.total,
            runtime_model: available.then(|| self.runtime_model()).flatten(),
            turn_state: available
                .then(|| self.turn_state.map(str::to_string))
                .flatten(),
            turn_settled_seq: (available && self.turn_settled_seq > 0)
                .then_some(self.turn_settled_seq),
            messages,
        }
    }

    pub fn older(
        &self,
        path: &Path,
        before: usize,
        detailed: bool,
    ) -> Result<TranscriptPage, String> {
        let mut replay = Self::new(&self.id, &self.cwd);
        replay.update(path, Some(before.min(self.total)))?;
        let mut page = replay.page(Some(before.min(self.total)), detailed, None);
        page.total = self.total;
        page.epoch = self.epoch.clone();
        page.revision = format!("{}:{}:{}", self.epoch, self.total, self.state_version);
        page.runtime_model = None;
        page.turn_state = None;
        page.turn_settled_seq = None;
        Ok(page)
    }
}
