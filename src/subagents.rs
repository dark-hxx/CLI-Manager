//! 一个主标签最多拥有一个只读子代理窗格。子任务没有 PTY，不加入普通标签/项目布局。
pub(crate) mod bridge;
mod conversation;
mod discovery;
mod estimate;
pub(crate) use estimate::CompositionState;
mod hooks;
mod lifecycle;
pub(crate) use hooks::legacy as hook_compat;
mod parse;
pub(crate) mod setup;
mod spending;
mod view;

use crate::{
    model::Tool,
    workspace::{Page, Workspace},
};
use conversation::Conversation;
pub(crate) use conversation::markdown_with;
use discovery::{Child, Listing};
pub(crate) use discovery::{
    MAX_GENERATIONS, Source, extra_live, locate, native_filename, oversized_parent, valid_live_id,
    verified_parent,
};
use gpui::{Context, ScrollHandle};
use parse::Transcript;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

// 真实终端 ID 从 1 开始；历史页只在预览期间持有此项。
const HISTORY: u64 = 0;
const PENDING: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct Agents {
    panes: HashMap<u64, Pane>,
    pub(crate) setup_busy: bool,
    primary: [Option<setup::Report>; 2],
    primary_callbacks: [Option<bridge::diagnostic::Snapshot>; 2],
    primary_paths: [bool; 2],
    primary_notes: [bool; 2],
    primary_distro_menu: Option<usize>,
    bridge_revision: u64,
    checking: bool,
    channels: HashMap<u64, (Tool, bridge::Bridge)>,
    // 键盘输入只有一个去向。各窗格的阅读位置和扫描生命周期不随焦点切换。
    reader: Option<u64>,
    pub(crate) reading: bool,
    estimate: Option<estimate::Estimate>,
    breakdown: Option<estimate::Breakdown>,
    spending: Option<estimate::Spending>,
    sampled: Option<estimate::Target>,
    refresh: Option<async_channel::Sender<()>>,
}

struct Pane {
    lifetime: Arc<()>,
    resume: Option<async_channel::Sender<()>>,
    revision: u64,
    rescan: Instant,
    source: Source,
    remote_log: Option<Arc<std::sync::RwLock<crate::remote::RemoteLogBuffer>>>,
    remote_comp_cursor: Arc<std::sync::Mutex<crate::remote::RemoteLogCursor>>,
    linked_manually: bool,
    items: Vec<Child>,
    selected: Option<String>,
    snapshot: Option<(Child, Transcript)>,
    conversation: Conversation,
    saved: HashMap<String, Conversation>,
    open: bool,
    loading: bool,
    error: bool,
    limited: bool,
    vertical: bool,
    // 主终端占比，左右和上下分别记忆。窄窗自动堆叠不改动宽窗比例。
    terminal_percent: [f32; 2],
    scroll: ScrollHandle,
    after: SystemTime,
    check: Instant,
    until: Instant,
    closing: HashMap<String, Instant>,
    close_timer: Option<(Instant, gpui::Task<()>)>,
    dismissed: Arc<HashSet<String>>,
    pending: HashMap<String, Instant>,
    stopped: HashSet<String>,
    roles: HashMap<String, String>,
    requested: Option<String>,
}

impl Pane {
    fn new(source: Source, manual: bool) -> Self {
        let now = Instant::now();
        Self {
            lifetime: Arc::new(()),
            resume: None,
            revision: 0,
            rescan: now,
            source,
            remote_log: None,
            remote_comp_cursor: Arc::default(),
            linked_manually: manual,
            items: Vec::new(),
            selected: None,
            snapshot: None,
            conversation: Conversation::default(),
            saved: HashMap::new(),
            open: manual,
            loading: true,
            error: false,
            limited: false,
            vertical: false,
            terminal_percent: [50.; 2],
            scroll: ScrollHandle::new(),
            after: SystemTime::now(),
            check: now,
            until: now + PENDING,
            closing: HashMap::new(),
            close_timer: None,
            dismissed: Arc::default(),
            pending: HashMap::new(),
            stopped: HashSet::new(),
            roles: HashMap::new(),
            requested: None,
        }
    }

    fn selected(&self) -> Option<&Child> {
        let id = self.selected.as_deref()?;
        self.items.iter().find(|item| item.id == id)
    }

    fn ended(&self, item: &Child) -> bool {
        item.ended || self.stopped.contains(&item.id) || self.closing.contains_key(&item.id)
    }

    fn switch(&mut self, selected: Option<String>) {
        // 只为当前任务保留正文和虚拟列表，切回时用消息键恢复阅读位置。
        if let Some(old) = self.selected.take() {
            let mut previous = std::mem::take(&mut self.conversation);
            previous.park();
            self.saved.insert(old, previous);
        }
        self.conversation = selected
            .as_ref()
            .and_then(|key| self.saved.remove(key))
            .unwrap_or_default();
        self.selected = selected;
        self.snapshot = None;
    }

    fn select(&mut self, id: &str) -> bool {
        let Some(index) = self.items.iter().position(|child| child.id == id) else {
            return false;
        };
        if self.selected.as_deref() != Some(id) {
            self.switch(Some(id.to_owned()));
            self.refresh();
        }
        self.scroll.scroll_to_item(index);
        true
    }

    fn refresh(&mut self) {
        self.revision += 1;
        self.error = false;
        self.check = Instant::now();
        self.until = self.check + PENDING;
        self.loading = true;
    }

    // CLI 可能在首次提问后才创建日志，此时启动时的查找窗口或已过期。
    fn relink(&mut self) {
        if !self.linked_manually && self.source.file.as_os_str().is_empty() {
            self.refresh();
        }
    }

    fn signal(&mut self, id: &str, stop: bool) {
        let now = Instant::now();
        if stop {
            // 无 Start 也无转录的孤立 Stop 不应参与下一批任务的发现。
            if self.pending.contains_key(id) || self.items.iter().any(|c| c.id == id) {
                self.stopped.insert(id.to_owned());
            }
            if self.requested.as_deref() == Some(id) {
                self.requested = None;
            }
        } else {
            self.revision += 1;
            self.stopped.remove(id);
            self.closing.remove(id);
            if self.dismissed.contains(id) {
                Arc::make_mut(&mut self.dismissed).remove(id);
            }
            if let Some(child) = self.items.iter_mut().find(|c| c.id == id) {
                child.ended = false;
            }
            if self.pending.len() < 128 {
                self.pending.insert(id.to_owned(), now + PENDING);
            }
            self.requested = Some(id.to_owned());
            self.until = now + PENDING;
        }
        self.check = now;
        self.rescan = now;
    }

    fn hide(&mut self) {
        self.revision += 1;
        self.open = false;
        self.loading = false;
        self.snapshot = None;
        self.conversation = Conversation::default();
        self.saved.clear();
        self.scroll = ScrollHandle::new();
        self.check = Instant::now();
        self.until = self.check;
        self.pending.clear();
        self.selected = None;
        self.requested = None;
        self.after = SystemTime::now();
    }

    fn pause(&mut self) -> async_channel::Receiver<()> {
        let (resume, wait) = async_channel::bounded(1);
        self.resume = Some(resume);
        wait
    }

    fn wants_scan(&self, now: Instant, auto_split: bool, visible: bool) -> bool {
        // 切走工作区后，只为待定位的主日志或有启动信号、尚无正文的任务保留有限窗口。
        // 已经展示的转录在不可见时不持续轮询。
        (visible && self.open)
            || (!self.linked_manually
                && now < self.until
                && self.source.file.as_os_str().is_empty())
            || (auto_split && now < self.until && (visible || self.requested.is_some()))
    }

    fn scan(&mut self, now: Instant, live: bool) -> Option<Scan> {
        if self.resume.take().is_some() {
            self.check = now;
            self.rescan = now;
        }
        if now >= self.until {
            self.requested = None;
        }
        if now < self.check || (!self.loading && !live) || (!self.open && now >= self.until) {
            return None;
        }
        // 不从 GPUI 线程读文件；每个父会话的读取串行，隐藏时不轮询正文。
        self.check = now
            + if self.open && self.snapshot.is_some() && !self.error {
                Duration::from_millis(420)
            } else {
                Duration::from_secs(4)
            };
        let cached = if !self.loading && !self.error && now < self.rescan && self.snapshot.is_some()
        {
            Some(Listing {
                items: self.items.clone(),
                limited: self.limited,
            })
        } else {
            self.rescan = now + Duration::from_secs(5);
            if self.requested.is_some() {
                self.check = now + Duration::from_millis(1350);
            }
            None
        };
        self.pending.retain(|_, until| now < *until);
        // 缓存扫描只刷新已在列表中的任务，不用再次复制与筛选整批 ID。
        let tracked = if cached.is_none() && !self.linked_manually {
            self.items
                .iter()
                .map(|item| &item.id)
                .chain(self.pending.keys())
                .cloned()
                .collect()
        } else {
            HashSet::new()
        };
        Some(Scan {
            tracked,
            dismissed: self.dismissed.clone(),
            cached,
            revision: self.revision,
            source: self.source.clone(),
            selected: self.selected.clone(),
            requested: self.requested.clone(),
            shown: if self.loading {
                None
            } else {
                self.snapshot.as_ref().map(|(child, _)| child.clone())
            },
            manual: self.linked_manually,
            after: self.after,
        })
    }

    fn accept(
        &mut self,
        revision: u64,
        result: std::io::Result<Update>,
        delay: Option<Duration>,
    ) -> bool {
        if self.revision != revision {
            return false;
        }
        let was_loading = self.loading;
        self.loading = false;
        let Ok(mut update) = result else {
            if self.open && (!self.error || was_loading) {
                self.error = true;
                self.snapshot = None;
                return true;
            }
            return false;
        };
        // 按首次出现顺序保留标签位置；有新输出只更新内容，不把标签移到鼠标下。
        update.listing.items.sort_by_key(|child| {
            self.items
                .iter()
                .position(|old| old.id == child.id)
                .unwrap_or(usize::MAX)
        });
        let switched = self.selected != update.selected;
        let changed = self.items != update.listing.items
            || was_loading
            || switched
            || update.snapshot.is_some()
            || self.error
            || self.limited != update.listing.limited;
        self.source = update.source;
        self.error = false;
        self.limited = update.listing.limited;
        self.items = update.listing.items;
        for child in &self.items {
            self.pending.remove(&child.id);
        }
        if switched {
            self.switch(update.selected);
        }
        self.saved
            .retain(|id, _| self.items.iter().any(|item| &item.id == id));
        if self
            .items
            .iter()
            .any(|c| Some(&c.id) == self.requested.as_ref())
        {
            self.requested = None;
        }
        if let Some((child, transcript)) = update.snapshot {
            if !transcript.messages.is_empty() {
                self.open = true;
            }
            self.snapshot = Some((child, transcript));
            self.conversation.appended();
        }
        self.schedule_close(Instant::now(), delay);
        changed
    }
}

impl Agents {
    pub(crate) fn resize(&mut self, id: u64, vertical: bool, percent: f32) {
        if id != HISTORY
            && let Some(pane) = self.panes.get_mut(&id).filter(|pane| pane.open)
        {
            pane.terminal_percent[usize::from(vertical)] = percent.clamp(20., 80.);
        }
    }

    pub(crate) fn linked_source(&self, tab: u64) -> Option<&Source> {
        let source = &self.panes.get(&tab)?.source;
        (!source.file.as_os_str().is_empty()).then_some(source)
    }

    // 用户关联的历史只是阅读目标，并非该进程正在使用的 CLI 会话。
    pub(crate) fn live_source(&self, tab: u64) -> Option<&Source> {
        if self.panes.get(&tab)?.linked_manually {
            return None;
        }
        self.linked_source(tab)
    }

    /// Active native session identifier for both local and remote tabs.
    pub(crate) fn live_parent(&self, tab: u64) -> Option<String> {
        let pane = self.panes.get(&tab)?;
        if let Some(ref rlog) = pane.remote_log {
            let p = rlog.read().ok()?.native_parent.clone();
            return (!p.is_empty()).then_some(p);
        }
        self.live_source(tab).map(|s| s.parent.clone())
    }

    // 已收到托管 Hook 会话 ID、但后台尚未完成磁盘定位的主来源。
    pub(crate) fn pending_live_source(&self, tab: u64) -> Option<&Source> {
        let pane = self.panes.get(&tab)?;
        (!pane.linked_manually && pane.source.file.as_os_str().is_empty()).then_some(&pane.source)
    }

    /// 有人正等着这份记录：最多再过片刻就找下一次，不等常规间隔。仍受定位窗口限制。
    pub(crate) fn hurry(&mut self, tab: u64) {
        if let Some(pane) = self.panes.get_mut(&tab)
            && pane.source.file.as_os_str().is_empty()
        {
            pane.check = pane.check.min(Instant::now() + Duration::from_millis(600));
        }
    }

    pub(crate) fn relink(&mut self, tab: u64) -> bool {
        let Some(pane) = self.panes.get_mut(&tab) else {
            return false;
        };
        if !pane.linked_manually && pane.source.file.as_os_str().is_empty() {
            pane.relink();
            return true;
        }
        false
    }

    pub(crate) fn shutdown(&mut self) {
        self.channels.clear();
        self.panes.clear();
        self.reader = None;
        self.reading = false;
        self.estimate = None;
        self.breakdown = None;
        self.spending = None;
    }

    pub(crate) fn close(&mut self, id: u64) {
        self.channels.remove(&id);
        self.remove(id);
    }

    fn remove(&mut self, id: u64) {
        self.panes.remove(&id);
        self.release_reader(id);
    }

    fn read(&mut self, id: u64) {
        if self.panes.get(&id).is_some_and(|pane| pane.open) {
            self.reader = Some(id);
            self.reading = true;
        }
    }

    fn release_reader(&mut self, id: u64) {
        if self.reader == Some(id) {
            self.reader = None;
            self.reading = false;
        }
    }

    fn wake_scanners(&self, enabled: impl Fn(u64) -> bool) {
        for (&id, pane) in &self.panes {
            if let Some(resume) = &pane.resume
                && enabled(id)
            {
                let _ = resume.try_send(());
            }
        }
    }

    pub(crate) fn clear_history(&mut self) {
        self.remove(HISTORY);
    }

    pub(crate) fn forget_source(&mut self, tool: Tool) {
        for (kind, bridge) in self.channels.values_mut() {
            if *kind == tool {
                bridge.native_transcript = false;
            }
        }
        self.panes.retain(|_, pane| pane.source.tool != tool);
        if let Some(id) = self.reader
            && !self.panes.contains_key(&id)
        {
            self.release_reader(id);
        }
    }

    pub(crate) fn forget_wsl(&mut self, tool: Tool, distro: &str) {
        self.panes.retain(|_, pane| {
            pane.source.tool != tool
                || !crate::wsl::unc(&pane.source.root)
                    .is_some_and(|(name, _)| name.eq_ignore_ascii_case(distro))
        });
        if let Some(id) = self.reader
            && !self.panes.contains_key(&id)
        {
            self.release_reader(id);
        }
    }

    pub(crate) fn history_open(&self) -> bool {
        self.panes.contains_key(&HISTORY)
    }
}

struct Scan {
    tracked: HashSet<String>,
    dismissed: Arc<HashSet<String>>,
    source: Source,
    selected: Option<String>,
    requested: Option<String>,
    shown: Option<Child>,
    cached: Option<Listing>,
    revision: u64,
    manual: bool,
    after: SystemTime,
}

struct Update {
    source: Source,
    listing: Listing,
    selected: Option<String>,
    snapshot: Option<(Child, Transcript)>,
}

impl Scan {
    fn run(mut self, current: impl Fn() -> bool) -> std::io::Result<Update> {
        let source = &mut self.source;
        if source.file.as_os_str().is_empty() {
            *source = discovery::locate(
                source.tool,
                &source.root,
                &source.cwd,
                &source.parent,
                &current,
            )?;
        }
        let discover = self.cached.is_none();
        let mut listing = if let Some(mut known) = self.cached {
            if let Some(item) = known
                .items
                .iter_mut()
                .find(|item| Some(&item.id) == self.selected.as_ref())
            {
                discovery::refresh(source, item)?;
            }
            known
        } else {
            discovery::discover(source, &current)?
        };
        // 文件时间只用于发现正在运行的任务。旧日志补写、续聊或刷新不能复活已结束标签。
        if discover && !self.manual {
            listing.items.retain(|item| {
                !self.dismissed.contains(&item.id)
                    && (self.tracked.contains(&item.id)
                        || self.requested.as_ref() == Some(&item.id)
                        || (!item.ended && item.modified >= self.after))
            });
        }
        let position = |id: &Option<String>| {
            listing
                .items
                .iter()
                .position(|c| Some(&c.id) == id.as_ref())
        };
        let mut index = position(&self.selected)
            .or_else(|| position(&self.requested))
            .unwrap_or_default();
        let mut selected = None;
        let mut snapshot = None;
        // 探针可能只看到继承的记录。等待自动打开时，不能让这样的候选挡住有消息的其他任务。
        while let Some(child) = listing.items.get(index) {
            if !current() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            if self.shown.as_ref() == Some(child) {
                selected = Some(child.id.clone());
                break;
            }
            let (head, body, cut) = discovery::read(source, child)?;
            let mut transcript = parse::parse(source.tool, &child.id, &child.parent, &head, &body);
            if !self.manual && self.shown.is_none() && transcript.messages.is_empty() {
                listing.items.remove(index);
                index = 0;
                continue;
            }
            selected = Some(child.id.clone());
            transcript.truncated |= cut;
            snapshot = Some((child.clone(), transcript));
            break;
        }
        Ok(Update {
            source: self.source,
            listing,
            selected,
            snapshot,
        })
    }
}

impl Workspace {
    fn agent_owner(&self) -> Option<u64> {
        match self.page {
            Page::Desk => self.current()?.focus,
            Page::Sessions if self.agents.history_open() => Some(HISTORY),
            _ => None,
        }
    }

    fn agent_visible(&self, id: u64) -> bool {
        if id == HISTORY {
            self.page == Page::Sessions && self.agents.history_open()
        } else {
            self.visible(id)
        }
    }

    fn agent_scan_enabled(&self, id: u64) -> bool {
        self.agents.panes.get(&id).is_some_and(|pane| {
            pane.wants_scan(
                Instant::now(),
                self.prefs.appearance.subagent_split,
                self.agent_visible(id),
            ) && (pane.loading || self.tab(id).is_some_and(|tab| tab.live()))
        })
    }

    pub(crate) fn sync_agent_owner(&mut self) {
        if let Some(id) = self.agents.reader
            && (!self.agents.reading || self.agent_owner() != Some(id) || !self.agent_visible(id))
        {
            self.agents.release_reader(id);
        }
        // 可见父窗格和有待确认启动信号的会话按需唤醒，移除窗格会关闭发送端。
        self.agents.wake_scanners(|id| self.agent_scan_enabled(id));
    }

    pub(crate) fn view_agent_history(&mut self, source: Source, cx: &mut Context<Self>) {
        self.watch_agents(HISTORY, source, true, cx);
    }

    pub(crate) fn link_agent_history(&mut self, id: u64, source: Source, cx: &mut Context<Self>) {
        if !self.agent_can_link(id, &source) {
            self.show(
                self.t("终端已变化，请重新关联", "Terminal changed. Link again."),
                cx,
            );
            return;
        }
        self.navigate(Page::Desk, cx);
        self.focus_tab(id, cx);
        self.watch_agents(id, source, true, cx);
        self.refresh_linked_estimate();
    }

    pub(crate) fn agent_can_link(&self, id: u64, source: &Source) -> bool {
        self.tab(id).is_some_and(|t| {
            t.live()
                && (t.tool == source.tool || t.tool.is_shell())
                && self
                    .prefs
                    .project(t.project)
                    .is_some_and(|p| crate::session_history::same_directory(&p.path, &source.cwd))
        }) && self
            .agent_root(id, source.tool)
            .is_some_and(|root| crate::session_history::same_directory(&root, &source.root))
    }

    /// 此标签中的 CLI 写入会话记录的目录。WSL 标签只对应自己的发行版。
    pub(crate) fn agent_root(&self, id: u64, tool: Tool) -> Option<std::path::PathBuf> {
        let tab = self.tab(id)?;
        let project = self.prefs.project(tab.project)?;
        let place = match tab.tool {
            Tool::Wsl => Some(crate::wsl::resolved(&project.path)),
            shell if shell.is_shell() => None,
            _ => crate::wsl::place(project, self.prefs.shell),
        };
        self.prefs.session_sources.root_in(tool, place.as_ref())
    }

    pub(crate) fn watch_remote_agents(
        &mut self,
        id: u64,
        tool: Tool,
        log_buffer: Arc<std::sync::RwLock<crate::remote::RemoteLogBuffer>>,
    ) {
        self.agents.remove(id);
        let source = Source {
            tool,
            root: std::path::PathBuf::new(),
            cwd: std::path::PathBuf::new(),
            parent: String::new(),
            file: std::path::PathBuf::new(),
        };
        let mut pane = Pane::new(source, false);
        pane.remote_log = Some(log_buffer);
        pane.loading = false;
        self.agents.panes.insert(id, pane);
        self.refresh_linked_estimate();
    }

    pub(crate) fn watch_agents(
        &mut self,
        id: u64,
        source: Source,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        self.agents.remove(id);
        let mut pane = Pane::new(source, manual);
        if !manual && let Some((_, channel)) = self.agents.channels.get(&id) {
            // 子任务可能在首批 Hook 到达 UI 前就写完并停止。
            pane.after = channel.started;
        }
        let lifetime = Arc::downgrade(&pane.lifetime);
        self.agents.panes.insert(id, pane);
        cx.notify();
        cx.spawn(async move |view, cx| {
            while lifetime.strong_count() > 0 {
                let Ok((job, wait)) = view.update(cx, |ui, _| {
                    if id != HISTORY && ui.tab(id).is_none() {
                        ui.agents.remove(id);
                        return (None, None);
                    }
                    if !ui.agent_scan_enabled(id) {
                        return (None, ui.agents.panes.get_mut(&id).map(Pane::pause));
                    }
                    let live = ui.tab(id).is_some_and(|t| t.live());
                    let auto_split = ui.prefs.appearance.subagent_split;
                    let visible = ui.agent_visible(id);
                    let job = ui.agents.panes.get_mut(&id).and_then(|pane| {
                        let mut job = pane.scan(Instant::now(), live)?;
                        if !pane.open && (!auto_split || (!visible && pane.requested.is_none())) {
                            // 统计与会话恢复仍须定位主日志；隐藏且无子任务信号时跳过子任务发现和自动展开。
                            job.cached = Some(Listing::default());
                        }
                        Some(job)
                    });
                    (job, None)
                }) else {
                    break;
                };
                if let Some(wait) = wait {
                    if wait.recv().await.is_err() {
                        break;
                    }
                    continue;
                }
                if let Some(job) = job {
                    let key = lifetime.clone();
                    let revision = job.revision;
                    let result = cx
                        .background_executor()
                        .spawn(async move { job.run(|| key.strong_count() > 0) })
                        .await;
                    if lifetime.strong_count() == 0 {
                        break;
                    }
                    if view
                        .update(cx, |ui, cx| {
                            let locating = ui
                                .agents
                                .panes
                                .get(&id)
                                .is_some_and(|pane| pane.source.file.as_os_str().is_empty());
                            if ui.agent_scan_enabled(id) || locating {
                                ui.accept_agent_scan(id, revision, result, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
            }
        })
        .detach();
    }

    fn accept_agent_scan(
        &mut self,
        id: u64,
        revision: u64,
        result: std::io::Result<Update>,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.agents.panes.get_mut(&id) else {
            return;
        };
        if pane.accept(
            revision,
            result,
            self.prefs.appearance.notifications.close_delay(),
        ) {
            cx.notify();
        }
        pane.arm_close_timer(id, cx);
    }
}

pub(crate) use discovery::{antigravity_prompts, locate_named, same_cwd, written_since};

pub(crate) fn locate_live(source: &Source) -> Option<Source> {
    discovery::locate(
        source.tool,
        &source.root,
        &source.cwd,
        &source.parent,
        || true,
    )
    .ok()
}

#[cfg(test)]
mod tests;
