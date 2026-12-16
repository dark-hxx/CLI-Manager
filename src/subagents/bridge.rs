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
    time::{Duration, SystemTime},
};

pub(crate) const KEY: &str = "FARDOCK_AGENT_CHANNEL";
const PREFIX: &str = "fardock-agent-";
const MAX_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Copy, Clone)]
enum Kind {
    SessionStart,
    SubagentStart,
    SubagentStop,
    UserPromptSubmit,
    PermissionRequest,
    PostToolUse,
    Stop,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(alias = "hookEventName", alias = "event")]
    hook_event_name: Kind,
    #[serde(alias = "sessionId", alias = "thread_id")]
    session_id: String,
    #[serde(default, alias = "agentId")]
    agent_id: Option<String>,
    #[serde(default, alias = "agentType")]
    agent_type: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Signal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Tool>,
    kind: Kind,
    sent: u64,
    parent: String,
    agent: Option<String>,
    role: Option<String>,
}

fn safe_role(name: &str) -> bool {
    name.len() <= 48 && valid_child(name)
}

impl Signal {
    fn valid(&self) -> bool {
        crate::session_history::valid_id(&self.parent)
            && self.role.as_deref().is_none_or(safe_role)
            && match self.kind {
                Kind::SubagentStart | Kind::SubagentStop => {
                    self.agent.as_deref().is_some_and(valid_child)
                }
                _ => self.agent.is_none() && self.role.is_none(),
            }
    }

    fn decode(input: &[u8]) -> Option<Self> {
        if input.len() > MAX_BYTES {
            return None;
        }
        let raw: Payload =
            serde_json::from_slice(input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input)).ok()?;
        let signal = Self {
            source: None,
            kind: raw.hook_event_name,
            sent: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_micros()
                .try_into()
                .ok()?,
            parent: raw.session_id,
            agent: raw.agent_id,
            role: raw.agent_type.filter(|s| safe_role(s)),
        };
        signal.valid().then_some(signal)
    }
}

#[derive(Default)]
struct Task {
    parent: Option<String>,
    phase: Option<Kind>,
}
impl Task {
    fn transition(&mut self, event: &Signal) -> Option<crate::settings::Event> {
        use crate::settings::Event;
        if !matches!(
            event.kind,
            Kind::SessionStart
                | Kind::UserPromptSubmit
                | Kind::PermissionRequest
                | Kind::PostToolUse
                | Kind::Stop
        ) {
            return None;
        }
        if self.parent.is_none()
            && matches!(event.kind, Kind::SessionStart | Kind::UserPromptSubmit)
        {
            self.parent = Some(event.parent.clone());
        }
        if self.parent.as_ref() != Some(&event.parent) {
            return None;
        }
        let prev = self.phase;
        self.phase = Some(event.kind);
        match event.kind {
            Kind::PermissionRequest if prev != self.phase => Some(Event::Waiting),
            Kind::Stop if prev != self.phase => Some(Event::Finished),
            _ => None,
        }
    }
}

pub(crate) struct Bridge {
    dir: tempfile::TempDir,
    task: Task,
    pub(super) started: SystemTime,
}

impl Bridge {
    pub(crate) fn new() -> std::io::Result<Self> {
        tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(24)
            .tempdir()
            .map(|dir| Self {
                dir,
                task: Task::default(),
                started: SystemTime::now(),
            })
    }

    pub(crate) fn key(&self) -> Option<String> {
        Some(self.dir.path().file_name()?.to_str()?.to_owned())
    }

    fn drain(path: &Path) -> Vec<Signal> {
        let Ok(files) = fs::read_dir(path) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for entry in files.take(64).flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "event")
                || !crate::extensions::local_drive_metadata(&path)
                    .is_some_and(|m| m.is_file() && m.len() < 512)
            {
                continue;
            }
            if let Ok(file) = fs::File::open(&path)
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
    let suffix = key.strip_prefix(PREFIX)?;
    if suffix.len() != 24 || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let path = std::env::temp_dir().join(key);
    crate::extensions::local_drive_metadata(&path)
        .filter(|m| m.is_dir())
        .map(|_| path)
}

fn send(path: &Path, event: Signal) -> std::io::Result<()> {
    if fs::read_dir(path)?.take(128).count() >= 128 {
        return Ok(());
    }
    let mut output = tempfile::NamedTempFile::new_in(path)?;
    serde_json::to_writer(&mut output, &event)?;
    output.flush()?;
    let final_path = output.path().with_extension("event");
    output.persist_noclobber(final_path)?;
    Ok(())
}

// CLI 在非 FarDock 终端也可能执行已配置的 Hook。没有本次启动标识时立即静默返回。
pub(crate) fn handle() {
    let args: Vec<_> = std::env::args_os().skip(2).collect();
    let adapter = args.first().and_then(|s| s.to_str());
    let event = args.get(1).and_then(|s| s.to_str());
    if adapter == Some("agy") {
        let response = if event == Some("Stop") {
            r#"{"decision":"stop"}"#
        } else {
            "{}"
        };
        let _ = writeln!(std::io::stdout(), "{response}");
    }
    let Some(path) = std::env::var(KEY).ok().and_then(|key| inbox(&key)) else {
        return;
    };
    let mut data = Vec::new();
    if std::io::stdin()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut data)
        .is_ok()
        && let Some(signal) = match (adapter, event) {
            (Some(source), Some(name)) => adapt(source, name, &data),
            (None, None) => Signal::decode(&data),
            _ => None,
        }
    {
        let _ = send(&path, signal);
    }
}

fn adapt(source: &str, name: &str, bytes: &[u8]) -> Option<Signal> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let input: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let kind = match (source, name) {
        ("agy", "PreInvocation") | ("kimi", "TurnStarted") => Kind::UserPromptSubmit,
        ("kimi", "PermissionResult") => Kind::PostToolUse,
        ("kimi", "StopFailure" | "Interrupt") => Kind::Stop,
        ("grok" | "pi", "UserPromptSubmit") => Kind::UserPromptSubmit,
        ("grok", "PostToolUse") => Kind::PostToolUse,
        ("grok" | "kimi", "PermissionRequest") => Kind::PermissionRequest,
        ("grok" | "pi" | "agy" | "kimi", "SessionStart") => Kind::SessionStart,
        ("grok" | "pi" | "agy" | "kimi", "Stop") => Kind::Stop,
        _ => return None,
    };
    if input
        .get("hookEventName")
        .or_else(|| input.get("hook_event_name"))
        .and_then(|v| v.as_str())
        .is_some_and(|event| event != name)
    {
        return None;
    }
    if source == "agy" && name == "Stop" && input["fullyIdle"] == false {
        return None;
    }
    let id = if source == "agy" {
        input.get("conversationId")
    } else {
        input.get("sessionId").or_else(|| input.get("session_id"))
    }?
    .as_str()?;
    if !crate::session_history::valid_id(id) {
        return None;
    }
    let data =
        serde_json::to_vec(&serde_json::json!({"hook_event_name":kind,"session_id":id})).ok()?;
    let mut signal = Signal::decode(&data)?;
    signal.source = Some(
        crate::settings::native::EXTRA
            .into_iter()
            .find(|tool| tool.command() == source)?,
    );
    Some(signal)
}

pub(super) fn hook_config(executable: &Path, tasks: bool) -> Option<String> {
    let path = executable.to_str()?;
    if !executable.is_absolute()
        || !crate::terminal::safe_argument(path)
        || path.contains(['$', '\u{60}'])
    {
        return None;
    }
    let exe = path.replace('\'', "''");
    let command = format!(
        "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '{exe}' --subagent-hook\""
    );
    let mut hooks = serde_json::Map::new();
    let events: &[&str] = if tasks {
        &[
            "UserPromptSubmit",
            "PermissionRequest",
            "PostToolUse",
            "Stop",
        ]
    } else {
        &["SessionStart", "SubagentStart", "SubagentStop"]
    };
    for &event in events {
        hooks.insert(
            event.into(),
            serde_json::json!([{"hooks":[{"type":"command","command":command,"timeout":5}]}]),
        );
    }
    serde_json::to_string_pretty(&serde_json::json!({"hooks":hooks})).ok()
}

impl Workspace {
    fn choose_native_hook_dir(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.picking || !self.provider_writable(cx) {
            return;
        }
        self.picking = true;
        let folder = if tool == Tool::Claude {
            ".claude"
        } else {
            ".codex"
        };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                format!(
                    "{} {folder}",
                    self.t("选择并采用 Home 和历史来源", "Use Home and history from")
                )
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let selected = picker.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                let Ok(Ok(Some(paths))) = selected else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let Some(home) = path
                    .parent()
                    .filter(|h| crate::model::cli_home::valid_parent(h))
                else {
                    return;
                };
                let Some(root) = crate::model::cli_home::history_dir(tool, Some(home)) else {
                    return;
                };
                if !path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(folder))
                    || !crate::model::cli_home::readable(&root)
                {
                    ui.show(
                        ui.t(
                            "请选择包含历史目录的本机 .claude 或 .codex",
                            "Choose the local .claude or .codex folder containing history",
                        ),
                        cx,
                    );
                    return;
                }
                if !ui.provider_writable(cx) {
                    return;
                }
                ui.agents.forget_source(tool);
                ui.prefs
                    .session_sources
                    .set_home(tool, Some(home.to_owned()));
                ui.prefs.session_sources.set(tool, Some(root));
                ui.save();
                ui.refresh_hook_status(cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn agent_hook_options(&self, p: Theme, cx: &Context<Self>) -> Div {
        let n = self.prefs.appearance.notifications;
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
                    .child(p.badge(format!("{count} / 6 {}", self.t("已启用", "enabled"))))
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
        let n = self.prefs.appearance.notifications;
        let i = usize::from(tool == Tool::Codex);
        let refreshing = self.agents.checking || self.agents.setup_busy;

        let root = self.prefs.session_sources.get(tool);
        let native = root.is_some_and(|root| {
            crate::session_history::native_source(tool, root, self.prefs.session_sources.home(tool))
        });
        let checked = self.agents.bridge_checks[i];
        let installed = checked.iter().filter(|v| **v == Some(Ok(true))).count();
        let status = if !native {
            self.t("未选原生目录", "Choose native folder").to_owned()
        } else if refreshing {
            self.t("检查中…", "Checking…").to_owned()
        } else if checked.contains(&Some(Err(()))) {
            self.t("检查异常", "Check failed").to_owned()
        } else {
            format!("{installed} / 2 {}", self.t("已配置", "configured"))
        };
        let open = n.bridge_open[i];
        let title = match tool {
            Tool::Claude => self.t("Claude Code Hook 桥接", "Claude Code Hook Bridge"),
            _ => self.t("Codex CLI Hook 桥接", "Codex CLI Hook Bridge"),
        };
        let subtitle = self.t(
            "接收新会话的运行、待审批、完成及子代理事件。",
            "Receive task and subagent events in new sessions.",
        );
        let switch_hint = self.t(
            "只影响新会话的事件接收，不写入或删除配置",
            "New sessions only. Does not install or remove hooks.",
        );
        let header = row()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .child(
                row()
                    .id(("hook-bridge", i))
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.))
                    .cursor_pointer()
                    .child(crate::editor::tool_icon(tool, p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                text(title, 13., p.text)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(text(subtitle, 12., p.muted).truncate()),
                    )
                    .child(p.badge(status))
                    .child(icon(
                        if open { "M6 15l6-6 6 6" } else { DOWN },
                        15.,
                        p.muted,
                    ))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.provider_writable(cx) {
                            ui.prefs.appearance.notifications.bridge_open[i] = !open;
                            ui.save();
                            cx.notify();
                        }
                    })),
            )
            .child(
                self.switch_view(("enable-bridge", i), n.bridges[i], p)
                    .tooltip(p.tip(switch_hint))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.provider_writable(cx) {
                            ui.prefs.appearance.notifications.bridges[i] ^= true;
                            ui.save();
                            cx.notify();
                        }
                    })),
            );
        let card = col()
            .flex_none()
            .rounded(px(10.))
            .border_1()
            .border_color(gpui::rgb(p.line))
            .bg(gpui::rgb(p.panel))
            .child(header);
        if !open {
            return card;
        }
        let config = if tool == Tool::Claude {
            "settings.json"
        } else {
            "hooks.json"
        };
        let path = root
            .and_then(Path::parent)
            .filter(|_| native)
            .map(|dir| dir.join(config).display().to_string())
            .unwrap_or_else(|| {
                self.t(
                    "请在历史会话中选择原生来源",
                    "Choose a native session source",
                )
                .to_owned()
            });
        let path_row = row()
            .gap(px(8.))
            .child(
                text(&path, 12., p.sub)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id(("hook-config-path", i))
                    .tooltip(p.tip(path.clone())),
            )
            .child(
                p.button(
                    ("bridge-dir", i),
                    self.t("采用目录和历史", "Use Home & history"),
                )
                .on_click(cx.listener(move |ui, _, _, cx| ui.choose_native_hook_dir(tool, cx))),
            )
            .child(
                p.button(("hook-source", i), self.t("选择来源", "Sources"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_history_sources(cx))),
            );
        let note=self.t(
            "检查结果只代表文件配置，确认后才写入。请在 CLI 中核对版本、启用与信任，再重开会话。",
            "Configuration only. Confirm to write, then verify CLI support, enablement and trust before relaunching.",
        );
        card.child(
            col()
                .border_t_1()
                .border_color(gpui::rgb(p.line))
                .p(px(15.))
                .gap(px(10.))
                .child(path_row)
                .children(
                    [true, false]
                        .into_iter()
                        .map(|tasks| self.hook_module(tool, tasks, native && !refreshing, p, cx)),
                )
                .child(text(note, 12., p.muted).line_height(px(18.))),
        )
    }

    fn hook_module(
        &self,
        tool: Tool,
        tasks: bool,
        enabled: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let i = usize::from(tool == Tool::Codex);
        let checked = self.agents.bridge_checks[i];
        let id = i * 2 + usize::from(tasks);
        let title = if tasks {
            self.t("任务状态", "Task status")
        } else {
            self.t("子代理", "Subagents")
        };
        let description = if tasks {
            "UserPromptSubmit · PermissionRequest · PostToolUse · Stop"
        } else {
            "SessionStart · SubagentStart · SubagentStop"
        };
        let action = match checked[usize::from(tasks)] {
            Some(Ok(true)) => self.t("检查移除", "Review removal"),
            Some(Ok(false)) => self.t("检查安装", "Review install"),
            _ => self.t("检查配置", "Check setup"),
        };
        row()
            .gap(px(8.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(text(title, 13., p.text))
                    .child(
                        text(description, 12., p.muted)
                            .truncate()
                            .id(("event-list", id))
                            .tooltip(p.tip(description)),
                    ),
            )
            .child(
                p.icon_button(("copy-hook-config", id), COPY)
                    .tooltip(p.tip(self.t("复制 Hook 片段", "Copy hook snippet")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(config) = std::env::current_exe()
                            .ok()
                            .and_then(|path| hook_config(&path, tasks))
                        {
                            cx.write_to_clipboard(ClipboardItem::new_string(config));
                            ui.show(
                                ui.t(
                                    "已复制，请合并，勿覆盖已有配置",
                                    "Copied. Merge with existing hooks.",
                                ),
                                cx,
                            );
                        } else {
                            ui.show(
                                ui.t("当前程序路径不支持生成命令", "Unsupported executable path"),
                                cx,
                            );
                        }
                    })),
            )
            .child(
                p.button(("review-hooks", id), action)
                    .when(!enabled, |b| b.opacity(0.4).cursor_default())
                    .when(enabled, |b| {
                        b.on_click(
                            cx.listener(move |ui, _, _, cx| ui.review_agent_hooks(tool, tasks, cx)),
                        )
                    }),
            )
    }

    pub(crate) fn task_state(&self, id: u64) -> Option<&'static str> {
        let (_, bridge) = self.agents.channels.get(&id)?;
        match bridge.task.phase {
            Some(Kind::PermissionRequest) => Some(self.t("等待确认", "Waiting")),
            Some(Kind::UserPromptSubmit | Kind::PostToolUse) => Some(self.t("运行中", "Running")),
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
            let Some((_, bridge)) = self.agents.channels.get(&t.id) else {
                continue;
            };
            match bridge.task.phase {
                Some(Kind::PermissionRequest) => waiting.push((t.project, t.id)),
                Some(Kind::UserPromptSubmit | Kind::PostToolUse) => running += 1,
                _ => {}
            }
        }
        (running, waiting)
    }
    pub(crate) fn linked_agent_count(&self, id: u64) -> usize {
        self.agents.panes.get(&id).map_or(0, |p| {
            p.items.iter().filter(|child| !p.ended(child)).count()
        })
    }
    fn receive_agent_event(&mut self, tab: u64, tool: Tool, event: Signal, cx: &mut Context<Self>) {
        if event.source
            != crate::settings::native::EXTRA
                .contains(&tool)
                .then_some(tool)
        {
            return;
        }
        if let Some((_, bridge)) = self.agents.channels.get_mut(&tab)
            && let Some(notice) = bridge.task.transition(&event)
        {
            self.hook_event(tool, notice, cx);
        }
        if !matches!(tool, Tool::Claude | Tool::Codex)
            || !matches!(
                event.kind,
                Kind::SubagentStart | Kind::SubagentStop | Kind::SessionStart
            )
        {
            cx.notify();
            return;
        }
        let stop = event.kind == Kind::SubagentStop;
        let parent = event.parent;
        let Some(root) = self.prefs.session_sources.get(tool) else {
            return;
        };
        let Some(project) = self
            .tab(tab)
            .and_then(|tab| self.prefs.project(tab.project))
        else {
            return;
        };
        if !self.agents.panes.contains_key(&tab) {
            // 单独到达的 Stop 不构成可见子代理，也不触发磁盘扫描。
            if stop {
                return;
            }
            let source = Source {
                tool,
                root: root.to_owned(),
                cwd: project.path.clone(),
                parent: parent.clone(),
                file: PathBuf::new(),
            };
            self.watch_agents(tab, source, false, cx);
        }
        let Some(pane) = self.agents.panes.get_mut(&tab) else {
            return;
        };
        // 主线程不接受继承了环境的子线程把自己重新绑定成父线程。
        if pane.source.parent != parent || pane.source.tool != tool {
            return;
        }
        if let Some(id) = event.agent {
            pane.signal(&id, stop);
            if let Some(role) = event.role
                && pane.roles.len() < 128
            {
                pane.roles.insert(id, role);
            }
        }
        cx.notify();
    }

    pub(crate) fn listen_for_agents(
        &mut self,
        tab: u64,
        tool: Tool,
        bridge: Bridge,
        cx: &mut Context<Self>,
    ) {
        let path = bridge.dir.path().to_owned();
        self.agents.channels.insert(tab, (tool, bridge));
        cx.spawn(async move |view, cx| {
            loop {
                let inbox = path.clone();
                let events = cx
                    .background_executor()
                    .spawn(async move { Bridge::drain(&inbox) })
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
        send(&path, signal)?;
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
    fn adapter_events_do_not_forward_content() {
        let id = "018f0012-aaaa-4000-8181-0123456789ab";
        for (source, start, key) in [
            ("pi", "UserPromptSubmit", "sessionId"),
            ("kimi", "TurnStarted", "session_id"),
            ("grok", "UserPromptSubmit", "session_id"),
            ("agy", "PreInvocation", "conversationId"),
        ] {
            let data = serde_json::to_vec(&serde_json::json!({(key):id,"prompt":"do-not-forward"}))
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
            assert!(adapt(source, "PreToolUse", &data).is_none());
        }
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
}
