//! 一个主标签最多拥有一个只读子代理窗格。子任务没有 PTY，不加入普通标签/项目布局。
pub(crate) mod bridge;
mod conversation;
mod discovery;
mod estimate;
mod hooks;
mod parse;
pub(crate) mod setup;
mod view;

use crate::{
    model::Tool,
    workspace::{Page, Workspace},
};
use conversation::Conversation;
pub(crate) use conversation::{markdown, markdown_with_search};
use discovery::{Child, Listing};
pub(crate) use discovery::{MAX_GENERATIONS, Source, native_filename, verified_parent};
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
    primary_paths: [bool; 2],
    primary_notes: [bool; 2],
    bridge_revision: u64,
    checking: bool,
    channels: HashMap<u64, (Tool, bridge::Bridge)>,
    owner: Option<u64>,
    pub(crate) reading: bool,
    conversation: Conversation,
    estimate: Option<estimate::Estimate>,
    refresh: Option<async_channel::Sender<()>>,
}

struct Pane {
    lifetime: Arc<()>,
    revision: u64,
    rescan: Instant,
    source: Source,
    linked_manually: bool,
    items: Vec<Child>,
    selected: Option<String>,
    snapshot: Option<(Child, Transcript)>,
    manual: bool,
    open: bool,
    loading: bool,
    error: bool,
    limited: bool,
    vertical: bool,
    scroll: ScrollHandle,
    after: SystemTime,
    check: Instant,
    until: Instant,
    closing: Option<Instant>,
    stopped: HashSet<String>,
    roles: HashMap<String, String>,
    requested: Option<String>,
}

impl Pane {
    fn new(source: Source, manual: bool) -> Self {
        let now = Instant::now();
        Self {
            lifetime: Arc::new(()),
            revision: 0,
            rescan: now,
            source,
            linked_manually: manual,
            items: Vec::new(),
            selected: None,
            snapshot: None,
            manual,
            open: manual,
            loading: true,
            error: false,
            limited: false,
            vertical: false,
            scroll: ScrollHandle::new(),
            after: SystemTime::now(),
            check: now,
            until: now + PENDING,
            closing: None,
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
        item.ended || self.stopped.contains(&item.id)
    }

    fn select(&mut self, id: String) {
        self.manual = true;
        self.closing = None;
        if self.selected.as_ref() != Some(&id) {
            self.snapshot = None;
            self.selected = Some(id);
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        self.revision += 1;
        self.error = false;
        self.check = Instant::now();
        self.until = self.check + PENDING;
        self.loading = true;
    }

    fn schedule_close(&mut self, now: Instant) {
        if self.open
            && !self.manual
            && !self.items.is_empty()
            && self.items.iter().all(|item| self.ended(item))
        {
            self.closing.get_or_insert(now);
        } else {
            self.closing = None;
        }
    }

    fn signal(&mut self, id: &str, stop: bool) {
        let now = Instant::now();
        if stop {
            if self.stopped.len() < 128 {
                self.stopped.insert(id.to_owned());
            }
            if self.requested.as_deref() == Some(id) {
                self.requested = None;
            }
        } else {
            self.stopped.remove(id);
            self.requested = Some(id.to_owned());
            self.closing = None;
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
        self.check = Instant::now();
        self.until = self.check;
        self.closing = None;
        self.manual = false;
        self.selected = None;
        self.requested = None;
        self.after = SystemTime::now();
    }

    fn scan(&mut self, now: Instant, live: bool) -> Option<Scan> {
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
        Some(Scan {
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
            manual: self.manual,
            after: self.after,
        })
    }

    fn accept(
        &mut self,
        revision: u64,
        result: std::io::Result<Update>,
        conversation: &mut Conversation,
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
        let previous = self.selected.take();
        let changed = self.items != update.listing.items
            || was_loading
            || self.error
            || self.limited != update.listing.limited;
        self.source = update.source;
        self.error = false;
        self.limited = update.listing.limited;
        self.items = update.listing.items;
        self.selected = update.selected;
        if self
            .items
            .iter()
            .any(|c| Some(&c.id) == self.requested.as_ref())
        {
            self.requested = None;
        }
        if previous != self.selected {
            self.snapshot = None;
            *conversation = Conversation::default();
        }
        if let Some((child, transcript)) = update.snapshot {
            if !transcript.messages.is_empty() {
                self.open = true;
            }
            self.snapshot = Some((child, transcript));
            conversation.appended();
        }
        self.schedule_close(Instant::now());
        changed || previous != self.selected
    }
}

impl Agents {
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

    pub(crate) fn shutdown(&mut self) {
        self.channels.clear();
        self.panes.clear();
        self.estimate = None;
    }

    pub(crate) fn close(&mut self, id: u64) {
        self.channels.remove(&id);
        self.remove(id);
    }

    fn remove(&mut self, id: u64) {
        self.panes.remove(&id);
        if self.owner == Some(id) {
            self.reading = false;
            self.owner = None;
            self.conversation = Conversation::default();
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
        if self
            .owner
            .is_some_and(|owner| !self.panes.contains_key(&owner))
        {
            self.owner = None;
            self.reading = false;
            self.conversation = Conversation::default();
        }
    }

    pub(crate) fn history_open(&self) -> bool {
        self.panes.contains_key(&HISTORY)
    }
}

struct Scan {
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
        // 续聊、手动收起、延迟结束之后，历史子会话不能自己重新抢占一半窗口。
        if !self.manual {
            listing.items.retain(|item| {
                item.modified >= self.after
                    || self.requested.as_ref() == Some(&item.id)
                    || self.selected.as_ref() == Some(&item.id)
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

    fn active_transcript(&self) -> Option<&Transcript> {
        let pane = self.agents.panes.get(&self.agent_owner()?)?;
        pane.snapshot.as_ref().map(|(_, t)| t)
    }

    pub(crate) fn sync_agent_owner(&mut self) {
        let id = self
            .agent_owner()
            .filter(|id| self.agents.panes.get(id).is_some_and(|pane| pane.open));
        if id != self.agents.owner {
            self.agents.reading = false;
            self.agents.owner = id;
            self.agents.conversation = Conversation::default();
        }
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
                && t.ssh.is_none()
                && (t.tool == source.tool || (t.tool.is_shell() && t.tool != Tool::Wsl))
                && self
                    .prefs
                    .project(t.project)
                    .is_some_and(|p| crate::session_history::same_directory(&p.path, &source.cwd))
        }) && self.prefs.session_sources.get(source.tool) == Some(source.root.as_path())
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
                let step = view.update(cx, |ui, cx| ui.next_agent_scan(id, cx));
                let Ok(step) = step else { break };
                if let Some(job) = step {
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
                            if ui.agent_owner() == Some(id) {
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

    fn next_agent_scan(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Scan> {
        if id != HISTORY && self.tab(id).is_none() {
            self.agents.remove(id);
            return None;
        }
        if self.agent_owner() != Some(id) {
            return None;
        }
        let live = self.tab(id).is_some_and(|t| t.live());
        let pane = self.agents.panes.get_mut(&id)?;
        let now = Instant::now();
        if let Some(delay) = self.prefs.appearance.notifications.close_delay()
            && pane
                .closing
                .is_some_and(|since| now.duration_since(since) >= delay)
            && pane.requested.is_none()
        {
            pane.hide();
            cx.notify();
        }
        if !pane.open && !self.prefs.appearance.subagent_split {
            return None;
        }
        pane.scan(now, live)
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
        if pane.accept(revision, result, &mut self.agents.conversation) {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
