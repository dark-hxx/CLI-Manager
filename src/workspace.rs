#[cfg(windows)]
pub(crate) mod explorer;
mod reopen;
mod restore;
mod tasks;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::{
    model::{self, Language, Panel, Project, Settings, Tool},
    settings::Event,
    surface::Geometry,
    terminal::Session,
};
use alacritty_terminal::{grid::Scroll, term::TermMode};
use gpui::{
    AppContext, Bounds, ClipboardItem, Context, FocusHandle, PathPromptOptions, Pixels,
    ScrollHandle, Window,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Desk,
    Sessions,
    Settings,
}

pub enum Confirm {
    ArchiveSessions {
        targets: Vec<u64>,
        count: usize,
        body: String,
    },
    Trash(crate::files::Selection),
    ReplaceFiles(Box<crate::files::Replacements>),
    CloseDocuments(crate::files::CloseDocuments),
    Quit,
    Reopen,
    LegacyImport(PathBuf),
    LegacyImportChooseDirectory,
    DiscardTask(u64),
    TerminatePlugin(u64),
    TerminateRemoteSession {
        plugin_id: String,
        host_id: String,
        session_id: String,
        label: String,
    },
    RemoveRemoteProject {
        plugin_id: String,
        host_id: String,
        project_id: String,
        label: String,
    },
    RemoveRemoteFolder {
        plugin_id: String,
        host_id: String,
        path: Vec<String>,
    },
    Remove(u64),
    RemoveProvider(u64),
    RemoveFolder(u64),
    StopFolder(u64, Vec<u64>),
    NativeHooks(Box<crate::settings::native::Review>),
    AgentHooks(Box<crate::subagents::setup::Plan>),
    ProviderDefault(Tool, Option<u64>),
}

pub enum Process {
    Starting,
    Failed(String),
    Open(Box<Session>),
}

pub struct Tab {
    pub id: u64,
    pub(crate) parked: bool,
    pub(crate) run_startup: bool,
    source: Option<crate::subagents::Source>,
    signature: Vec<u8>,
    pub shell_label: String,
    pub title: Option<String>,
    pub(crate) auto_title: Option<String>,
    pub(crate) auto_title_session: Option<String>,
    pub project: u64,
    pub provider: Option<String>,
    pub tool: Tool,
    pub(crate) resumed: bool,
    pub process: Process,
    pub geometry: Option<Geometry>,
    pub unread: bool,
    pub(crate) paste: crate::input::PendingPaste,
    pub(crate) preview: crate::terminal_view::Preview,
    pub(crate) chat: crate::conversation::Chat,
    pub(crate) remote: Option<crate::remote::RemoteTabMeta>,
}
impl Tab {
    pub(crate) fn is_plugin(&self) -> bool {
        self.session().is_some_and(Session::is_plugin) || self.remote.is_some()
    }

    pub(crate) fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub(crate) fn source(&self) -> Option<&crate::subagents::Source> {
        self.source.as_ref()
    }

    pub fn live(&self) -> bool {
        match &self.process {
            Process::Starting => true,
            Process::Open(s) => !s.done(),
            Process::Failed(_) => false,
        }
    }
    pub fn session(&self) -> Option<&Session> {
        if let Process::Open(s) = &self.process {
            Some(s)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriteKind {
    Save,
    Restore,
    Import,
}

enum PendingWrite {
    Restore(Settings),
    Import(Settings, crate::legacy_import::Summary),
}

// 一个写线程按序保存最新快照，不让频繁的字号调整或延迟写入覆盖新配置。
struct Writer {
    queue: async_channel::Sender<(u64, Settings, WriteKind)>,
    revision: u64,
    completed: u64,
    pending: Option<PendingWrite>,
    provider_notice: Option<(u64, String)>,
    thread: Option<std::thread::JoinHandle<()>>,
    _lock: std::fs::File,
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.queue.close();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}
impl Writer {
    fn new(file: PathBuf, lock: std::fs::File, cx: &mut Context<Workspace>) -> Self {
        let (queue, reader) = async_channel::bounded::<(u64, Settings, WriteKind)>(1);
        let (errors, results) = async_channel::bounded(1);
        let thread = std::thread::spawn(move || {
            while let Ok((revision, snapshot, kind)) = reader.recv_blocking() {
                let res = match kind {
                    WriteKind::Save => snapshot.save(&file),
                    WriteKind::Restore => snapshot.restore_over(&file),
                    WriteKind::Import => snapshot.import_over(&file),
                }
                .err()
                .map(|e| e.to_string());
                let _ = errors.force_send((revision, res));
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok((revision, result)) = results.recv().await {
                if this
                    .update(cx, |ui, cx| {
                        if let Some(writer) = &mut ui.writer {
                            writer.completed = revision;
                            if let Some(pending) = writer.pending.take() {
                                match pending {
                                    PendingWrite::Restore(replacement) => {
                                        ui.finish_restore(replacement, result.is_none(), cx);
                                    }
                                    PendingWrite::Import(replacement, summary) => {
                                        ui.finish_cli_manager_import(
                                            replacement,
                                            summary,
                                            result.is_none(),
                                            cx,
                                        );
                                    }
                                }
                                return;
                            }
                        }
                        if let Some(writer) = &mut ui.writer
                            && writer
                                .provider_notice
                                .as_ref()
                                .is_some_and(|(id, _)| revision >= *id)
                            && let Some((_, msg)) = writer.provider_notice.take()
                        {
                            ui.finish_document_save(result.is_none());
                            ui.scan_global(cx);
                            if result.is_none() {
                                ui.show(msg, cx);
                            } else {
                                ui.show(
                                    ui.t(
                                        "写入失败，本次修改尚未保存；请检查配置目录后重试",
                                        "Changes not saved. Check storage and retry.",
                                    ),
                                    cx,
                                );
                            }
                        }
                        if ui.storage_error != result {
                            ui.storage_error = result;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            queue,
            revision: 0,
            completed: 0,
            pending: None,
            provider_notice: None,
            thread: Some(thread),
            _lock: lock,
        }
    }
}

pub(crate) enum Open {
    Normal(Option<PathBuf>),
    #[cfg(windows)]
    Explorer(PathBuf, std::fs::File),
}

pub struct Workspace {
    pub(crate) plugins: crate::plugins::Panel,
    pub(crate) market: crate::marketplace::Market,
    pub(crate) saving_tabs: bool,
    reopening: Option<reopen::Snapshot>,
    recovery_checked: bool,
    initial_path: Option<PathBuf>,
    pub prefs: Settings,
    pub focus: FocusHandle,
    pub page: Page,
    pub section: crate::settings::Section,
    pub tabs: Vec<Tab>,
    pub confirm: Option<Confirm>,
    pub message: Option<String>,
    pub storage_error: Option<String>,
    pub preedit: String,
    pub(crate) commands: Option<crate::input::Commands>,
    pub(crate) viewing: Option<crate::conversation::Viewing>,
    pub(crate) mermaid_zoom: Option<crate::conversation::MermaidZoom>,
    pub(crate) held_enter: Option<crate::input::HeldEnter>,
    pub find: Option<crate::find::Find>,
    pub cursor: Option<Bounds<Pixels>>,
    pub(crate) selecting: Option<crate::surface::Gesture>,
    pub tab_scroll: ScrollHandle,
    pub(crate) tab_overflow: Option<crate::terminal_tabs::TabOverflow>,
    pub(crate) zoomed_pane: Option<u64>,
    /// 终端全屏：临时隐藏项目栏，不改动保存的布局。
    pub(crate) immersive: bool,
    pub(crate) tab_hover: crate::terminal_tabs::Hover,
    pub project_scroll: ScrollHandle,
    pub(crate) remote_scroll: ScrollHandle,
    pub branch: Option<String>,
    pub picking: bool,
    writer: Option<Writer>,
    pub files: crate::files::Files,
    pub git: crate::git::GitPanel,
    pub tree_edit: Option<crate::tree::TreeEdit>,
    pub tree_drop: Option<crate::tree::DropHint>,
    pub templates: crate::templates::Templates,
    pub sessions: crate::session_history::Sessions,
    pub(crate) agents: crate::subagents::Agents,
    pub(crate) remote: crate::remote::RemoteRegistry,
    pub prices: crate::pricing::PriceEditor,
    pub backups: crate::backup::Backups,
    pub proxy_panel: Box<crate::connections::ProxyPanel>,
    pub(crate) hook_editor: crate::settings::HookEditor,
    pub preferences: crate::settings::Preferences,
    pub restoring: bool,
    pub catalog: crate::providers::Catalog,
    pub menu: Option<crate::projects::Menu>,
    pub editor: Option<crate::editor::Editor>,
    pub selected: HashSet<u64>,
    pub provider_tool: Tool,
    pub dragging: Option<crate::dock::Resize>,
    pub(crate) desktop: crate::layout::Desktop,
    pub(crate) strips: HashMap<u64, ScrollHandle>,
    pub(crate) drop_hint: Option<crate::terminal_tabs::DropTarget>,
    pub(crate) rename_group: Option<u64>,
    next: u64,
    pub(crate) request: u64,
    notice: u64,
    #[cfg(windows)]
    maintenance_exit: Arc<AtomicBool>,
    #[cfg(windows)]
    maintenance_close_approved: Arc<AtomicBool>,
}

impl Workspace {
    pub fn new(initial: Open, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_activation(window, |ui, window, cx| {
            if !window.is_window_active() {
                ui.release_enter();
                let dismissed = ui.plugins.window_deactivated();
                if ui.selecting.take().is_some() || dismissed {
                    cx.notify();
                }
            }
        })
        .detach();
        cx.observe_window_bounds(window, |ui, window, cx| {
            // 系统手势等外部方式退出全屏时，同步恢复项目栏。
            if ui.immersive && !window.is_fullscreen() {
                ui.immersive = false;
                cx.notify();
            }
        })
        .detach();
        let view = cx.weak_entity();
        let maintenance_exit = Arc::new(AtomicBool::new(false));
        let maintenance_close_approved = Arc::new(AtomicBool::new(false));
        let close_signal = Arc::clone(&maintenance_exit);
        let approved_signal = Arc::clone(&maintenance_close_approved);
        window.on_window_should_close(cx, move |window, cx| {
            if approved_signal.swap(false, Ordering::AcqRel) {
                return true;
            }
            let maintenance = close_signal.swap(false, Ordering::AcqRel);
            view.update(cx, |ui, cx| ui.allow_window_close(window, maintenance, cx))
                .unwrap_or(true)
        });
        let (initial_path, explorer_dir, reserved) = match initial {
            Open::Normal(path) => (path, None::<PathBuf>, None),
            #[cfg(windows)]
            Open::Explorer(dir, lock) => (None, Some(dir), Some(lock)),
        };
        let loaded = model::config_file().and_then(|path| {
            let lock = reserved.map_or_else(|| model::claim_writer(&path), Ok);
            let prefs = Settings::load(&path)?;
            Ok((path, prefs, lock))
        });
        let (mut prefs, writer, storage_error) = match loaded {
            Ok((path, prefs, Ok(lock))) => (prefs, Some(Writer::new(path, lock, cx)), None),
            Ok((_, prefs, Err(e))) => (prefs, None, Some(format!("workspace.lock: {e}"))),
            Err(e) => (Settings::default(), None, Some(e.to_string())),
        };
        #[cfg(windows)]
        crate::platform::conpty::configure(prefs.appearance.terminal.bundled_conpty);
        prefs.session_sources.adopt_defaults();
        let adopted = model::data_dir().is_ok_and(|dir| prefs.appearance.adopt_conversation(&dir));
        let mut ui = Self {
            plugins: Default::default(),
            market: Default::default(),
            saving_tabs: false,
            reopening: None,
            recovery_checked: false,
            initial_path,
            prefs,
            focus,
            writer,
            storage_error,
            page: Page::Desk,
            section: Default::default(),
            tabs: vec![],
            desktop: Default::default(),
            strips: HashMap::new(),
            drop_hint: None,
            rename_group: None,
            files: Default::default(),
            git: Default::default(),
            editor: None,
            tree_edit: None,
            tree_drop: None,
            templates: Default::default(),
            sessions: Default::default(),
            agents: Default::default(),
            remote: Default::default(),
            prices: Default::default(),
            backups: Default::default(),
            proxy_panel: Default::default(),
            hook_editor: Default::default(),
            preferences: Default::default(),
            restoring: false,
            catalog: Default::default(),
            menu: None,
            selected: HashSet::new(),
            provider_tool: Tool::Codex,
            dragging: None,
            next: 1,
            request: 0,
            notice: 0,
            #[cfg(windows)]
            maintenance_exit: Arc::clone(&maintenance_exit),
            #[cfg(windows)]
            maintenance_close_approved: Arc::clone(&maintenance_close_approved),
            confirm: None,
            message: None,
            cursor: None,
            preedit: String::new(),
            commands: None,
            viewing: None,
            mermaid_zoom: None,
            held_enter: None,
            find: None,
            selecting: None,
            tab_scroll: ScrollHandle::new(),
            tab_overflow: None,
            zoomed_pane: None,
            immersive: false,
            tab_hover: Default::default(),
            project_scroll: ScrollHandle::new(),
            remote_scroll: ScrollHandle::new(),
            branch: None,
            picking: false,
        };
        ui.configure_appearance(window, cx);
        ui.begin_reopen(cx);
        #[cfg(windows)]
        if ui.workspace_writable() {
            explorer::listen(explorer_dir, Arc::clone(&ui.maintenance_exit), window, cx);
        }
        #[cfg(not(windows))]
        let _ = explorer_dir;
        ui.sync_external_hooks(cx);
        ui.preferences.hook_window = Some(window.window_handle());
        let notification_window = window.window_handle();
        let notification_workspace = cx.entity();
        cx.on_system_notification_response(move |response, cx| {
            let Some(tab) = crate::settings::notification_tab(&response.tag) else {
                return;
            };
            let _ = notification_window.update(cx, |_, window, cx| {
                let _ = notification_workspace.update(cx, |ui, cx| {
                    ui.activate_tab(tab, window, cx);
                });
            });
        });
        ui.refresh_hook_status(cx);
        ui.observe_project_files(window, cx);
        ui.start_stats(window, cx);
        ui.start_daily_usage(window, cx);
        ui.start_remote_usage(window, cx);
        ui.start_remote_stats(window, cx);
        ui.start_quota(window, cx);
        // 旧的对话模式插件随后就会移除，先存下从它带过来的设置。
        if adopted {
            ui.save();
        }
        // Restore declared actions. Only enabled native plugins bundled with the app start on launch.
        ui.plugin_action(crate::plugins::Action::Refresh, cx);
        ui.start_linked_estimates(window, cx);
        ui
    }
    pub fn lang(&self) -> Language {
        self.prefs.lang
    }
    pub fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        self.lang().t(zh, en)
    }
    pub fn save(&mut self) {
        if self.restoring {
            return;
        }
        if let Some(writer) = &mut self.writer {
            writer.revision += 1;
            if writer
                .queue
                .force_send((writer.revision, self.prefs.clone(), WriteKind::Save))
                .is_err()
            {
                self.storage_error = Some(self.t("写入线程已停止", "Storage stopped").into());
            }
        }
    }

    pub(crate) fn workspace_revision(&self) -> Option<u64> {
        self.writer.as_ref().map(|w| w.revision)
    }

    pub(crate) fn workspace_writable(&self) -> bool {
        self.writer.as_ref().is_some_and(|w| !w.queue.is_closed())
    }

    pub(crate) fn provider_writable(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.workspace_writable() {
            self.show(
                self.t(
                    "工作区只读，请先关闭占用它的实例并重新打开",
                    "Read-only workspace. Close the other instance and reopen.",
                ),
                cx,
            );
            return false;
        }
        true
    }

    // 写队列会合并快照；后续版本包含本次变更，也可以确认这次保存。
    pub(crate) fn save_provider_change(&mut self, msg: String, cx: &mut Context<Self>) {
        self.save();
        if let Some(writer) = &mut self.writer {
            writer.provider_notice = Some((writer.revision, msg));
        }
        self.show(self.t("正在保存…", "Saving…"), cx);
    }
    pub fn show(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.show_for(msg, Duration::from_secs(5), cx);
    }
    pub fn show_for(&mut self, msg: impl Into<String>, duration: Duration, cx: &mut Context<Self>) {
        self.message = Some(msg.into());
        self.notice += 1;
        let key = self.notice;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |ui, cx| {
                if key == ui.notice {
                    ui.message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn project_id(&self) -> Option<u64> {
        self.prefs.last
    }
    pub fn project(&self) -> Option<&Project> {
        self.prefs.project(self.project_id()?)
    }
    pub fn project_dir(&self) -> Option<&Path> {
        self.project().map(|p| p.path.as_path())
    }
    pub fn project_shell(&self) -> Tool {
        self.project()
            .map_or(self.prefs.shell, |p| p.shell_or(self.prefs.shell))
    }
    pub fn default_tool(&self) -> Tool {
        self.project()
            .and_then(Project::default_app)
            .unwrap_or_else(|| self.project_shell())
    }

    pub(crate) fn reload_project(&mut self, cx: &mut Context<Self>) {
        self.branch = None;
        if let Some(path) = self.project_dir().map(Path::to_owned) {
            self.read_branch(path, cx);
        }
        self.reload_panel(cx);
    }

    pub(crate) fn reload_panel(&mut self, cx: &mut Context<Self>) {
        if self.files.sidebar
            && self.project_id().is_some()
            && self.prefs.panel != Some(Panel::Files)
        {
            self.load_files(cx);
            self.refresh_file_git(cx);
            return;
        }
        self.files.sidebar = false;
        match self.prefs.panel {
            Some(Panel::Files) => {
                self.load_files(cx);
                self.refresh_file_git(cx);
            }
            Some(Panel::Git) => self.load_git(cx),
            Some(Panel::Providers | Panel::Stats) | None => {
                if self.chat_footer_needs_git() {
                    self.refresh_file_git(cx);
                } else {
                    self.git = Default::default();
                }
            }
        }
    }
    pub(crate) fn current(&self) -> Option<&crate::layout::Workspan> {
        let group = self.desktop.current()?;
        let tab = self.tab(group.focus?)?;
        shows_tab(tab.is_remote(), tab.project, self.project_id()).then_some(group)
    }
    pub fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub(crate) fn allow_window_close(
        &mut self,
        window: &mut Window,
        maintenance: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.plugins.busy {
            self.show(
                self.t(
                    "请等待本地插件操作结束再退出",
                    "Wait for the plugin operation before quitting",
                ),
                cx,
            );
            return false;
        }
        if self.restoring
            || self.history_writing()
            || self.agents.setup_busy
            || !self.can_leave_provider_editor(cx)
        {
            false
        } else if self.files.has_unsaved(None) {
            self.ask(Confirm::Quit, cx);
            false
        } else if maintenance {
            self.quit_with_snapshot(window, true, cx);
            false
        } else if self.tabs.iter().any(Tab::live) {
            self.ask(Confirm::Quit, cx);
            false
        } else {
            self.agents.shutdown();
            true
        }
    }

    pub fn active(&self) -> Option<u64> {
        if self.page != Page::Desk
            || self.commands.is_some()
            || self.agents.reading
            || self.confirm.is_some()
            || self.editor.is_some()
            || (!self.prefs.workspace_layout.panel_hidden
                && (self.git.log_open()
                    || (self.prefs.panel == Some(Panel::Git) && self.git.reviewing())))
            || self.files.loading_document
            || self.file_pane_visible()
            || (self.in_files() && self.files.editing())
        {
            return None;
        }
        self.current()?.focus
    }
    pub fn session(&self, id: u64) -> Option<&Session> {
        self.tab(id)?.session()
    }
    pub fn here(&self) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .filter(|t| !t.parked && Some(t.project) == self.prefs.last)
    }
    pub fn visible(&self, id: u64) -> bool {
        self.page == Page::Desk
            && self.confirm.is_none()
            && self.editor.is_none()
            && !self.file_pane_visible()
            && self
                .zoomed_pane
                .is_none_or(|zoomed| self.desktop.leaf(id).is_some_and(|l| l.id == zoomed))
            && self.current().is_some_and(|l| l.visible(id))
    }
    pub fn reset_input(&mut self) {
        self.tab_hover = Default::default();
        self.preferences.app_memory.close();
        self.commands = None;
        self.preedit.clear();
        self.find = None;
        self.menu = None;
        self.plugins.stash_or_clear_popup();
        self.tree_edit = None;
        self.rename_group = None;
        self.tree_drop = None;
        self.catalog.blur();
        self.files.blur();
        self.templates.blur();
        self.prices.blur();
        if self.page == Page::Sessions {
            self.sessions.blur_controls();
        } else {
            self.sessions.blur();
        }
        self.agents.reading = false;
        self.agents.clear_history();
        self.backups.blur();
        *self.proxy_panel = Default::default();
        self.preferences.recording = None;
        self.preferences.searching_status = false;
        self.preferences.searching_key = false;
        self.preferences.dropdown = None;
        self.preferences.native.blur();
        self.hook_editor.close();
        self.preferences.controls.blur();
        self.preferences.terminal_edit = Default::default();
        self.git.blur();
        self.editor = None;
        self.dragging = None;
        self.cursor = None;
        self.selecting = None;
    }
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.request += 1;
        if self.page == Page::Sessions {
            self.sessions.blur();
        }
        self.reset_input();
        self.page = page;
        self.files.typing = self.file_pane_visible();
        if page == Page::Settings {
            self.refresh_settings_section(cx);
        }
        for tab in &mut self.tabs {
            if page == Page::Desk && self.desktop.current().is_some_and(|w| w.visible(tab.id)) {
                tab.unread = false;
            }
        }
        cx.notify();
    }
    pub fn pick(&mut self, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        cx.notify();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.t("打开项目", "Open project").into()),
        });
        cx.spawn(async move |this, cx| {
            let selected = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                if ui.confirm.is_none() {
                    match selected {
                        Ok(Ok(Some(paths))) => {
                            if let Some(p) = paths.into_iter().next() {
                                ui.open_path(p, cx)
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => ui.show(ui.t("无法打开目录选择器", "Folder picker unavailable"), cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.request += 1;
        let seq = self.request;
        let check = cx.background_spawn(async move { model::project_input(&path) });
        cx.spawn(async move |this, cx| {
            let checked = check.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.request != seq
                    || ui.confirm.is_some()
                    || ui.editor.is_some()
                    || ui.menu.is_some()
                {
                    return;
                }
                match checked {
                    Ok(dir) => {
                        let id = ui.prefs.select(dir);
                        ui.choose(id, cx);
                        if ui.active().is_none() {
                            ui.launch(ui.default_tool(), false, cx);
                        }
                    }
                    Err(e) => ui.show(
                        format!("{}: {e}", ui.t("目录不可用", "Folder unavailable")),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
    pub fn choose(&mut self, project: u64, cx: &mut Context<Self>) {
        let Some(item) = self.prefs.project(project) else {
            return;
        };
        self.remote.pinned = None;
        if !item.pinned {
            self.prefs.expand_ancestors(item.parent);
        }
        self.catalog.clear_target();
        if self.project_id() != Some(project) {
            self.files.leave_pane();
        }
        self.prefs.last = Some(project);
        // 不能用 current() 判断：远程标签选中时它总有值，点本机项目就切不回来。
        if self
            .desktop
            .focus()
            .and_then(|id| self.tab(id))
            .is_none_or(|t| t.project != project)
        {
            let target = self
                .desktop
                .groups
                .iter()
                .rev()
                .filter_map(|w| w.focus)
                .find(|&t| self.tab(t).is_some_and(|v| v.project == project))
                .or_else(|| self.here().last().map(|t| t.id));
            if let Some(tab) = target {
                self.desktop.activate(tab);
            } else {
                self.desktop.selected = None;
            }
        }
        self.navigate(Page::Desk, cx);
        if let Some(index) = self
            .project_rows()
            .iter()
            .position(|row| row.id() == Some(project))
        {
            self.project_scroll.scroll_to_item(index);
        }
        self.reload_project(cx);
        if let Some(id) = self.active() {
            self.focus_tab(id, cx);
        }
        self.save();
    }
    pub fn read_branch(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.branch = None;
        let dir = path.clone();
        let task = cx.background_spawn(async move { git_head(&dir) });
        cx.spawn(async move |this, cx| {
            let label = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.project_dir() == Some(path.as_path()) {
                    ui.branch = label;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn focus_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(owner) = self.tab(id).map(|t| t.project) else {
            return;
        };
        self.remote.pinned = None;
        let changed = self.desktop.focus() != Some(id);
        if changed {
            self.reset_input();
        }
        if !self.desktop.activate(id) {
            self.desktop.add(id, self.prefs.appearance.splits.workspans);
        }
        if self.project_id() != Some(owner) {
            self.choose(owner, cx);
        }
        if !changed && (self.active() != Some(id) || self.find.is_some()) {
            self.reset_input();
        }
        if self.page == Page::Sessions {
            self.sessions.blur();
        }
        self.page = Page::Desk;
        self.files.leave_pane();
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.parked = false;
            tab.unread = false;
        }
        self.reveal_focused_tab();
        cx.notify();
    }
    pub fn cycle(&mut self, back: bool, cx: &mut Context<Self>) {
        let ids = self.desktop.tabs();
        if ids.is_empty() {
            return;
        }
        let current = ids.iter().position(|&t| Some(t) == self.active());
        if let Some(i) = current
            && ((back && i == 0) || (!back && i + 1 == ids.len()))
            && self.has_file_tabs()
        {
            self.resume_file_pane(cx);
            return;
        }
        let next = match (current, back) {
            (Some(i), true) => (i + ids.len() - 1) % ids.len(),
            (Some(i), false) => (i + 1) % ids.len(),
            (None, true) => ids.len() - 1,
            (None, false) => 0,
        };
        self.select_tab(ids[next], cx);
    }
    pub fn split(&mut self, cx: &mut Context<Self>) {
        if self.layout_locked(cx) {
            return;
        }
        let Some(id) = self.active() else { return };
        if self.current().is_some_and(|w| w.split()) {
            self.merge_pane(id, cx);
        } else {
            let other = self.here().find(|t| t.id != id && t.live()).map(|t| t.id);
            if let Some(peer) = other {
                self.pair_tabs(id, peer, false, cx);
            } else {
                self.launch(self.project_shell(), true, cx);
            }
        }
    }
    pub(crate) fn launch_project(&mut self, cx: &mut Context<Self>) {
        let tool = self.default_tool();
        if tool.is_shell() && self.project().is_some_and(|p| !p.startup_cmd.is_empty()) {
            self.launch_terminal(tool, false, None, true, cx);
        } else {
            self.launch(tool, false, cx);
        }
    }

    pub fn launch(&mut self, tool: Tool, split: bool, cx: &mut Context<Self>) {
        self.launch_terminal(tool, split, None, false, cx);
    }

    pub(crate) fn require_local_project(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self
            .prefs
            .project(id)
            .is_some_and(|item| item.ssh.is_some())
        {
            self.show(self.t("内置 SSH 已移除，旧项目配置已保留。请新建本地终端。", "Built-in SSH was removed. The old project is preserved. Create a local terminal instead."), cx);
            return false;
        }
        true
    }

    pub(crate) fn launch_resume(
        &mut self,
        project: u64,
        resume: crate::session_history::Resume,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() >= 32 {
            self.show(
                self.t("请先关闭部分标签", "Close a tab before resuming"),
                cx,
            );
            return;
        }
        self.choose(project, cx);
        self.launch_terminal(resume.tool, false, Some(resume), false, cx);
    }

    fn launch_terminal(
        &mut self,
        tool: Tool,
        split: bool,
        resume: Option<crate::session_history::Resume>,
        run_startup: bool,
        cx: &mut Context<Self>,
    ) {
        if tool.is_shell() && !self.prefs.shell_enabled(tool) {
            self.show(
                self.t(
                    "请先在终端设置中启用该 Shell",
                    "Enable this shell in Terminal settings first",
                ),
                cx,
            );
            return;
        }
        let Some(project) = self.project_id() else {
            self.new_project(None, cx);
            return;
        };
        if self.tabs.len() >= 32 {
            self.show(
                self.t(
                    "最多打开 32 个会话，请先关闭部分标签",
                    "32 sessions open. Close a tab first.",
                ),
                cx,
            );
            return;
        }
        if !self.require_local_project(project, cx) || (split && self.layout_locked(cx)) {
            return;
        }
        let origin = resume
            .as_ref()
            .and_then(crate::session_history::Resume::agent_source);
        let id = self.insert_tab(project, tool, origin, resume.is_some(), run_startup);
        self.reset_input();
        let anchor = self.desktop.focus();
        self.desktop.add(id, self.prefs.appearance.splits.workspans);
        if split && let Some(anchor) = anchor {
            self.pair_tabs(anchor, id, false, cx);
        } else {
            self.focus_tab(id, cx);
        }
        self.spawn_in_tab(id, resume, false, cx);
    }

    fn insert_tab(
        &mut self,
        project: u64,
        tool: Tool,
        source: Option<crate::subagents::Source>,
        resumed: bool,
        run_startup: bool,
    ) -> u64 {
        let id = self.next;
        self.next += 1;
        self.tabs.push(Tab {
            id,
            source,
            parked: false,
            run_startup,
            signature: Vec::new(),
            shell_label: String::new(),
            title: None,
            auto_title: None,
            auto_title_session: None,
            project,
            provider: None,
            resumed,
            tool,
            process: Process::Starting,
            geometry: None,
            unread: false,
            paste: Default::default(),
            preview: Default::default(),
            chat: Default::default(),
            remote: None,
        });
        id
    }

    pub(crate) fn open_remote_terminal(
        &mut self,
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
        mode: crate::plugins::remote_terminal::TerminalOpenMode,
        cx: &mut Context<Self>,
    ) {
        self.open_remote_terminal_at(plugin_id, host_id, remote_project_id, mode, None, cx);
    }

    /// `split` 是并排的目标标签和是否向下分屏；目标已关闭时照常作为普通标签打开。
    pub(crate) fn open_remote_terminal_at(
        &mut self,
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
        mode: crate::plugins::remote_terminal::TerminalOpenMode,
        split: Option<(u64, bool)>,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() >= 32 || self.restoring {
            self.show(
                self.t("终端标签已达上限 (32)", "Terminal tab limit reached (32)"),
                cx,
            );
            return;
        }
        let Some(host) = self.remote.find_host(&plugin_id, &host_id).cloned() else {
            return;
        };
        let Some(proj) = self
            .remote
            .find_project(&plugin_id, &host_id, &remote_project_id)
            .cloned()
        else {
            return;
        };
        let Some(host_arc) = self.plugins.shared_host() else {
            self.show(self.t("远程插件未运行", "Remote plugin is not running"), cx);
            return;
        };
        if self.page == Page::Settings {
            self.leave_settings_for(None, cx);
            if self.page != Page::Desk {
                return;
            }
        }
        let size = crate::terminal::Size::INITIAL;
        let req = crate::plugins::remote_terminal::TerminalOpenReq {
            host_id: host_id.clone(),
            remote_project_id: remote_project_id.clone(),
            mode,
            cols: size.cols,
            rows: size.rows,
            read_only: false,
        };
        let plugin_c = plugin_id.clone();
        let open = cx.background_spawn(async move {
            let mut guard = host_arc
                .lock()
                .map_err(|_| anyhow::anyhow!("plugin host lock poisoned"))?;
            guard.open_remote_terminal(&plugin_c, req)
        });
        cx.spawn(async move |view, cx| {
            let result = open.await;
            let _ = view.update(cx, |ui, cx| match result {
                Ok((stream, resp)) => {
                    let Ok((session, rx)) =
                        Session::attach_remote_plugin(stream, ui.prefs.appearance.scrollback())
                    else {
                        ui.show(
                            ui.t("无法连接远程终端", "Could not connect remote terminal"),
                            cx,
                        );
                        return;
                    };
                    let tool = crate::remote::parse_remote_tool(&resp.tool);
                    // Sentinel project id `0` guarantees no collision with local projects.
                    let id = ui.insert_tab(0, tool, None, false, false);
                    let tab = ui.tabs.last_mut().expect("inserted remote tab");
                    tab.shell_label = format!("{} · {}", host.label, resp.tool);
                    tab.title = Some(format!("{} ({})", proj.name, host.label));
                    let log_buffer = std::sync::Arc::new(std::sync::RwLock::new(
                        crate::remote::RemoteLogBuffer::new(tool),
                    ));
                    let session_id = resp.session_id.clone();
                    let tool_name = resp.tool.clone();
                    tab.remote = Some(crate::remote::RemoteTabMeta {
                        plugin_id: plugin_id.clone(),
                        host_id: host_id.clone(),
                        host_label: host.label.clone(),
                        remote_project_id: remote_project_id.clone(),
                        project_name: proj.name.clone(),
                        display_path: proj.display_path.clone(),
                        os: host.os,
                        session_id: resp.session_id,
                        tool_name: resp.tool,
                        git_branch: None,
                        process_state: Default::default(),
                        log_buffer: log_buffer.clone(),
                        image_cache: std::sync::Arc::default(),
                    });
                    tab.process = Process::Open(Box::new(session));
                    ui.reset_input();
                    ui.desktop.add(id, ui.prefs.appearance.splits.workspans);
                    ui.focus_tab(id, cx);
                    if let Some((anchor, vertical)) = split {
                        ui.pair_tabs(anchor, id, vertical, cx);
                    }
                    ui.follow_session(id, rx, cx);
                    ui.fetch_remote_git_branch(
                        id,
                        plugin_id.clone(),
                        host_id.clone(),
                        remote_project_id.clone(),
                        cx,
                    );
                    if matches!(
                        tool,
                        crate::model::Tool::Claude
                            | crate::model::Tool::Codex
                            | crate::model::Tool::Agy
                    ) {
                        ui.start_remote_log_stream(
                            id,
                            plugin_id.clone(),
                            host_id.clone(),
                            session_id,
                            tool_name,
                            log_buffer.clone(),
                            cx,
                        );
                        ui.watch_remote_agents(id, tool, log_buffer);
                    }
                }
                Err(err) => ui.show(format!("{err:#}"), cx),
            });
        })
        .detach();
    }

    pub(crate) fn open_plugin_terminal(
        &mut self,
        plugin: &str,
        stream: crate::plugins::terminal_stream::Stream,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project().filter(|p| p.ssh.is_none()).map(|p| p.id) else {
            return;
        };
        if self.tabs.len() >= 32 || self.restoring {
            return;
        }
        if self.page == Page::Settings {
            self.leave_settings_for(None, cx);
            if self.page != Page::Desk {
                return;
            }
        }
        let Ok((session, rx)) = Session::attach_plugin(stream, self.prefs.appearance.scrollback())
        else {
            self.show(
                self.t("无法连接插件终端", "Could not connect plugin terminal"),
                cx,
            );
            return;
        };
        // A plugin tab exists only after handshake. Never enter the project launch,
        // provider, startup command or local history/restore paths.
        let id = self.insert_tab(project, self.project_shell(), None, false, false);
        let tab = self.tabs.last_mut().expect("inserted tab");
        tab.shell_label = plugin.to_owned();
        tab.process = Process::Open(Box::new(session));
        self.reset_input();
        self.desktop.add(id, self.prefs.appearance.splits.workspans);
        self.focus_tab(id, cx);
        self.follow_session(id, rx, cx);
    }

    pub fn relaunch(&mut self, previous: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == previous && !t.live()) else {
            return;
        };
        if tab.is_plugin() {
            return;
        }
        if tab.tool.is_shell() && !self.prefs.shell_enabled(tab.tool) {
            self.show(
                self.t(
                    "请先在终端设置中启用该 Shell",
                    "Enable this shell in Terminal settings first",
                ),
                cx,
            );
            return;
        }
        if tab.resumed {
            // 退出后记录与项目绑定都可能改变。重选时再次确认供应商，而非复用上次的会话 ID。
            let (project, tool) = (tab.project, tab.tool);
            self.open_sessions_for(Some(project), Some(tool), cx);
            return;
        }
        let id = self.next;
        self.next += 1;
        self.agents.close(previous);
        self.templates.drop_tab(previous);
        tab.id = id;
        tab.auto_title = None;
        tab.auto_title_session = None;
        tab.paste = Default::default();
        tab.preview = Default::default();
        tab.chat = Default::default();
        tab.process = Process::Starting;
        tab.geometry = None;
        let project = tab.project;
        self.desktop.replace(previous, id);
        if self.project_id() != Some(project) {
            self.choose(project, cx);
        }
        self.focus_tab(id, cx);
        self.spawn_in_tab(id, None, false, cx);
    }

    fn spawn_in_tab(
        &mut self,
        id: u64,
        resume: Option<crate::session_history::Resume>,
        restoring: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((project, tool)) = self.tab(id).map(|t| (t.project, t.tool)) else {
            return;
        };
        let Some(item) = self.prefs.project(project) else {
            return;
        };
        let path = item.path.clone();
        let place = crate::wsl::place(item, self.prefs.shell);
        let wsl = place.is_some();
        let profile = self.prefs.provider(item, tool);
        // Capture the target now, never retarget a running child when the binding changes.
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.signature = reopen::signature(&self.prefs, item, tool);
            tab.provider = None;
            let shell = if tool.is_shell() {
                tool
            } else {
                item.shell_or(self.prefs.shell)
            };
            tab.shell_label = self.prefs.tool_label(shell).to_owned();
        }
        let provider_name = profile.map(|p| p.name.clone());
        let mut provider =
            profile.map(|p| crate::provider::LaunchProvider::capture(p, &self.prefs));
        // 只对项目指定的 CLI 追加参数；手动启动其他工具不能继承错误的参数。
        let lang = self.lang();
        let agent_source = self.tab(id).and_then(|tab| tab.source.clone());
        let restart = agent_source.clone();
        let agent_root = self.prefs.session_sources.root_in(tool, place.as_ref());
        let home = self.prefs.session_sources.home(tool).map(ToOwned::to_owned);
        let launch_home = home.clone();
        let enable_hook = self.prefs.appearance.notifications.enabled(tool);
        let transcript_root = agent_root.clone();
        let resume_ok = resume.as_ref().is_none_or(|r| r.matches(item, &self.prefs));
        let args = if resume.is_none() && item.tool == Some(tool) && Tool::CLIS.contains(&tool) {
            item.args.clone()
        } else {
            String::new()
        };
        let env = item.env.clone();
        // 仅由显式项目启动生成；空白 Shell 和历史续聊不继承命令。
        let startup = self
            .tab(id)
            .filter(|tab| {
                tab.run_startup
                    && !tab.resumed
                    && item.default_app().is_none()
                    && item.shell_or(self.prefs.shell) == tool
            })
            .and_then(|_| crate::terminal::startup::input(&item.startup_cmd, tool));
        let cmd_init = tool == Tool::Cmd && startup.is_some();
        let history = self.prefs.appearance.scrollback();
        let connections = self.prefs.connections.for_launch(
            &item.proxy,
            tool,
            startup.as_ref().map(|_| item.startup_cmd.as_str()),
        );
        let status = if tool == Tool::Claude {
            self.prefs.appearance.claude_status_line()
        } else {
            self.prefs.appearance.status_line(tool)
        };
        let custom_shell = self
            .prefs
            .custom_shell(tool)
            .map(|shell| shell.path.clone());
        let launch = cx.background_spawn(async move {
            let bridge = enable_hook
                .then(crate::subagents::bridge::Bridge::new)
                .and_then(Result::ok)
                .map(|mut bridge| {
                    if tool == Tool::Codex && !wsl {
                        bridge.goals = crate::subagents::bridge::GoalStore::for_launch(
                            home.as_deref(),
                            &env,
                            lang,
                        );
                    }
                    bridge.native_transcript = (matches!(tool, Tool::Claude | Tool::Codex)
                        // 发行版的历史目录可能在启动后才加入，收到事件时再确定。
                        && (wsl
                            || transcript_root.as_deref().is_some_and(|path| {
                                crate::session_history::native_source(tool, path, home.as_deref())
                            })))
                        || (crate::subagents::extra_live(tool)
                            && (wsl || transcript_root.is_some()));
                    bridge
                });
            let runtime = crate::terminal::Runtime {
                wsl,
                cmd_init,
                home,
                agent_key: bridge.as_ref().and_then(|b| b.key()),
                lang,
                custom_shell,
                connections,
                status,
                history,
            };
            let args = match resume {
                Some(request) => {
                    anyhow::ensure!(
                        resume_ok,
                        lang.t(
                            "目标配置已变更，请重选会话",
                            "Project changed. Select the session again."
                        )
                    );
                    request.arguments(
                        tool,
                        &env,
                        runtime.home.as_deref(),
                        place.as_ref(),
                        lang,
                        provider.as_mut(),
                    )?
                }
                None => match restart {
                    Some(source) => crate::session_history::Resume::restart(
                        &source,
                        &env,
                        runtime.home.as_deref(),
                        place.as_ref(),
                        lang,
                        provider.as_mut(),
                    )?,
                    None => args,
                },
            };
            Session::spawn_project(&path, tool, provider, &args, &env, runtime)
                .map(|result| (result, bridge))
        });
        cx.spawn(async move |this, cx| {
            let result = launch.await;
            let Ok(Some(rx)) = this.update(cx, |ui, cx| {
                let index = ui.tabs.iter().position(|t| t.id == id)?;
                let focused = ui.active() == Some(id);
                let lang = ui.lang();
                let tab = &mut ui.tabs[index];
                cx.notify();
                match result {
                    Err(err) => {
                        let hint = if tab.resumed {
                            lang.t("无法续聊", "Cannot resume")
                        } else if provider_name.is_some() {
                            lang.t(
                                "启动失败，请检查工具和供应商配置",
                                "Check CLI and provider configuration",
                            )
                        } else {
                            lang.t("无法启动，请检查目录和程序", "Check folder and executable")
                        };
                        let message = format!("{hint}: {err}");
                        if restoring {
                            // 只有快照启动失败才摘除标签。手动启动保留失败界面供重试。
                            let focused = ui.desktop.focus() == Some(id);
                            ui.desktop.remove(id);
                            ui.tabs.remove(index);
                            if focused && let Some(next) = ui.desktop.focus() {
                                if ui.page == Page::Desk
                                    && ui.confirm.is_none()
                                    && ui.editor.is_none()
                                {
                                    ui.select_tab(next, cx);
                                } else if let Some(proj) =
                                    ui.tab(next).filter(|t| !t.is_remote()).map(|t| t.project)
                                {
                                    ui.prefs.last = Some(proj);
                                }
                            }
                            ui.show(message, cx);
                        } else {
                            tab.process = Process::Failed(message);
                        }
                        ui.receive_notice(tool, Event::Failed, Some(id), cx);
                        None
                    }
                    Ok(((session, rx), bridge)) => {
                        // 必须复核异步返回的标签仍存在，再向它自己的 PTY 提交一次。
                        if let Some(bytes) = startup
                            && !session.input(bytes)
                        {
                            tab.process = Process::Failed(
                                lang.t(
                                    "终端已结束，未能发送启动命令",
                                    "The terminal exited before the startup command could be sent",
                                )
                                .into(),
                            );
                            ui.receive_notice(tool, Event::Failed, Some(id), cx);
                            return None;
                        }
                        let reveal = focused && provider_name.is_some();
                        tab.provider = provider_name;
                        tab.process = Process::Open(Box::new(session));
                        if wsl {
                            // 发行版此时已在运行，读取其主目录不会额外启动它。
                            ui.adopt_wsl_history(cx);
                        }
                        if reveal {
                            ui.reveal_focused_tab();
                        }
                        let current_root = ui.agent_root(id, tool);
                        let same_source = (agent_root == current_root
                            || (wsl && agent_root.is_none()))
                            && launch_home.as_deref() == ui.prefs.session_sources.home(tool);
                        if let Some(mut channel) = bridge {
                            channel.native_transcript &= same_source;
                            ui.listen_for_agents(id, tool, channel, cx);
                        }
                        if same_source && let Some(source) = agent_source {
                            ui.watch_agents(id, source, false, cx);
                        }
                        ui.receive_notice(tool, Event::Started, Some(id), cx);
                        Some(rx)
                    }
                }
            }) else {
                return;
            };
            let _ = this.update(cx, |ui, cx| {
                ui.follow_session(id, rx, cx);
                ui.watch_auto_title(id, cx);
            });
        })
        .detach();
    }

    fn follow_session(&self, id: u64, rx: async_channel::Receiver<()>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                let follow = this.update(cx, |ui, cx| {
                    let visible = ui.visible(id);
                    let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id) else {
                        return false;
                    };
                    let done = !tab.live();
                    if visible || done || !tab.unread {
                        cx.notify();
                    }
                    tab.unread = !visible;
                    if done && !tab.is_plugin() {
                        let tool = tab.tool;
                        let code = tab.session().and_then(Session::code);
                        ui.templates.drop_tab(id);
                        ui.agent_parent_exited(id);
                        ui.receive_notice(tool, Event::Exited(code), Some(id), cx);
                    }
                    !done
                });
                if !matches!(follow, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }

    pub fn ask(&mut self, action: Confirm, cx: &mut Context<Self>) {
        self.request += 1;
        // 取消退出后，正在编辑的文件必须仍是输入目标，不能把下一次按键发给终端。
        if matches!(action, Confirm::Quit) && self.files.editing() && self.files.has_unsaved(None) {
            self.preedit.clear();
        } else {
            self.reset_input();
        }
        if let Confirm::RemoveProvider(id) = action {
            if !self.provider_writable(cx) {
                return;
            }
            if self.prefs.provider_in_use(id) {
                self.show(
                    self.t(
                        "仍在使用，请先解除项目绑定或工作区默认",
                        "Remove project bindings or workspace default first",
                    ),
                    cx,
                );
                return;
            }
        }
        self.confirm = Some(action);
        cx.notify();
    }
    pub(crate) fn close_tabs(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        self.reset_input();
        let had_focus = self.desktop.focus().is_some();
        for &id in ids {
            self.desktop.remove(id);
            self.agents.close(id);
            self.templates.drop_tab(id);
        }
        self.tabs.retain(|tab| !ids.contains(&tab.id));
        if had_focus && let Some(next) = self.desktop.focus() {
            self.select_tab(next, cx);
        }
        cx.notify();
    }
    pub fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let action = self.confirm.take();
        if matches!(action, Some(Confirm::CloseDocuments(_))) {
            self.files.typing = self.file_pane_visible();
        }
        if matches!(action, Some(Confirm::Trash(_) | Confirm::ReplaceFiles(_))) {
            self.files.restore_tree_focus();
        }
        cx.notify();
        if matches!(action, Some(Confirm::Reopen)) {
            self.resolve_reopen(yes, cx);
            return;
        }
        if let Some(Confirm::LegacyImport(path)) = action.as_ref() {
            if yes {
                self.import_default_cli_manager_path(cx, path.clone());
            }
            return;
        }
        if matches!(action, Some(Confirm::LegacyImportChooseDirectory)) {
            if yes {
                self.navigate(Page::Settings, cx);
                self.pick_cli_manager_import(cx);
            }
            return;
        }
        if !yes {
            return;
        }
        match action {
            Some(Confirm::ArchiveSessions { targets, .. }) => {
                self.confirm_session_archive(&targets, cx)
            }
            Some(Confirm::CloseDocuments(request)) => self.finish_close_documents(request, cx),
            Some(Confirm::ReplaceFiles(batch)) => self.start_batch(*batch, cx),
            Some(Confirm::Trash(selection)) => self.trash_files(selection, cx),
            Some(Confirm::TerminatePlugin(id)) => {
                if let Some(session) = self.tab(id).and_then(Tab::session) {
                    session.terminate_plugin();
                }
            }
            Some(Confirm::TerminateRemoteSession {
                plugin_id,
                host_id,
                session_id,
                ..
            }) => {
                self.remote_terminate_session(plugin_id, host_id, session_id, cx);
            }
            Some(Confirm::RemoveRemoteProject {
                plugin_id,
                host_id,
                project_id,
                ..
            }) => self.remote_edit_call(
                &plugin_id,
                &host_id,
                "project.remove",
                serde_json::json!({ "remoteProjectId": project_id }),
                cx,
            ),
            Some(Confirm::RemoveRemoteFolder {
                plugin_id,
                host_id,
                path,
            }) => self.remote_edit_call(
                &plugin_id,
                &host_id,
                "project.folder.remove",
                serde_json::json!({ "path": path }),
                cx,
            ),
            Some(Confirm::Quit) => {
                self.quit_with_snapshot(window, false, cx);
            }
            Some(Confirm::DiscardTask(id)) => {
                if self.tab(id).is_some_and(|t| t.parked) {
                    self.close_tabs(&[id], cx)
                }
            }
            Some(Confirm::Reopen) => unreachable!(),
            Some(Confirm::Remove(id)) => self.remove_project(id, cx),
            Some(Confirm::RemoveFolder(id)) => {
                self.prefs.remove_folder(id);
                self.save();
            }
            Some(Confirm::StopFolder(_, ids)) => self.close_tabs(&ids, cx),
            Some(Confirm::RemoveProvider(id)) => {
                if self.provider_writable(cx) {
                    if self.prefs.remove_provider(id) {
                        self.save_provider_change(
                            self.t("供应商已删除", "Provider removed").into(),
                            cx,
                        );
                    } else {
                        self.show(
                            self.t(
                                "供应商无法删除，请检查关联项目",
                                "Cannot delete; check linked projects",
                            ),
                            cx,
                        );
                    }
                }
            }
            Some(Confirm::ProviderDefault(tool, id)) => self.apply_provider_default(tool, id, cx),
            Some(Confirm::NativeHooks(plan)) => self.apply_native_review(*plan, cx),
            Some(Confirm::AgentHooks(plan)) => self.apply_agent_hooks(*plan, cx),
            _ => {}
        }
    }

    /// 移除项目记录并关闭它的标签，不动磁盘文件。
    pub(crate) fn remove_project(&mut self, id: u64, cx: &mut Context<Self>) {
        let current = self.project_id() == Some(id);
        for tab in self.tabs.iter().filter(|t| t.project == id) {
            self.desktop.remove(tab.id);
            self.agents.close(tab.id);
        }
        self.tabs.retain(|tab| tab.project != id);
        self.templates.drop_project(id);
        self.selected.remove(&id);
        self.catalog.clear_target();
        self.files.discard_project(id);
        self.prefs.remove(id);
        if current && let Some(next) = self.desktop.focus() {
            self.select_tab(next, cx);
        } else if current {
            self.reload_project(cx);
        }
        self.save();
    }

    pub fn zoom(&mut self, delta: i8, cx: &mut Context<Self>) {
        self.prefs.font_size = if delta == 0 {
            crate::model::DEFAULT_FONT_SIZE
        } else {
            (self.prefs.font_size as i8 + delta).clamp(8, 32) as u8
        };
        self.save();
        cx.notify();
    }
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self
            .active()
            .and_then(|id| self.session(id))
            .and_then(Session::selected)
            .filter(|s| !s.is_empty())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show(self.t("已复制选区", "Selection copied"), cx);
        } else {
            self.show(self.t("请先拖选终端文本", "Select terminal text first"), cx);
        }
    }
    pub fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        if self.commands.is_some() {
            self.command_insert(&text);
            cx.notify();
            return;
        }
        if self.on_plugin_page() {
            self.market_insert(&text);
            cx.notify();
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.insert(&text);
            cx.notify();
            return;
        }
        if self.menu.is_some() || self.confirm.is_some() || self.plugins.popup.is_some() {
            return;
        }
        if let Some(draft) = &mut self.tree_edit {
            draft.line.insert(&text, 80);
            cx.notify();
            return;
        }
        if let Some(find) = &mut self.find {
            find.insert(&text);
            cx.notify();
            return;
        }
        if self.general_insert(&text, cx)
            || self.terminal_theme_insert(&text, cx)
            || self.status_input(&text, cx)
            || self.target_insert(&text)
            || self.preference_insert(&text)
            || self.pricing_insert(&text)
            || self.proxy_insert(&text)
            || self.history_source_insert(&text)
            || self.history_insert(&text, cx)
            || self.files_insert(&text)
            || self.template_insert(&text)
            || self.catalog_insert(&text)
            || self.git_insert(&text)
        {
            cx.notify();
            return;
        }
        let Some(id) = self.active() else {
            return;
        };
        if self.chat_shown(id) {
            self.chat_paste_text(id, &text, cx);
            return;
        }
        if text.len() > 1024 * 1024 {
            self.show(self.t("粘贴上限为 1 MiB", "Paste limit: 1 MiB"), cx);
        } else {
            self.paste_to(id, &text, cx);
        }
    }
    fn paste_to(&mut self, id: u64, text: &str, cx: &mut Context<Self>) {
        if let Some(session) = self.session(id) {
            if !session.input(crate::keys::paste(text, session.mode())) && session.is_plugin() {
                self.show(
                    self.t(
                        "未粘贴：插件终端只读、已断开或输入队列已满",
                        "Paste rejected: read-only, disconnected or input queue full",
                    ),
                    cx,
                );
            }
            cx.notify();
        }
    }
    pub fn scroll(&self, id: u64, delta: i32, cx: &mut Context<Self>) {
        if let Some(session) = self.session(id) {
            let mode = session.mode();
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let key = if delta > 0 { b'A' } else { b'B' };
                let prefix = if mode.contains(TermMode::APP_CURSOR) {
                    b'O'
                } else {
                    b'['
                };
                session.input([27, prefix, key].repeat(delta.unsigned_abs().min(10) as usize));
            } else {
                session.scroll(Scroll::Delta(delta));
            }
            cx.notify();
        }
    }
}

// 只读当前项目自身的 HEAD；兼容 .git 是文件的 linked worktree，不执行仓库脚本。
fn git_head(dir: &Path) -> Option<String> {
    use std::io::Read;
    fn read(file: &Path) -> Option<String> {
        let mut text = String::new();
        std::fs::File::open(file)
            .ok()?
            .take(4096)
            .read_to_string(&mut text)
            .ok()?;
        Some(text.trim().to_string())
    }
    let git = dir.join(".git");
    let git = if git.is_file() {
        dir.join(read(&git)?.strip_prefix("gitdir: ")?)
    } else {
        git
    };
    let head = read(&git.join("HEAD"))?;
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        Some(branch.to_owned())
    } else if head.len() >= 8 && head.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(head[..8].to_string())
    } else {
        None
    }
}

/// 远程标签不属于任何本机项目，选中后直接显示；本机标签须与侧栏所选项目一致。
fn shows_tab(remote: bool, owner: u64, project: Option<u64>) -> bool {
    remote || Some(owner) == project
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_tab_shows_without_a_matching_local_project() {
        // 远程标签的项目号固定为 0，侧栏此时仍停在某个本机项目上，或一个项目都没有。
        assert!(shows_tab(true, 0, Some(42)));
        assert!(shows_tab(true, 0, None));
        assert!(shows_tab(false, 42, Some(42)));
        assert!(!shows_tab(false, 42, Some(7)));
        assert!(!shows_tab(false, 42, None));
    }

    #[test]
    fn reads_normal_and_linked_worktree_heads() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let git = dir.join(".git");
        std::fs::create_dir(&git)?;
        std::fs::write(git.join("HEAD"), "ref: refs/heads/feature/中文\n")?;
        assert_eq!(git_head(dir).as_deref(), Some("feature/中文"));
        let linked = dir.join("checkout");
        std::fs::create_dir(&linked)?;
        std::fs::write(linked.join(".git"), "gitdir: ../.git\n")?;
        std::fs::write(
            git.join("HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )?;
        assert_eq!(git_head(&linked).as_deref(), Some("01234567"));
        Ok(())
    }
}
