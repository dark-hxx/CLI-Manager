//! 每个直启 CLI 独立收件箱。原始 Hook 只在 stdin 里，文件仅携带父子标识、短角色名和事件。
//! 不读取事件指定的文件。外部配置的检查与显式安装另见 setup。
use super::{Source, Workspace, discovery::valid_child};
use crate::{model::Tool, style::*};
use gpui::{ClipboardItem, Context, Div, prelude::*, px};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(crate) mod diagnostic;
use diagnostic::Outcome;
mod antigravity;
#[cfg(test)]
mod codex_tests;
mod external;
mod goal;
#[cfg(test)]
mod native_tests;
pub(crate) use goal::Store as GoalStore;

pub(crate) const KEY: &str = "CLI_MANAGER_AGENT_CHANNEL";
const PREFIX: &str = "cli-manager-agent-";
const MAX_BYTES: usize = 256 * 1024;
const CODEX_MAX_BYTES: usize = 16 * 1024 * 1024;

fn input_limit(tool: Option<Tool>) -> usize {
    if tool == Some(Tool::Codex) {
        CODEX_MAX_BYTES
    } else {
        MAX_BYTES
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Copy, Clone)]
enum Kind {
    SessionStart,
    SubagentStart,
    SubagentStop,
    UserPromptSubmit,
    Notification,
    Question,
    PermissionRequest,
    PreToolUse,
    StopFailure,
    Interrupt,
    PostToolUse,
    Stop,
}

pub(crate) enum TaskPhase {
    Waiting,
    Running,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(alias = "hookEventName", alias = "event")]
    hook_event_name: Option<Kind>,
    #[serde(alias = "sessionId", alias = "thread_id")]
    session_id: String,
    #[serde(default, alias = "toolName")]
    tool_name: Option<String>,
    #[serde(default, alias = "permissionMode")]
    permission_mode: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default, alias = "agentId")]
    agent_id: Option<String>,
    #[serde(default, alias = "toolUseId")]
    tool_use_id: Option<String>,
    #[serde(default, alias = "agentType")]
    agent_type: Option<String>,
    // 仅识别已知字符串，类型不符时不影响整条回调。
    #[serde(default)]
    source: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
struct Signal {
    #[serde(skip)]
    goal: Option<goal::Goal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Tool>,
    kind: Kind,
    // Claude 在同一进程内换了会话（/clear、/resume），区别于嵌套启动的 claude -p。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    switched: bool,
    sent: u64,
    parent: String,
    agent: Option<String>,
    role: Option<String>,
}

fn safe_role(name: &str) -> bool {
    name.len() <= 48 && valid_child(name)
}

impl Signal {
    // Codex /clear 后可能到首次提问才发 Hook，且用户可以只安装提问事件。
    fn starts_new_session(&self) -> bool {
        match self.source {
            Some(Tool::Codex) => matches!(self.kind, Kind::SessionStart | Kind::UserPromptSubmit),
            Some(Tool::Claude) => self.kind == Kind::SessionStart && self.switched,
            Some(tool) if super::extra_live(tool) => self.kind == Kind::SessionStart,
            _ => false,
        }
    }

    fn valid(&self) -> bool {
        let extra = self
            .source
            .is_some_and(|t| crate::settings::native::EXTRA.contains(&t));
        (if extra {
            valid_child(&self.parent)
        } else {
            crate::session_history::valid_id(&self.parent)
        }) && self.role.as_deref().is_none_or(safe_role)
            && match self.kind {
                Kind::SubagentStart | Kind::SubagentStop => {
                    self.agent.as_deref().is_some_and(valid_child)
                }
                _ => self.agent.is_none() && self.role.is_none(),
            }
    }

    fn decode(input: &[u8]) -> Option<Self> {
        Self::primary(None, input)
    }

    fn primary(source: Option<Tool>, input: &[u8]) -> Option<Self> {
        Self::primary_callback(source, input, None).ok()
    }

    fn primary_callback(
        source: Option<Tool>,
        input: &[u8],
        legacy: Option<&str>,
    ) -> Result<Self, Outcome> {
        if input.len() > input_limit(source) {
            return Err(if source == Some(Tool::Codex) {
                Outcome::CodexTooLarge
            } else {
                Outcome::TooLarge
            });
        }
        let raw: Payload =
            serde_json::from_slice(input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input))
                .map_err(|_| Outcome::Invalid)?;
        let native = if let Some(callback) = legacy {
            let definitions = match source {
                Some(Tool::Codex) => super::hook_compat::CALLBACKS,
                Some(Tool::Claude) => super::hook_compat::CLAUDE,
                _ => return Err(Outcome::Invalid),
            };
            let expected = definitions
                .iter()
                .filter(|&&(_, _, name)| name == callback)
                .filter_map(|&(event, _, _)| {
                    serde_json::from_value::<Kind>(serde_json::Value::from(event)).ok()
                })
                .find(|expected| raw.hook_event_name.is_none_or(|actual| actual == *expected))
                .ok_or(Outcome::Invalid)?;
            if matches!(callback, "AgentToolStart" | "AgentToolStop")
                && !matches!(raw.tool_name.as_deref(), Some("Agent" | "Task"))
            {
                return Err(Outcome::Invalid);
            }
            expected
        } else {
            raw.hook_event_name.ok_or(Outcome::Invalid)?
        };
        let agent_tool = source == Some(Tool::Claude)
            && matches!(raw.tool_name.as_deref(), Some("Agent" | "Task"))
            && matches!(native, Kind::PreToolUse | Kind::PostToolUse)
            && (matches!(legacy, Some("AgentToolStart" | "AgentToolStop"))
                || (legacy.is_none() && raw.tool_use_id.is_some()));
        let kind = match native {
            Kind::PreToolUse if agent_tool => Kind::SubagentStart,
            Kind::PostToolUse if agent_tool => Kind::SubagentStop,
            Kind::PreToolUse | Kind::Notification
                if matches!(
                    raw.tool_name.as_deref(),
                    Some("request_user_input" | "request_user_input_async" | "AskUserQuestion")
                ) =>
            {
                Kind::Question
            }
            Kind::UserPromptSubmit
                if raw
                    .prompt
                    .as_deref()
                    .is_some_and(|p| local_command(source, p)) =>
            {
                return Err(Outcome::Filtered);
            }
            k => k,
        };
        if legacy == Some("Notification") && !matches!(kind, Kind::Question | Kind::Notification) {
            return Err(Outcome::Filtered);
        }
        if matches!(
            kind,
            Kind::PermissionRequest | Kind::Question | Kind::Notification
        ) && source == Some(Tool::Codex)
            && matches!(
                raw.permission_mode.as_deref(),
                Some("dontAsk" | "bypassPermissions")
            )
        {
            return Err(Outcome::Filtered);
        }
        let signal = Self {
            goal: None,
            source,
            kind,
            switched: source == Some(Tool::Claude)
                && kind == Kind::SessionStart
                && matches!(raw.source.as_str(), Some("clear" | "resume")),
            sent: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_err(|_| Outcome::Invalid)?
                .as_micros()
                .try_into()
                .map_err(|_| Outcome::Invalid)?,
            parent: raw.session_id,
            agent: if agent_tool {
                raw.tool_use_id.or(raw.agent_id)
            } else {
                raw.agent_id
            },
            role: raw.agent_type.filter(|s| safe_role(s)),
        };
        signal.valid().then_some(signal).ok_or(Outcome::Invalid)
    }
}

// Purely local slash commands have no matching Stop callback.
fn local_command(source: Option<Tool>, prompt: &str) -> bool {
    let Some(cmd) = prompt
        .split_whitespace()
        .next()
        .and_then(|v| v.strip_prefix('/'))
    else {
        return false;
    };
    match cmd.to_ascii_lowercase().as_str() {
        "model" | "effort" | "fast" | "status" | "cost" | "context" | "help" | "clear"
        | "config" | "theme" | "permissions" | "login" | "logout" | "mcp" | "hooks" | "agents"
        | "tasks" | "todos" | "stats" | "usage" | "copy" | "export" | "rename" | "resume"
        | "rewind" | "bug" | "exit" | "quit" => true,
        "approvals" | "reasoning" | "new" | "diff" | "ps" | "personality" => {
            source == Some(Tool::Codex)
        }
        "vim" | "memory" | "doctor" | "color" | "release-notes" | "terminal-setup" | "add-dir"
        | "ide" | "install-github-app" | "upgrade" => source == Some(Tool::Claude),
        _ => false,
    }
}

#[derive(Default)]
struct Task {
    seen_goals: Vec<(goal::Goal, u64)>,
    sent: u64,
    children: std::collections::HashSet<String>,
    parent: Option<String>,
    phase: Option<Kind>,
}
impl Task {
    fn idle(&self) -> bool {
        !matches!(
            self.phase,
            Some(
                Kind::UserPromptSubmit
                    | Kind::PreToolUse
                    | Kind::PostToolUse
                    | Kind::PermissionRequest
                    | Kind::Question
                    | Kind::Notification
            )
        )
    }

    fn transition(&mut self, event: &Signal) -> Option<crate::settings::Event> {
        self.transition_with(event, false)
    }

    fn transition_with(
        &mut self,
        event: &Signal,
        switch_allowed: bool,
    ) -> Option<crate::settings::Event> {
        use crate::settings::Event;
        if (event.starts_new_session()
            || switch_allowed
            || (event.source == Some(Tool::Pi) && event.kind == Kind::SessionStart))
            && event.sent > self.sent
            && self.parent.as_ref() != Some(&event.parent)
        {
            *self = Self::default();
        }
        if self.parent.is_none() {
            if matches!(event.kind, Kind::SubagentStart | Kind::SubagentStop)
                && !matches!(event.source, Some(Tool::Grok | Tool::Kimi))
            {
                return None;
            }
            self.parent = Some(event.parent.clone());
        }
        if self.parent.as_ref() != Some(&event.parent) || event.sent < self.sent {
            return None;
        }
        if matches!(event.kind, Kind::SubagentStart | Kind::SubagentStop) {
            if let Some(id) = event.agent.as_ref() {
                if event.kind == Kind::SubagentStop {
                    self.children.remove(id);
                } else if self.children.len() < 128 {
                    self.children.insert(id.clone());
                }
            }
            return None;
        }
        if event.kind == Kind::PreToolUse
            && matches!(
                self.phase,
                Some(Kind::PermissionRequest | Kind::Question | Kind::Notification)
            )
        {
            return None;
        }
        if matches!(
            self.phase,
            Some(Kind::Stop | Kind::StopFailure | Kind::Interrupt)
        ) && matches!(event.kind, Kind::PostToolUse | Kind::PreToolUse)
        {
            return None;
        }
        if event.kind == Kind::UserPromptSubmit {
            self.seen_goals.clear();
        } else if event.kind == Kind::Stop
            && let Some(goal) = event.goal.as_ref()
        {
            return self.goal_stop(goal, event.sent);
        }
        // A user may install just Stop or just approvals; the next turn then has
        // no intermediate running event. Suppress duplicates only within a burst.
        let duplicate =
            self.phase == Some(event.kind) && event.sent.saturating_sub(self.sent) < 2_000_000;
        self.sent = event.sent;
        if duplicate {
            return None;
        }
        self.phase = Some(event.kind);
        match event.kind {
            Kind::SessionStart => Some(Event::SessionStart),
            Kind::UserPromptSubmit => Some(Event::Running),
            Kind::PermissionRequest => Some(Event::Waiting),
            Kind::Question => Some(Event::Question),
            Kind::Notification => Some(Event::Reminder),
            Kind::Stop | Kind::StopFailure | Kind::Interrupt => {
                self.children.clear();
                Some(match event.kind {
                    Kind::Interrupt => Event::Interrupted,
                    Kind::StopFailure => Event::Failure,
                    _ => Event::Finished,
                })
            }
            _ => None,
        }
    }
}

pub(crate) struct Bridge {
    pub(crate) goals: Option<GoalStore>,
    pub(crate) native_transcript: bool,
    dir: tempfile::TempDir,
    task: Task,
    pub(super) started: SystemTime,
}

fn channel(prefix: &str) -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix).rand_bytes(24);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        builder
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(crate::platform::bridge::root()?)
    }
    #[cfg(not(target_os = "macos"))]
    builder.tempdir()
}

#[cfg(target_os = "macos")]
use crate::platform::files::open_regular;
#[cfg(not(target_os = "macos"))]
fn open_regular(path: &Path) -> std::io::Result<fs::File> {
    fs::File::open(path)
}

impl Bridge {
    // 续聊的窗格可能早于首个 Hook 存在，换绑要同时核对任务和当前阅读目标。
    fn accept_managed(
        &mut self,
        event: &Signal,
        pane: Option<&super::Pane>,
    ) -> (Option<crate::settings::Event>, bool) {
        // Antigravity 在空闲态（或原空会话尚未落盘）切对话时可能只触发 PreInvocation；
        // 运行中收到不同 ID 的 PreInvocation 仍保持拒绝，避免子代理抢占主会话。
        let agy_switch = event.source == Some(Tool::Agy)
            && event.kind == Kind::UserPromptSubmit
            && (self.task.idle()
                || pane.is_some_and(|p| {
                    !p.linked_manually
                        && p.source.tool == Tool::Agy
                        && p.source.file.as_os_str().is_empty()
                }));
        let changing = (event.starts_new_session() || agy_switch)
            && pane.is_some_and(|p| {
                Some(p.source.tool) == event.source && p.source.parent != event.parent
            });
        // 子线程可能继承同一通道。已知的子任务即使未在回调中标明 agent_id 也不能接管。
        if changing
            && pane.is_some_and(|p| {
                p.pending.contains_key(&event.parent)
                    || p.dismissed.contains(&event.parent)
                    || p.items.iter().any(|child| child.id == event.parent)
            })
        {
            return (None, false);
        }
        let notice = self.task.transition_with(event, agy_switch);
        let rebind = changing && notice.is_some() && pane.is_some_and(|p| !p.linked_manually);
        (notice, rebind)
    }

    pub(crate) fn new() -> std::io::Result<Self> {
        channel(PREFIX).map(|dir| Self {
            goals: None,
            dir,
            task: Task::default(),
            native_transcript: false,
            started: SystemTime::now(),
        })
    }

    pub(crate) fn key(&self) -> Option<String> {
        Some(self.dir.path().file_name()?.to_str()?.to_owned())
    }

    fn drain(path: &Path) -> Vec<Signal> {
        #[cfg(target_os = "macos")]
        if !crate::platform::bridge::private_dir(path) {
            return Vec::new();
        }
        let Ok(files) = fs::read_dir(path) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for entry in files.take(64).flatten() {
            let path = entry.path();
            #[cfg(target_os = "macos")]
            let ok = crate::local_fs::local_drive_metadata(&path)
                .is_some_and(|m| m.is_file() && m.len() < 512);
            #[cfg(not(target_os = "macos"))]
            let ok = crate::local_fs::local_temp_leaf_metadata(&path)
                .is_some_and(|m| m.is_file() && m.len() < 512);
            if path.extension().is_none_or(|ext| ext != "event") || !ok {
                continue;
            }
            if let Ok(file) = open_regular(&path)
                && let Ok(event) = serde_json::from_reader::<_, Signal>(file.take(512))
                && event.valid()
            {
                events.push(event);
            }
            let _ = fs::remove_file(path);
        }
        // 同批开始与结束即使文件系统枚举逆序，也不能复活已结束的子任务。
        events.sort_by_key(|event| (event.sent, event.kind as u8));
        events
    }
}

fn inbox(key: &str) -> Option<PathBuf> {
    scoped_inbox(key, PREFIX)
}
fn valid_channel(key: &str, prefix: &str) -> bool {
    key.strip_prefix(prefix).is_some_and(|suffix| {
        suffix.len() == 24 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

fn managed_inbox(key: &str, tool: Option<Tool>) -> Option<PathBuf> {
    let path = inbox(key);
    if path.is_none()
        && valid_channel(key, PREFIX)
        && let Some(tool) = tool
    {
        diagnostic::record(tool, None, Outcome::Expired);
    }
    path
}
fn scoped_inbox(key: &str, prefix: &str) -> Option<PathBuf> {
    if !valid_channel(key, prefix) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let path = crate::platform::bridge::root().ok()?.join(key);
        crate::platform::bridge::private_dir(&path).then_some(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let path = std::env::temp_dir().join(key);
        crate::local_fs::local_temp_leaf_metadata(&path)
            .filter(|m| m.is_dir())
            .map(|_| path)
    }
}

fn send(path: &Path, event: &Signal) -> std::io::Result<()> {
    if fs::read_dir(path)?.take(128).count() >= 128 {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    let mut output = tempfile::NamedTempFile::new_in(path)?;
    serde_json::to_writer(&mut output, event)?;
    output.flush()?;
    let final_path = output.path().with_extension("event");
    output.persist_noclobber(final_path)?;
    Ok(())
}

// 已失效、禁用或伪造的托管通道不可降级为外部事件。
pub(crate) fn handle(original: bool) {
    let args: Vec<_> = std::env::args_os().skip(2).collect();
    let (adapter, event, legacy) = if original {
        let [source_flag, source, event_flag, name, extra @ ..] = args.as_slice() else {
            return;
        };
        if source_flag != "--source" || event_flag != "--event" {
            return;
        }
        let Some(callback) = name.to_str() else {
            return;
        };
        match source.to_str() {
            Some("codex" | "claude") if extra.is_empty() => (source.to_str(), None, Some(callback)),
            Some("grok") if extra.is_empty() => (Some("grok"), Some(callback), None),
            Some("kimi") if matches!(extra,[owner,value] if owner=="--owner" && value=="cli-manager-local") =>
            {
                let native = if callback == "UserPromptSubmit" {
                    "TurnStarted"
                } else {
                    callback
                };
                (Some("kimi"), Some(native), None)
            }
            Some("antigravity") => return antigravity::handle(callback, extra),
            _ => return,
        }
    } else {
        (
            args.first().and_then(|s| s.to_str()),
            args.get(1).and_then(|s| s.to_str()),
            None,
        )
    };
    if adapter == Some("agy") {
        return antigravity::handle(event.unwrap_or_default(), args.get(2..).unwrap_or_default());
    }
    let tool = match (adapter, event) {
        (Some("claude"), _) => Some(Tool::Claude),
        (Some("codex"), None) => Some(Tool::Codex),
        (Some("kimi"), Some(_)) => Some(Tool::Kimi),
        (Some("pi"), Some(_)) => Some(Tool::Pi),
        (Some("grok"), Some(_)) => Some(Tool::Grok),
        (Some("opencode"), Some(_)) => Some(Tool::OpenCode),
        (None, None) if args.is_empty() => None,
        _ => return,
    };
    let path = match std::env::var(KEY) {
        Ok(key) => managed_inbox(&key, tool),
        Err(std::env::VarError::NotPresent) => crate::model::data_dir()
            .ok()
            .and_then(|d| external::destination(&d, adapter?)),
        Err(_) => None,
    };
    let Some(path) = path else {
        return;
    };
    let data = read_input(input_limit(tool)).map_err(|err| match (tool, err) {
        (Some(Tool::Codex), Outcome::TooLarge) => Outcome::CodexTooLarge,
        _ => err,
    });
    // Older untagged callbacks cannot be attributed to a specific CLI.
    let Some(tool) = tool else {
        if let Ok(data) = data
            && let Some(signal) = Signal::decode(&data)
        {
            let _ = send(&path, &signal);
        }
        return;
    };
    let result = data.and_then(|data| match tool {
        Tool::Claude | Tool::Codex => Signal::primary_callback(Some(tool), &data, legacy.or(event)),
        _ => adapt(tool, event.ok_or(Outcome::Invalid)?, &data),
    });
    diagnostic::dispatch(tool, &path, result);
}

fn read_input(limit: usize) -> Result<Vec<u8>, Outcome> {
    let mut data = Vec::new();
    std::io::stdin()
        .take((limit + 1) as u64)
        .read_to_end(&mut data)
        .map_err(|_| Outcome::Input)?;
    if data.len() > limit {
        return Err(Outcome::TooLarge);
    }
    Ok(data)
}

fn adapt(tool: Tool, name: &str, bytes: &[u8]) -> Result<Signal, Outcome> {
    if tool == Tool::Agy {
        return antigravity::observe(name, bytes);
    }
    if bytes.len() > MAX_BYTES {
        return Err(Outcome::TooLarge);
    }
    let input: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Outcome::Invalid)?;
    let source = tool.command();
    let kind = match (source, name) {
        ("kimi", "TurnStarted") | ("grok" | "pi" | "opencode", "UserPromptSubmit") => {
            Kind::UserPromptSubmit
        }
        ("kimi", "PermissionResult") | ("grok", "PostToolUse" | "ToolStop") => Kind::PostToolUse,
        ("grok", "ToolStart") => Kind::PreToolUse,
        ("grok" | "kimi", "PermissionRequest") => Kind::PermissionRequest,
        ("grok" | "kimi", "SubagentStart") | ("grok", "AgentToolStart") => Kind::SubagentStart,
        ("grok" | "kimi", "SubagentStop") | ("grok", "AgentToolStop") => Kind::SubagentStop,
        ("kimi" | "pi" | "grok" | "opencode", "StopFailure") => Kind::StopFailure,
        ("kimi" | "pi", "Interrupt") => Kind::Interrupt,
        (_, "SessionStart") => Kind::SessionStart,
        (_, "Stop") => Kind::Stop,
        _ => return Err(Outcome::Invalid),
    };
    let field = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str());
    let native = match (source, name) {
        ("grok", "AgentToolStart" | "PermissionRequest" | "ToolStart") => "PreToolUse",
        ("grok", "AgentToolStop" | "ToolStop") => "PostToolUse",
        _ => name,
    };
    if field(&["hookEventName", "hook_event_name"]).is_some_and(|e| e != name && e != native) {
        return Err(Outcome::Invalid);
    }
    if tool == Tool::Grok
        && kind == Kind::PermissionRequest
        && field(&["permissionMode", "permission_mode"]) == Some("bypassPermissions")
    {
        return Err(Outcome::Filtered);
    }
    let id = field(&["sessionId", "session_id"]).ok_or(Outcome::Invalid)?;
    if tool == Tool::OpenCode
        && !id.strip_prefix("ses_").is_some_and(|s| {
            !s.is_empty() && s.len() <= 124 && s.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    {
        return Err(Outcome::Invalid);
    }
    let agent = if matches!(kind, Kind::SubagentStart | Kind::SubagentStop) {
        Some(
            field(&[
                "agent_id",
                "agentId",
                "subagent_id",
                "subagentId",
                "tool_use_id",
                "toolUseId",
            ])
            .ok_or(Outcome::Invalid)?
            .to_owned(),
        )
    } else {
        None
    };
    let signal = Signal {
        goal: None,
        source: Some(tool),
        kind,
        switched: false,
        sent: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Outcome::Invalid)?
            .as_micros()
            .try_into()
            .map_err(|_| Outcome::Invalid)?,
        parent: id.to_owned(),
        agent,
        role: None,
    };
    signal.valid().then_some(signal).ok_or(Outcome::Invalid)
}

impl Workspace {
    pub(crate) fn set_primary_hook_path(
        &mut self,
        tool: Tool,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if !self.provider_writable(cx) || self.agents.setup_busy {
            return;
        }
        let value = value.trim().trim_matches('"');
        let path = (!value.is_empty()).then(|| PathBuf::from(value));
        if let Some(dir) = &path
            && !super::setup::allowed_dir(dir)
        {
            self.show(
                if cfg!(windows) {
                    self.t(
                        "请输入本机绝对目录或 WSL 用户目录下的 CLI 路径",
                        "Enter an absolute local folder or a WSL CLI folder under your home.",
                    )
                } else {
                    self.t("请输入本机绝对目录", "Enter an absolute local folder.")
                },
                cx,
            );
            return;
        }
        let i = usize::from(tool == Tool::Codex);
        if self.prefs.appearance.notifications.primary_dirs[i] == path {
            return;
        }
        self.prefs.appearance.notifications.primary_dirs[i] = path;
        self.agents.primary[i] = None;
        self.save();
        self.refresh_primary_hooks(cx);
        cx.notify();
    }
    fn set_primary_hook_wsl(
        &mut self,
        tool: Tool,
        distro: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.agents.primary_distro_menu = None;
        if !self.provider_writable(cx) || self.agents.setup_busy {
            cx.notify();
            return;
        }
        let Some(name) = distro else {
            self.set_primary_hook_path(tool, String::new(), cx);
            cx.notify();
            return;
        };
        let folder = if tool == Tool::Codex {
            ".codex"
        } else {
            ".claude"
        };
        let request = self.request;
        let task = cx.background_spawn(async move {
            let home = crate::settings::native::wsl::home(&name)?;
            crate::wsl::to_unc(&name, &format!("{home}/{folder}"))
        });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let resolved = task.await;
            let _ = view.update(cx, |ui, cx| {
                if ui.page != crate::workspace::Page::Settings
                    || ui.section != crate::settings::Section::Hooks
                    || ui.request != request
                {
                    return;
                }
                if let Some(dir) = resolved.and_then(|p| p.to_str().map(str::to_owned)) {
                    ui.set_primary_hook_path(tool, dir, cx);
                } else {
                    ui.show(
                        ui.t(
                            "无法获取该 WSL 发行版的主目录",
                            "Cannot resolve the WSL distribution home directory.",
                        ),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
    fn primary_bridge_environment(
        &self,
        tool: Tool,
        i: usize,
        dir: Option<&Path>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let local = self.t("本机", "Local");
        let selected = dir
            .and_then(crate::wsl::unc)
            .map(|(distro, _)| format!("WSL · {distro}"))
            .unwrap_or_else(|| local.to_owned());
        let open = self.agents.primary_distro_menu == Some(i);
        let state = &self.preferences.native;
        col()
            .flex_none()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(10.))
                    .child(text(self.t("安装环境", "Install environment"), 12., p.sub))
                    .child(
                        p.button(("primary-hook-environment", i), "")
                            .min_w(px(160.))
                            .justify_between()
                            .child(selected)
                            .child(icon(DOWN, 14., p.sub))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.agents.setup_busy {
                                    return;
                                }
                                ui.agents.primary_distro_menu = (!open).then_some(i);
                                if !open && !ui.preferences.native.busy {
                                    ui.get_distros(cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(open, |d| {
                d.child(
                    col().flex_none().gap(px(3.)).children(
                        std::iter::once(local.to_string())
                            .chain(state.names.clone())
                            .enumerate()
                            .map(|(n, name)| {
                                p.button(("primary-hook-wsl-select", (i * 64) + n), "")
                                    .justify_start()
                                    .child(name.clone())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.set_primary_hook_wsl(
                                            tool,
                                            (n != 0).then(|| name.clone()),
                                            cx,
                                        )
                                    }))
                            }),
                    ),
                )
            })
    }
    fn choose_native_hook_dir(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.picking || !self.provider_writable(cx) {
            return;
        }
        self.picking = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.t("选择 Hook 配置目录", "Choose Hook folder").into()),
        });
        cx.spawn(async move |view, cx| {
            let selected = picker.await;
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                if ui.section == crate::settings::Section::Hooks
                    && ui.page == crate::workspace::Page::Settings
                    && let Ok(Ok(Some(paths))) = selected
                    && let Some(path) = paths.first().and_then(|v| v.to_str())
                {
                    ui.set_primary_hook_path(tool, path.to_owned(), cx)
                }
            });
        })
        .detach();
    }
    pub(crate) fn agent_hook_options(&self, p: Theme, cx: &Context<Self>) -> Div {
        let n = &self.prefs.appearance.notifications;
        let count = n
            .bridges
            .iter()
            .chain(n.extra.iter())
            .filter(|v| **v)
            .count();
        let refreshing = self.agents.checking || self.agents.setup_busy;
        col()
            .gap(px(10.))
            .flex_none()
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        text(self.t("CLI Hook 桥接", "CLI hook bridges"), 14., p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(format!("{count} / 7 {}", self.t("已启用", "enabled"))))
                    .child(row().flex_1())
                    .child(
                        p.button(
                            "refresh-bridges",
                            if refreshing {
                                self.t("检查中…", "Checking…")
                            } else {
                                self.t("刷新全部", "Refresh all")
                            },
                        )
                        .when(!refreshing, |r| {
                            r.on_click(cx.listener(|ui, _, _, cx| {
                                ui.refresh_hook_status(cx);
                                cx.notify();
                            }))
                        }),
                    ),
            )
            .children(
                [Tool::Claude, Tool::Codex]
                    .into_iter()
                    .map(|tool| self.hook_card(tool, p, cx)),
            )
            .children(
                crate::settings::native::EXTRA
                    .into_iter()
                    .enumerate()
                    .map(|(i, tool)| self.extra_hook_card(i, tool, p, cx)),
            )
    }

    fn hook_card(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        use crate::settings::HookStatus as S;
        let n = &self.prefs.appearance.notifications;
        let codex = tool == Tool::Codex;
        let i = usize::from(codex);
        let report = self.agents.primary[i].as_ref();
        let status = self.primary_hook_status(i);
        let busy = status == S::Checking;
        let hint = if codex {
            self.t(
                "接收 Codex CLI 的运行、审批、完成与子 Agent 事件。",
                "Track Codex CLI tasks, approval requests, completion and subagents.",
            )
        } else {
            self.t(
                "接收 Claude Code 的运行、审批、完成、失败与子 Agent 事件。",
                "Track Claude Code tasks, approvals, completion, failures and subagents.",
            )
        };
        let card = self.bridge_panel(tool, hint, status, p, cx);
        if !n.bridge_open[i] {
            return card;
        }
        let dir = self.primary_dir(tool);
        let paths = self.agents.primary_paths[i];
        let notes = self.agents.primary_notes[i];
        let folder = dir
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        let ready = !matches!(
            status,
            S::Checking | S::Missing | S::Conflict | S::Error | S::Unsupported
        );
        let fallback = super::hooks::modules(tool).map(|module| (module, status));
        let items = report.map_or(&fallback, |r| &r.items);
        let mut body = col().gap(px(12.)).flex_none();
        let duplicates = report.is_some_and(|r| r.duplicates);
        if duplicates {
            body = body.child(text(
                self.t(
                    "config.toml 中有重复审核记录。请先修复，再管理事件。",
                    "Duplicate reviews in config.toml. Repair them before managing events.",
                ),
                12.,
                p.accent,
            ));
        }
        let renamed = report.is_some_and(|r| r.renamed);
        if let Some(r) = report.filter(|r| tool == Tool::Codex && r.repeated > 0) {
            body = body.child(text(
                format!(
                    "{} {}",
                    self.t(
                        "检测到重复注册，待合并条数",
                        "Duplicate registrations to merge"
                    ),
                    r.repeated
                ),
                12.,
                p.accent,
            ));
        }
        if renamed {
            body = body.child(text(
                self.t(
                    "检测到旧版 Hook、重复注册或失效路径。请确认当前安装位置再修复，修复后需在 CLI 中核对授权。",
                    "Legacy, duplicate or outdated hooks detected. Check this installation before repairing, then review trust in the CLI.",
                ),
                12.,
                p.accent,
            ));
        }
        body = body.child(diagnostic::status(
            self,
            p,
            tool,
            self.agents.primary_callbacks[i].as_ref(),
        ));
        if codex {
            let scope = report
                .and_then(|r| r.scope.as_ref())
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| self.t("暂不可用", "Unavailable").to_owned());
            let label = format!(
                "{}：{scope}",
                self.t("当前生效配置", "Effective configuration")
            );
            body = body.child(
                text(&label, 12., p.sub)
                    .truncate()
                    .id("codex-effective")
                    .tooltip(p.tip(label)),
            );
            if let Some(report) = report {
                if report.managed && !renamed && !duplicates {
                    let trust = if report.trusted {
                        self.t("已信任", "Trusted")
                    } else {
                        self.t(
                            "待审核 · 请在 Codex /hooks 中核对并信任命令",
                            "Pending review · Review and trust commands in Codex /hooks",
                        )
                    };
                    body = body.child(text(
                        trust,
                        12.,
                        if report.trusted {
                            p.green
                        } else if p.light_surface() {
                            0x976415
                        } else {
                            0xffc36a
                        },
                    ));
                }
                if report.override_feature {
                    body = body.child(text(
                        self.t(
                            "当前 profile 覆盖全局 Hooks 功能开关。",
                            "The active profile overrides the global hooks switch.",
                        ),
                        12.,
                        p.sub,
                    ));
                }
            }
        }
        let repair = report
            .and_then(|r| r.repair.as_ref())
            .filter(|v| !v.is_empty());
        let conflict_repair = status == S::Conflict && repair.is_some();
        let error: String = match status {
            S::Conflict if conflict_repair => format!(
                "{}{}",
                self.t(
                    "发现另一处 CLI-Manager 安装留下的 Hook（可一键接管修复）：",
                    "Hooks from another CLI-Manager installation found (can repair): ",
                ),
                repair.map(|v| v.join(", ")).unwrap_or_default()
            ),
            S::Conflict => self
                .t(
                    "发现其他路径或已修改的 CLI-Manager 命令，请手动检查后刷新。",
                    "Different or modified CLI-Manager commands. Inspect manually, then refresh.",
                )
                .to_owned(),
            S::Missing if !cfg!(windows) => self
                .t(
                    "找不到配置目录。请选择已有本机目录。",
                    "Configuration folder missing. Choose an existing local folder.",
                )
                .to_owned(),
            S::Missing => self
                .t(
                    "找不到配置目录。请选择已有本机目录或 WSL 用户目录。",
                    "Configuration folder missing. Choose an existing local or WSL home folder.",
                )
                .to_owned(),
            S::Error => report
                .and_then(|r| r.issue)
                .map_or_else(
                    || self.t("读取失败", "Read failed"),
                    |issue| self.hook_issue_label(issue),
                )
                .to_owned(),
            _ => String::new(),
        };
        if !error.is_empty() {
            body = body.child(text(&error, 12., p.red));
        }
        body = body
            .when(!duplicates, |body| {
                body.child(self.hook_grid(tool, items, p, cx))
            })
            .when(cfg!(windows), |body| {
                body.child(self.primary_bridge_environment(tool, i, dir.as_deref(), p, cx))
            })
            .child(
                col()
                    .gap(px(5.))
                    .child(text(
                        if !cfg!(windows) && codex {
                            self.t("Codex 配置目录", "Codex config folder")
                        } else if !cfg!(windows) {
                            self.t("Claude 配置目录", "Claude config folder")
                        } else if codex {
                            self.t(
                                "Codex 配置目录（可手动粘贴，支持 WSL UNC）",
                                "Codex config folder · accepts WSL UNC",
                            )
                        } else {
                            self.t(
                                "Claude 配置目录（可手动粘贴，支持 WSL UNC）",
                                "Claude config folder · accepts WSL UNC",
                            )
                        },
                        12.,
                        p.sub,
                    ))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(self.hook_path_input(tool, &folder, p, cx))
                            .child(
                                p.button(("primary-choose", i), self.t("选择目录", "Browse"))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.choose_native_hook_dir(tool, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        p.button(
                            ("primary-paths", i),
                            self.t("查看配置路径", "View config paths"),
                        )
                        .child(icon(if paths { "ChevronUp" } else { DOWN }, 13., p.muted))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.agents.primary_paths[i] = !paths;
                            cx.notify();
                        })),
                    )
                    .child(
                        p.button(("primary-notes", i), self.t("安装说明", "Install notes"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.agents.primary_notes[i] = !notes;
                                cx.notify();
                            })),
                    ),
            );
        if paths && let Some(dir) = dir {
            for (j, name) in [super::setup::file_name(tool), "config.toml"]
                .into_iter()
                .take(if codex { 2 } else { 1 })
                .enumerate()
            {
                let path = dir.join(name).display().to_string();
                body = body.child(
                    row()
                        .gap(px(8.))
                        .bg(gpui::rgb(p.bg))
                        .p(px(8.))
                        .rounded_md()
                        .child(
                            text(&path, 12., p.sub)
                                .flex_1()
                                .truncate()
                                .id(("primary-file", 2 * i + j))
                                .tooltip(p.tip(path.clone())),
                        )
                        .child(
                            p.icon_button(("copy-primary-path", i * 2 + j), COPY)
                                .tooltip(p.tip(self.t("复制路径", "Copy path")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                                    ui.show(ui.t("路径已复制", "Path copied"), cx);
                                })),
                        ),
                );
            }
        }
        if notes {
            let note = if codex {
                self.t("在 hooks.json 注册命令，安装全部时开启 config.toml 中的 [features].hooks。删除保留全局开关，点击「Hooks 功能」可单独管理。","Registers commands in hooks.json. Full install enables [features].hooks in config.toml. Removal keeps this switch; manage it via Hooks Feature.")
            } else {
                self.t("在 settings.json 注册事件；审批包含权限提示、空闲提示与 AskUserQuestion。","Registers events in settings.json, including permission prompts, idle prompts and AskUserQuestion.")
            };
            body=body.child(col().gap(px(6.)).bg(gpui::rgb(p.bg)).p(px(10.)).rounded_md()
                .child(text(note,12.,p.sub))
                .child(text(self.t("点击事件卡片可单独安装或移除；仅管理本程序命令。配置目录不会修改 CLI Home 或历史来源，清空恢复自动选择。","Click a card to install/remove just that module. Other apps’ commands are kept. The folder does not change CLI Home or history. Clear it to reset."),12.,p.sub)));
        }
        let install = !duplicates
            && ((ready && !matches!(status, S::Installed | S::Pending)) || conflict_repair);
        let remove = ready && !duplicates && report.is_some_and(|r| r.managed);
        card.child(
            body.child(
                row()
                    .gap(px(8.))
                    .child(
                        p.primary(("primary-hook-install", i))
                            .h(px(32.))
                            .text_size(px(13.))
                            .child(if duplicates {
                                self.t("修复重复审核记录", "Repair duplicate reviews")
                            } else if conflict_repair {
                                self.t("修复冲突", "Repair conflict")
                            } else if renamed {
                                self.t("修复旧版 Hook", "Repair legacy hooks")
                            } else {
                                self.t("安装 / 补全", "Install / repair")
                            })
                            .when(!install, |b| b.opacity(0.45).cursor_default())
                            .when(install, |b| {
                                b.on_click(cx.listener(move |ui, _, _, cx| {
                                    if conflict_repair {
                                        ui.review_primary_takeover(tool, cx)
                                    } else {
                                        ui.review_primary(tool, None, false, cx)
                                    }
                                }))
                            }),
                    )
                    .child(
                        p.button(
                            ("primary-hook-remove", i),
                            self.t("删除 Hook", "Remove hooks"),
                        )
                        .text_color(gpui::rgb(p.red))
                        .when(!remove, |b| b.opacity(0.45).cursor_default())
                        .when(remove, |b| {
                            b.on_click(cx.listener(move |ui, _, _, cx| {
                                ui.review_primary(tool, None, true, cx)
                            }))
                        }),
                    )
                    .child(row().flex_1())
                    .child(
                        p.button(("primary-hook-check", i), self.t("刷新状态", "Refresh"))
                            .when(!busy, |b| {
                                b.on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.refresh_primary_hooks(cx);
                                    cx.notify();
                                }))
                            }),
                    ),
            ),
        )
    }

    pub(crate) fn tab_hook_event(&self, id: u64) -> Option<crate::settings::Event> {
        use crate::settings::Event;
        let (_, bridge) = self.agents.channels.get(&id)?;
        match bridge.task.phase? {
            Kind::Question | Kind::Notification | Kind::PermissionRequest => Some(Event::Waiting),
            Kind::UserPromptSubmit | Kind::PostToolUse | Kind::PreToolUse => Some(Event::Running),
            Kind::Stop => Some(Event::Finished),
            Kind::StopFailure => Some(Event::Failure),
            Kind::Interrupt => Some(Event::Interrupted),
            Kind::SessionStart => Some(Event::SessionStart),
            _ => None,
        }
    }
    pub(crate) fn task_state(&self, id: u64) -> Option<TaskPhase> {
        use crate::settings::Event;
        match self.tab_hook_event(id)? {
            Event::Waiting => Some(TaskPhase::Waiting),
            Event::Running => Some(TaskPhase::Running),
            _ => None,
        }
    }
    pub(crate) fn task_summary(&self) -> (usize, Vec<(u64, u64)>) {
        let mut running = 0;
        let mut waiting = Vec::new();
        for t in &self.tabs {
            if !t.live() {
                continue;
            }
            match self.task_state(t.id) {
                Some(TaskPhase::Waiting) => waiting.push((t.project, t.id)),
                Some(TaskPhase::Running) => running += 1,
                None => {}
            }
        }
        (running, waiting)
    }
    pub(crate) fn linked_agent_count(&self, id: u64) -> usize {
        if let Some((Tool::Kimi | Tool::Grok, bridge)) = self.agents.channels.get(&id) {
            return bridge.task.children.len();
        }
        self.agents.panes.get(&id).map_or(0, |p| {
            p.items.iter().filter(|child| !p.ended(child)).count()
        })
    }
    fn receive_agent_event(&mut self, tab: u64, tool: Tool, event: Signal, cx: &mut Context<Self>) {
        if event
            .source
            .map_or(!matches!(tool, Tool::Claude | Tool::Codex), |source| {
                source != tool
            })
        {
            return;
        }
        use crate::settings::Event;
        let was_running = matches!(self.tab_hook_event(tab), Some(Event::Running));
        let Some((_, bridge)) = self.agents.channels.get_mut(&tab) else {
            return;
        };
        let (notice, rebind) = bridge.accept_managed(&event, self.agents.panes.get(&tab));
        let transcript = bridge.native_transcript
            && bridge
                .task
                .parent
                .as_ref()
                .is_none_or(|p| p == &event.parent);
        // Tool callbacks can leave a waiting phase without emitting a second toast.
        if let Some(change) = notice.or_else(|| {
            (!was_running && matches!(self.tab_hook_event(tab), Some(Event::Running)))
                .then_some(Event::Running)
        }) {
            self.plugins.record_agent_event(change);
        }
        if let Some(notice) = notice {
            self.receive_notice(tool, notice, Some(tab), cx);
        }
        let extra_live = super::extra_live(tool);
        if !transcript
            || (!matches!(tool, Tool::Claude | Tool::Codex) && !extra_live)
            || (!extra_live
                && !matches!(
                    event.kind,
                    Kind::SubagentStart
                        | Kind::SubagentStop
                        | Kind::SessionStart
                        | Kind::UserPromptSubmit
                ))
            || (extra_live
                && !matches!(
                    event.kind,
                    Kind::SessionStart
                        | Kind::UserPromptSubmit
                        | Kind::Stop
                        | Kind::StopFailure
                        | Kind::Interrupt
                ))
        {
            cx.notify();
            return;
        }
        let stop = event.kind == Kind::SubagentStop;
        let parent = event.parent;
        let Some(root) = self.agent_root(tab, tool) else {
            return;
        };
        let Some(project) = self
            .tab(tab)
            .and_then(|tab| self.prefs.project(tab.project))
        else {
            return;
        };
        if rebind || !self.agents.panes.contains_key(&tab) {
            // 单独到达的 Stop 不构成可见子代理，也不触发磁盘扫描。
            if stop {
                return;
            }
            let source = Source {
                tool,
                root,
                cwd: project.path.clone(),
                parent: parent.clone(),
                file: PathBuf::new(),
            };
            self.watch_agents(tab, source, false, cx);
        }
        let Some(pane) = self.agents.panes.get_mut(&tab) else {
            return;
        };
        // 其余事件只能更新当前主会话。
        if pane.source.parent != parent || pane.source.tool != tool {
            return;
        }
        let should_relink = event.kind == Kind::UserPromptSubmit
            || (extra_live
                && matches!(
                    event.kind,
                    Kind::SessionStart | Kind::Stop | Kind::StopFailure | Kind::Interrupt
                ));
        if should_relink {
            pane.relink();
        }
        if extra_live {
            if should_relink {
                self.sync_agent_owner();
            }
            self.refresh_linked_estimate();
            cx.notify();
            return;
        }
        if let Some(id) = event.agent {
            pane.signal(&id, stop);
            pane.schedule_close(
                Instant::now(),
                self.prefs.appearance.notifications.close_delay(),
            );
            pane.arm_close_timer(tab, cx);
            if let Some(role) = event.role
                && pane.roles.len() < 128
            {
                pane.roles.insert(id, role);
            }
        }
        if should_relink {
            self.sync_agent_owner();
        }
        cx.notify();
    }

    pub(crate) fn listen_for_agents(
        &mut self,
        tab: u64,
        tool: Tool,
        mut bridge: Bridge,
        cx: &mut Context<Self>,
    ) {
        let goals = bridge.goals.take().map(std::sync::Arc::new);
        let path = bridge.dir.path().to_owned();
        self.agents.channels.insert(tab, (tool, bridge));
        cx.spawn(async move |view, cx| {
            loop {
                let inbox = path.clone();
                let goals = goals.clone();
                let events = cx
                    .background_executor()
                    .spawn(async move {
                        let mut events = Bridge::drain(&inbox);
                        if let Some(store) = goals {
                            store.enrich(&mut events);
                        }
                        events
                    })
                    .await;
                let alive = view.update(cx, |ui, cx| {
                    if !ui.agents.channels.contains_key(&tab)
                        || ui.tab(tab).is_none_or(|t| !t.live() || t.tool != tool)
                    {
                        ui.agents.channels.remove(&tab);
                        return false;
                    }
                    for event in events {
                        ui.receive_agent_event(tab, tool, event, cx);
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const INVALID_PARENT: &str = "018f0012-abcdef12-4000-8181-0123456789ab";
    #[test]
    fn bridge_is_per_launch_and_discards_content() -> std::io::Result<()> {
        let first = Bridge::new()?;
        let second = Bridge::new()?;
        let key = first.key().unwrap();
        let path = inbox(&key).unwrap();
        assert_eq!(path, first.dir.path());
        assert!(inbox("../bad").is_none());
        let data = br#"{"session_id":"018f0012-aaaa-4000-8181-0123456789ab","hook_event_name":"SubagentStart","agent_id":"test-123","agent_type":"Explore","transcript_path":"D:\\secret","prompt":"private"}"#;
        let signal = Signal::decode(data).unwrap();
        assert!(!serde_json::to_string(&signal)?.contains("private"));
        send(&path, &signal)?;
        assert!(Bridge::drain(second.dir.path()).is_empty());
        let events = Bridge::drain(first.dir.path());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].agent.as_deref(), Some("test-123"));
        assert_eq!(events[0].role.as_deref(), Some("Explore"));
        assert!(!safe_role("untrusted/path"));
        assert!(Bridge::drain(first.dir.path()).is_empty());
        drop(first);
        assert!(inbox(&key).is_none());
        Ok(())
    }
    #[test]
    fn task_hooks_follow_one_parent_and_drop_payloads() {
        let signal = |kind: &str, id: &str| {
            Signal::decode(
                serde_json::json!({"hook_event_name":kind,"session_id":id,"prompt":"private"})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap()
        };
        let mut task = Task::default();
        let id = "018f0012-aaaa-4000-8181-0123456789ab";
        task.transition(&signal("UserPromptSubmit", id));
        task.transition(&signal(
            "PermissionRequest",
            "018f0012-bbbb-4000-8181-0123456789ab",
        ));
        assert_eq!(task.phase, Some(Kind::UserPromptSubmit));
        let wait = signal("PermissionRequest", id);
        assert!(!serde_json::to_string(&wait).unwrap().contains("private"));
        assert!(matches!(
            task.transition(&wait),
            Some(crate::settings::Event::Waiting)
        ));
        assert!(task.transition(&wait).is_none());
        task.transition(&signal("PostToolUse", id));
        assert!(matches!(
            task.transition(&signal("Stop", id)),
            Some(crate::settings::Event::Finished)
        ));
    }
    #[test]
    fn claude_agent_tool_fallback_pairs_only_matching_callbacks() {
        let parse = |name: &str, tool: &str, callback: Option<&str>| {
            let input = serde_json::json!({"hook_event_name":name,"session_id":"018f0012-aaaa-4000-8181-0123456789ab","tool_name":tool,"tool_use_id":"tool-01","tool_input":{"prompt":"private"}});
            Signal::primary_callback(Some(Tool::Claude), input.to_string().as_bytes(), callback)
        };
        for (name, callback, kind) in [
            ("PreToolUse", "AgentToolStart", Kind::SubagentStart),
            ("PostToolUse", "AgentToolStop", Kind::SubagentStop),
        ] {
            for tool in ["Task", "Agent"] {
                for arg in [None, Some(callback)] {
                    let event = parse(name, tool, arg).unwrap();
                    assert_eq!(event.kind, kind);
                    assert_eq!(event.agent.as_deref(), Some("tool-01"));
                    assert!(!serde_json::to_string(&event).unwrap().contains("private"));
                }
            }
            assert!(parse(name, "Read", Some(callback)).is_err());
        }
        assert_eq!(
            parse("PreToolUse", "Agent", Some("ToolStart"))
                .unwrap()
                .kind,
            Kind::PreToolUse
        );
        assert!(parse("PostToolUse", "Task", Some("AgentToolStart")).is_err());
        assert_eq!(
            parse("PreToolUse", "AskUserQuestion", Some("Notification"))
                .unwrap()
                .kind,
            Kind::Question
        );
        assert_eq!(
            parse("Notification", "", Some("Notification"))
                .unwrap()
                .kind,
            Kind::Notification
        );
    }

    #[test]
    fn adapter_events_do_not_forward_content() {
        let id = "018f0012-aaaa-4000-8181-0123456789ab";
        for (source, start, key) in [
            (Tool::Pi, "UserPromptSubmit", "sessionId"),
            (Tool::Kimi, "TurnStarted", "session_id"),
            (Tool::Grok, "UserPromptSubmit", "session_id"),
            (Tool::Agy, "PreInvocation", "conversationId"),
            (Tool::OpenCode, "UserPromptSubmit", "sessionId"),
        ] {
            let sid = if source == Tool::OpenCode {
                "ses_abc123"
            } else {
                id
            };
            let data = serde_json::to_vec(&serde_json::json!({(key):sid,"prompt":"do-not-forward","fullyIdle":true,"terminationReason":"NO_TOOL_CALL"}))
                .unwrap();
            let mut task = Task::default();
            let event = adapt(source, start, &data).unwrap();
            assert!(
                !serde_json::to_string(&event)
                    .unwrap()
                    .contains("do-not-forward")
            );
            task.transition(&event);
            assert!(matches!(
                task.transition(&adapt(source, "Stop", &data).unwrap()),
                Some(crate::settings::Event::Finished)
            ));
            assert!(adapt(source, "PreToolUse", &data).is_err());
        }
    }

    #[test]
    fn primary_events_distinguish_local_commands_questions_and_failures() {
        use crate::settings::Event;
        let read = |tool, kind: &str, name: &str, prompt: &str, mode: &str| {
            let raw = serde_json::json!({
                "session_id":"018f0012-aaaa-4000-8181-0123456789ab",
                "hook_event_name":kind,"tool_name":name,"prompt":prompt,"permission_mode":mode
            });
            Signal::primary(Some(tool), raw.to_string().as_bytes())
        };
        assert!(read(Tool::Codex, "UserPromptSubmit", "", " /diff ", "").is_none());
        assert!(read(Tool::Claude, "UserPromptSubmit", "", "/compact", "").is_some());
        assert!(read(Tool::Codex, "PermissionRequest", "", "", "dontAsk").is_none());
        let mut task = Task::default();
        for name in ["request_user_input_async", "request_user_input"] {
            let question = read(Tool::Codex, "PreToolUse", name, "not exported", "").unwrap();
            assert!(
                !serde_json::to_string(&question)
                    .unwrap()
                    .contains("exported")
            );
            assert!(matches!(task.transition(&question), Some(Event::Question)));
            assert!(task.transition(&question).is_none());
            task.transition(&read(Tool::Codex, "PostToolUse", name, "", "").unwrap());
        }
        for (name, kind) in [
            ("AskUserQuestion", Kind::Question),
            ("", Kind::Notification),
        ] {
            let notice = read(Tool::Claude, "Notification", name, "", "").unwrap();
            assert_eq!(notice.kind, kind);
            assert!(matches!(
                task.transition(&notice),
                Some(Event::Question | Event::Reminder)
            ));
            assert!(
                task.transition(&read(Tool::Claude, "PreToolUse", "edit", "", "").unwrap())
                    .is_none()
            );
            assert_eq!(task.phase, Some(kind));
        }
        assert!(matches!(
            task.transition(&read(Tool::Claude, "StopFailure", "", "", "").unwrap()),
            Some(Event::Failure)
        ));
        assert!(
            task.transition(&read(Tool::Claude, "PostToolUse", "edit", "", "").unwrap())
                .is_none()
        );
        assert_eq!(task.phase, Some(Kind::StopFailure));
    }

    #[test]
    fn adapter_lifecycles_are_scoped_and_distinguish_failure_from_stop() {
        use crate::settings::Event;
        let kimi = br#"{"session_id":"01KIMISESSIONID0000000001","agent_id":"sub-1"}"#;
        let mut task = Task::default();
        for name in [
            "TurnStarted",
            "PermissionRequest",
            "PermissionResult",
            "SubagentStart",
        ] {
            task.transition(&adapt(Tool::Kimi, name, kimi).unwrap());
        }
        assert_eq!(task.children.len(), 1);
        assert!(matches!(
            task.transition(&adapt(Tool::Kimi, "StopFailure", kimi).unwrap()),
            Some(Event::Failure)
        ));
        assert!(task.children.is_empty());
        let grok = br#"{"sessionId":"001","hookEventName":"PreToolUse"}"#;
        assert!(matches!(
            adapt(
                Tool::Grok,
                "PermissionRequest",
                br#"{"sessionId":"001","permissionMode":"bypassPermissions"}"#
            ),
            Err(Outcome::Filtered)
        ));
        assert_eq!(
            adapt(Tool::Grok, "PermissionRequest", grok).unwrap().kind,
            Kind::PermissionRequest
        );
        assert!(adapt(Tool::Grok, "Stop", grok).is_err());
        let mut agy = serde_json::json!({"conversationId":"018f0012-aaaa-4000-8181-0123456789ab","fullyIdle":true});
        assert!(adapt(Tool::Agy, "Stop", agy.to_string().as_bytes()).is_err());
        for (reason, expected) in [
            ("ERROR", Kind::StopFailure),
            ("USER_CANCELED", Kind::Interrupt),
            ("NO_TOOL_CALL", Kind::Stop),
        ] {
            agy["terminationReason"] = reason.into();
            assert_eq!(
                adapt(Tool::Agy, "Stop", agy.to_string().as_bytes())
                    .unwrap()
                    .kind,
                expected
            );
        }
        agy["transcriptPath"] = "/another/project/transcript.jsonl".into();
        assert!(adapt(Tool::Agy, "Stop", agy.to_string().as_bytes()).is_err());
    }

    #[test]
    fn installing_only_stop_still_receives_later_turns() {
        let mut task = Task::default();
        let mut e = adapt(
            Tool::Kimi,
            "Stop",
            br#"{"session_id":"01KIMISESSIONID0000000001"}"#,
        )
        .unwrap();
        assert!(matches!(
            task.transition(&e),
            Some(crate::settings::Event::Finished)
        ));
        assert!(task.transition(&e).is_none());
        e.sent += 3_000_000;
        assert!(matches!(
            task.transition(&e),
            Some(crate::settings::Event::Finished)
        ));
    }
    #[test]
    fn codex_accepts_large_tool_output_without_forwarding_it() {
        let payload = serde_json::json!({
            "tool_response": "private".repeat(100_000),
            "hook_event_name":"PostToolUse",
            "session_id":"018f0012-aaaa-4000-8181-0123456789ab"
        });
        let bytes = serde_json::to_vec(&payload).unwrap();
        let signal = Signal::primary_callback(Some(Tool::Codex), &bytes, None).unwrap();
        assert!(matches!(signal.kind, Kind::PostToolUse));
        assert!(serde_json::to_vec(&signal).unwrap().len() < 512);
        assert!(matches!(
            Signal::primary_callback(Some(Tool::Claude), &bytes, None),
            Err(Outcome::TooLarge)
        ));
    }

    #[test]
    fn rejects_unknown_and_inherited_hooks() {
        for (event, id, agent) in [
            ("Stop", "018f0012-aaaa-4000-8181-0123456789ab", "child"),
            (
                "SessionStart",
                "018f0012-aaaa-4000-8181-0123456789ab",
                "child",
            ),
            ("SubagentStop", INVALID_PARENT, "child"),
            (
                "SubagentStart",
                "018f0012-aaaa-4000-8181-0123456789ab",
                "../bad",
            ),
        ] {
            let json =
                serde_json::json!({"hook_event_name":event,"session_id":id,"agent_id":agent});
            assert!(Signal::decode(json.to_string().as_bytes()).is_none());
        }
    }

    #[test]
    fn antigravity_rebinds_on_idle_prompt_or_unlocated_start_but_rejects_running_child() {
        let mut bridge = Bridge::new().unwrap();
        let make = |kind, id: &str, sent| Signal {
            goal: None,
            source: Some(Tool::Agy),
            kind,
            switched: false,
            sent,
            parent: id.into(),
            agent: None,
            role: None,
        };
        let pane_for = |id: &str, file: PathBuf| {
            crate::subagents::Pane::new(
                crate::subagents::Source {
                    tool: Tool::Agy,
                    root: PathBuf::from("C:/agy"),
                    cwd: PathBuf::from("C:/work"),
                    parent: id.into(),
                    file,
                },
                false,
            )
        };
        let first = "018f0012-aaaa-4000-8181-0123456789a1";
        let second = "018f0012-aaaa-4000-8181-0123456789a2";
        let subagent = "018f0012-aaaa-4000-8181-0123456789a3";
        let resumed = "018f0012-aaaa-4000-8181-0123456789a4";
        let switched = "018f0012-aaaa-4000-8181-0123456789a5";

        // 1. 初始 SessionStart 尚未落盘，用户在终端内切换对话发首条消息时允许换绑。
        let (notice, rebind) = bridge.accept_managed(&make(Kind::SessionStart, first, 10), None);
        assert!(matches!(notice, Some(crate::settings::Event::SessionStart)));
        assert!(!rebind);
        let unlocated = pane_for(first, PathBuf::new());
        let (notice, rebind) =
            bridge.accept_managed(&make(Kind::UserPromptSubmit, second, 20), Some(&unlocated));
        assert!(matches!(notice, Some(crate::settings::Event::Running)));
        assert!(rebind);

        // 2. 主会话已落盘且正在运行中，子代理触发的不同 conversationId 不得抢占主会话。
        let active = pane_for(second, PathBuf::from("C:/agy/transcript.jsonl"));
        let (notice, rebind) =
            bridge.accept_managed(&make(Kind::UserPromptSubmit, subagent, 30), Some(&active));
        assert!(notice.is_none());
        assert!(!rebind);
        assert_eq!(bridge.task.parent.as_deref(), Some(second));

        // 3. 主会话 Stop 空闲后再切到另一会话并提问，允许换绑。
        let (notice, rebind) = bridge.accept_managed(&make(Kind::Stop, second, 40), Some(&active));
        assert!(matches!(notice, Some(crate::settings::Event::Finished)));
        assert!(!rebind);
        let (notice, rebind) =
            bridge.accept_managed(&make(Kind::UserPromptSubmit, resumed, 50), Some(&active));
        assert!(matches!(notice, Some(crate::settings::Event::Running)));
        assert!(rebind);
        assert_eq!(bridge.task.parent.as_deref(), Some(resumed));

        // 4. 重开恢复后的标签（pane 已有旧会话、task 为空）收到新会话提问也能换绑。
        let mut fresh = Bridge::new().unwrap();
        let restored = pane_for(resumed, PathBuf::from("C:/agy/transcript.jsonl"));
        let (notice, rebind) =
            fresh.accept_managed(&make(Kind::UserPromptSubmit, switched, 60), Some(&restored));
        assert!(matches!(notice, Some(crate::settings::Event::Running)));
        assert!(rebind);
        assert_eq!(fresh.task.parent.as_deref(), Some(switched));
    }
}
