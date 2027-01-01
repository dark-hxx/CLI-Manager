use super::*;
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Point as CellPoint, Side},
    selection::{Selection, SelectionType},
    vte::ansi::{ClearMode, Handler},
};
use gpui::{ClipboardItem, Pixels, Point, ScrollHandle, Size, deferred};
use std::time::Instant;

pub(crate) enum TabMenu {
    Actions(TabActions),
    Close {
        anchor: u64,
        top: bool,
        ids: Vec<u64>,
        opened: Instant,
    },
}

pub(crate) struct TabActions {
    id: u64,
    list: bool,
    origin: Origin,
    split: Option<bool>,
    cursor: Option<usize>,
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Workspan,
    Tab,
    Terminal,
}

#[derive(Clone, PartialEq)]
enum Action {
    Select(u64),
    Close,
    TerminatePlugin,
    Park,
    Rename,
    ToggleAutoTitle,
    ResetAutoTitle,
    Others,
    Left,
    Right,
    New,
    Duplicate,
    ToggleBackground,
    Split(bool),
    Unsplit,
    Swap,
    Separate,
    Detach,
    MoveTo(u64),
    Find,
    Copy,
    Paste,
    SelectAll,
    CopyAll,
    Clear,
    Agents,
    Chat,
    Empty,
    Existing(u64),
    Project(u64),
    Plugin(crate::plugins::Shortcut),
    Back,
}

fn select_output<T: EventListener>(term: &mut Term<T>) {
    let start = CellPoint::new(term.topmost_line(), Column(0));
    let end = CellPoint::new(term.bottommost_line(), term.last_column());
    let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
    selection.update(end, Side::Right);
    term.selection = Some(selection);
}

fn clear_viewport<T: EventListener>(term: &mut Term<T>) {
    // 等价于本地 ESC[2J ESC[H，不把清屏序列写进用户的命令行，也不删除回滚历史。
    term.clear_screen(ClearMode::All);
    term.goto(0, 0);
}

struct Entry {
    action: Action,
    label: String,
    glyph: &'static str,
    enabled: bool,
    separator: bool,
}

impl Entry {
    fn new(action: Action, label: impl Into<String>, glyph: &'static str) -> Self {
        Self {
            action,
            label: label.into(),
            glyph,
            enabled: true,
            separator: false,
        }
    }
    fn group(mut self) -> Self {
        self.separator = true;
        self
    }
    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

fn targets(ids: &[u64], target: u64, action: Action) -> Vec<u64> {
    let Some(i) = ids.iter().position(|&id| id == target) else {
        return vec![];
    };
    match action {
        Action::Left => ids[..i].to_vec(),
        Action::Right => ids[i + 1..].to_vec(),
        Action::Others => ids.iter().copied().filter(|&id| id != target).collect(),
        _ => Vec::new(),
    }
}

impl Workspace {
    pub(crate) fn open_strip_menu(
        &mut self,
        id: u64,
        top: bool,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.open_tab_actions(id, at, if top { Origin::Workspan } else { Origin::Tab }, cx);
    }

    pub(crate) fn open_terminal_menu(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.open_tab_actions(id, at, Origin::Terminal, cx);
    }

    fn open_tab_actions(
        &mut self,
        id: u64,
        at: Point<Pixels>,
        origin: Origin,
        cx: &mut Context<Self>,
    ) {
        if self.tab(id).is_none() {
            return;
        }
        self.popup(0, at, cx);
        if let Some(menu) = &mut self.menu {
            menu.tab = Some(TabMenu::Actions(TabActions {
                id,
                list: false,
                origin,
                split: None,
                cursor: None,
                scroll: ScrollHandle::new(),
            }));
        }
    }

    pub(super) fn open_tab_list(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self
            .current()
            .and_then(|w| w.focus)
            .or_else(|| self.desktop.groups.first()?.focus)
        else {
            return;
        };
        self.open_list(id, Origin::Workspan, at, cx);
    }

    pub(super) fn open_pane_list(&mut self, id: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.open_list(id, Origin::Tab, at, cx);
    }

    fn open_list(&mut self, id: u64, origin: Origin, at: Point<Pixels>, cx: &mut Context<Self>) {
        let cursor = self.strip_ids(id, origin).iter().position(|&tab| tab == id);
        self.open_tab_actions(id, at, origin, cx);
        if let Some(TabMenu::Actions(menu)) = self.menu.as_mut().and_then(|menu| menu.tab.as_mut())
        {
            menu.list = true;
            menu.cursor = cursor;
            if let Some(index) = cursor {
                menu.scroll.scroll_to_item(index);
            }
        }
    }

    fn strip_ids(&self, id: u64, origin: Origin) -> Vec<u64> {
        if origin == Origin::Workspan {
            self.desktop.groups.iter().filter_map(|g| g.focus).collect()
        } else {
            self.desktop
                .leaf(id)
                .map(|l| l.tabs.clone())
                .unwrap_or_default()
        }
    }

    fn tab_entries(&self, menu: &TabActions) -> Vec<Entry> {
        use Action::*;
        if menu.list {
            return self
                .strip_ids(menu.id, menu.origin)
                .into_iter()
                .filter_map(|id| {
                    let tab = self.tab(id)?;
                    let title = self
                        .desktop
                        .group(id)
                        .filter(|w| {
                            menu.origin == Origin::Workspan && (w.composite() || !w.name.is_empty())
                        })
                        .map(Workspan::title)
                        .unwrap_or_else(|| {
                            format!(
                                "#{}  {}  ·  {}",
                                id,
                                self.tab_title(tab),
                                self.tab_tool_label(tab)
                            )
                        });
                    Some(Entry::new(
                        Select(id),
                        title,
                        if menu.id == id { CHECK } else { TERMINAL },
                    ))
                })
                .collect();
        }
        let Some(tab) = self.tab(menu.id) else {
            return vec![];
        };
        let t = |zh, en| self.t(zh, en);
        let available = self.tabs.len() < 32;
        if let Some(vertical) = menu.split {
            let mut items = vec![
                Entry::new(
                    Back,
                    if vertical {
                        t("向下分屏", "Split down")
                    } else {
                        t("向右分屏", "Split right")
                    },
                    BACK,
                ),
                Entry::new(Empty, t("新建空白终端", "New shell"), TERMINAL)
                    .enabled(available)
                    .group(),
            ];
            for peer in self.tabs.iter().filter(|t| t.id != menu.id && !t.parked) {
                items.push(Entry::new(
                    Existing(peer.id),
                    format!(
                        "{}  ·  {} #{}",
                        self.tab_title(peer),
                        self.tab_tool_label(peer),
                        peer.id
                    ),
                    GRID,
                ));
            }
            let mut first = true;
            for &id in &self.prefs.order {
                if let Some(project) = self.prefs.project(id) {
                    let mut entry = Entry::new(
                        Project(id),
                        format!("{}  ·  {}", t("启动", "Launch"), project.name),
                        PLAY,
                    )
                    .enabled(available);
                    if first {
                        entry = entry.group();
                        first = false;
                    }
                    items.push(entry);
                }
            }
            return items;
        }
        let visible = self.strip_ids(menu.id, menu.origin);
        let unlocked = !self.prefs.appearance.splits.locked;
        let group = self.desktop.group(tab.id);
        let composite = menu.origin == Origin::Workspan && group.is_some_and(Workspan::composite);
        let Some(index) = visible.iter().position(|&id| id == menu.id) else {
            return vec![];
        };
        if menu.origin == Origin::Terminal {
            let Some(session) = tab.session() else {
                return vec![];
            };
            let mut entries = vec![
                Entry::new(Copy, t("复制", "Copy"), "").enabled(session.has_selection()),
                Entry::new(Paste, t("粘贴", "Paste"), "").enabled(session.writable()),
                Entry::new(SelectAll, t("全选", "Select All"), ""),
                Entry::new(CopyAll, t("复制全部输出", "Copy All Output"), ""),
                Entry::new(Clear, t("清屏", "Clear Screen"), "").enabled(session.writable()),
                Entry::new(New, t("新建终端", "New Terminal"), "")
                    .group()
                    .enabled(available),
                Entry::new(
                    Close,
                    if tab.is_plugin() {
                        t("断开并关闭标签", "Disconnect and close tab")
                    } else {
                        t("关闭终端", "Close Terminal")
                    },
                    "",
                ),
            ];
            if visible.len() > 1 {
                entries.push(Entry::new(
                    Others,
                    t("关闭其它终端", "Close Other Terminals"),
                    "",
                ));
            }
            if index > 0 {
                entries.push(Entry::new(
                    Left,
                    t("关闭左侧终端", "Close Terminals to the Left"),
                    "",
                ));
            }
            if index + 1 < visible.len() {
                entries.push(Entry::new(
                    Right,
                    t("关闭右侧终端", "Close Terminals to the Right"),
                    "",
                ));
            }
            entries.push(
                Entry::new(Split(false), t("向右分屏", "Split Right"), "")
                    .group()
                    .enabled(unlocked),
            );
            entries
                .push(Entry::new(Split(true), t("向下分屏", "Split Down"), "").enabled(unlocked));
            if let Some(label) = self.chat_toggle_label(tab.id) {
                entries.push(Entry::new(Chat, label, "").group());
            }
            return entries;
        }
        let mut entries = vec![
            Entry::new(
                Close,
                if composite {
                    t("关闭工作区内全部终端", "Close entire workspan")
                } else if tab.is_plugin() {
                    t("断开并关闭标签", "Disconnect and close tab")
                } else {
                    t("关闭当前标签", "Close tab")
                },
                CROSS,
            ),
            Entry::new(Rename, t("重命名", "Rename"), PEN),
            Entry::new(
                Park,
                t("转入后台", "Move to background"),
                crate::style::LAYERS,
            )
            .enabled(tab.live() && !composite),
            Entry::new(Others, t("关闭其他标签", "Close other tabs"), GRID)
                .enabled(visible.len() > 1),
            Entry::new(Left, t("关闭左侧标签", "Close tabs to the left"), BACK).enabled(index > 0),
            Entry::new(Right, t("关闭右侧标签", "Close tabs to the right"), ARROW)
                .enabled(index + 1 < visible.len()),
            Entry::new(New, t("新建终端", "New terminal"), ADD)
                .group()
                .enabled(available),
            Entry::new(Duplicate, t("复制会话", "Duplicate session"), COPY)
                .enabled(available && !tab.is_plugin()),
        ];
        if !composite && !tab.is_plugin() {
            let mut at = 2;
            if tab.title.is_some() && self.prefs.appearance.terminal.auto_tab_title {
                entries.insert(
                    at,
                    Entry::new(
                        ResetAutoTitle,
                        t("恢复自动重命名", "Restore auto-rename"),
                        REFRESH,
                    ),
                );
                at += 1;
            }
            let auto_on = self.prefs.appearance.terminal.auto_tab_title;
            entries.insert(
                at,
                Entry::new(
                    ToggleAutoTitle,
                    if auto_on {
                        t("关闭自动重命名", "Disable auto-rename")
                    } else {
                        t("开启自动重命名", "Enable auto-rename")
                    },
                    if auto_on { CHECK } else { "Sparkles" },
                ),
            );
        }
        if !composite && tab.is_plugin() && tab.live() {
            entries.insert(
                1,
                Entry::new(
                    TerminatePlugin,
                    t("结束插件会话…", "Terminate plugin session…"),
                    STOP,
                )
                .enabled(tab.session().is_some_and(|s| s.writable())),
            );
        }
        if self.has_terminal_background() {
            let label = if self.background_visible(tab.id) {
                t("隐藏背景", "Hide background")
            } else {
                t("显示背景", "Show background")
            };
            entries.push(Entry::new(ToggleBackground, label, PALETTE));
        }
        entries.extend([
            Entry::new(Split(false), t("向右分屏", "Split right"), SPLIT)
                .group()
                .enabled(unlocked),
            Entry::new(Split(true), t("向下分屏", "Split down"), SPLIT_DOWN).enabled(unlocked),
        ]);
        if let Some(w) = group {
            if w.split() {
                entries.push(
                    Entry::new(Swap, t("交换窗格", "Swap panes"), TRANSFER).enabled(unlocked),
                );
                let label = self.prefs.appearance.splits.unsplit_label(self.lang());
                entries.push(Entry::new(Unsplit, label, GRID).enabled(unlocked));
                if !composite {
                    for (i, leaf) in w.leaves().into_iter().enumerate() {
                        if !leaf.tabs.contains(&menu.id)
                            && let Some(active) = self.tab(leaf.active)
                        {
                            entries.push(
                                Entry::new(
                                    MoveTo(leaf.id),
                                    format!(
                                        "{} {} · {}",
                                        t("移动到窗格", "Move to pane"),
                                        i + 1,
                                        self.tab_title(active)
                                    ),
                                    TRANSFER,
                                )
                                .enabled(unlocked),
                            );
                        }
                    }
                }
            }
            if w.composite() && self.prefs.appearance.splits.workspans {
                if composite {
                    entries.push(
                        Entry::new(Separate, t("全部还原为独立标签", "Separate all tabs"), GRID)
                            .enabled(unlocked),
                    );
                } else {
                    entries.push(
                        Entry::new(Detach, t("还原为独立标签", "Detach tab"), GRID)
                            .enabled(unlocked),
                    );
                }
            }
        }
        entries.push(
            Entry::new(Find, t("查找", "Find"), SEARCH)
                .group()
                .enabled(tab.session().is_some()),
        );
        entries.push(
            Entry::new(Copy, t("复制选区", "Copy selection"), COPY)
                .enabled(tab.session().is_some_and(|s| s.has_selection())),
        );
        entries.push(
            Entry::new(Paste, t("粘贴", "Paste"), PASTE)
                .enabled(tab.session().is_some_and(|s| s.writable())),
        );
        if let Some(label) = self.agent_action_label(tab.id) {
            entries.push(Entry::new(Agents, label, BRANCH));
        }
        if let Some(label) = self.chat_toggle_label(tab.id) {
            entries.push(Entry::new(Chat, label, BOT));
        }
        for (i, shortcut) in self
            .plugins
            .commands_at("terminal.context", self.lang())
            .into_iter()
            .enumerate()
        {
            let label = shortcut.title.clone();
            let glyph = shortcut.glyph;
            let entry = Entry::new(Plugin(shortcut), label, glyph).enabled(
                self.workspace_writable() && !self.plugins.busy && self.plugins.preview.is_none(),
            );
            entries.push(if i == 0 { entry.group() } else { entry });
        }
        entries
    }

    pub(crate) fn tab_menu(
        &self,
        menu: &TabMenu,
        at: Point<Pixels>,
        p: Theme,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let menu = match menu {
            TabMenu::Close {
                anchor,
                opened,
                top,
                ids,
            } => {
                return self.close_bubble((*anchor, *top, ids.len()), *opened, viewport, p, cx);
            }
            TabMenu::Actions(menu) => menu,
        };
        let height = f32::from(viewport.height);
        let p = if menu.list { self.frame_theme() } else { p };
        let entries = self.tab_entries(menu);
        let content = menu.origin == Origin::Terminal && menu.split.is_none();
        let width = if menu.split.is_some() {
            276.
        } else if content {
            if self.lang() == crate::model::Language::Chinese {
                160.
            } else {
                198.
            }
        } else {
            229.
        };
        let list = p
            .floating_menu("tab-context")
            .w(px(if menu.list { 256. } else { width }))
            .max_h(px(if menu.list {
                (height - 90.).clamp(150., 360.)
            } else {
                (height - 46.).max(150.)
            }))
            .track_scroll(&menu.scroll)
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }))
            .children(entries.into_iter().enumerate().map(|(i, entry)| {
                let action = entry.action;
                let danger = !content && action == Action::Close;
                let split = matches!(action, Action::Split(_));
                let plugin = match &action {
                    Action::Plugin(s) => Some((
                        s.name.clone(),
                        format!("{} · {}\n{}", s.name, s.plugin, s.title),
                    )),
                    _ => None,
                };
                let ink = if danger { p.red } else { p.sub };
                let glyph = if plugin.is_some() {
                    p.home(entry.glyph, 14., ink)
                } else {
                    icon(entry.glyph, 14., ink)
                };
                col()
                    .flex_none()
                    .when(entry.separator, |el| {
                        el.child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.menu_separator()))
                    })
                    .child(
                        row()
                            .id(("tab-action", i))
                            .h(px(26.))
                            .rounded(px(6.))
                            .px(px(8.))
                            .gap(px(8.))
                            .text_color(rgb(ink))
                            .when(!entry.enabled, |el| el.opacity(0.4))
                            .when(menu.cursor == Some(i), |el| {
                                el.bg(rgb(p.active)).text_color(rgb(if danger {
                                    p.red
                                } else {
                                    p.text
                                }))
                            })
                            .when(entry.enabled, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(p.hover)).text_color(rgb(if danger {
                                            p.red
                                        } else {
                                            p.text
                                        }))
                                    })
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.run_tab_action(action.clone(), cx)
                                    }))
                            })
                            .when(!entry.glyph.is_empty(), |el| {
                                el.child(glyph.when(!danger, |g| g.opacity(0.75)))
                            })
                            .child(
                                div()
                                    .text_size(gpui::rems(12. / 16.))
                                    .line_height(gpui::rems(1.))
                                    .flex_1()
                                    .truncate()
                                    .child(entry.label),
                            )
                            .when_some(plugin, |el, (name, tip)| {
                                el.tooltip(p.tip(tip))
                                    .child(text(name, 11., p.muted).max_w(px(74.)).truncate())
                            })
                            .when(split, |el| el.child(icon(CHEVRON, 12., p.muted))),
                    )
            }));
        let anchor = if menu.list && menu.origin == Origin::Workspan {
            let bounds = self.tab_scroll.bounds();
            let right = bounds.right() + px(2. * (BUTTON_WIDTH + BUTTON_GAP));
            if self.prefs.workspace_layout.tabs_bottom {
                anchored()
                    .anchor(gpui::Anchor::BottomRight)
                    .position(point(right, bounds.top() - px(4.)))
            } else {
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .position(point(right, bounds.bottom() + px(4.)))
            }
        } else {
            anchored().position(at)
        };
        deferred(anchor.snap_to_window_with_margin(px(7.)).child(list))
            .with_priority(1)
            .into_any_element()
    }

    pub(crate) fn tab_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref().and_then(|m| m.tab.as_ref()) else {
            return;
        };
        let TabMenu::Actions(menu) = menu else {
            match key {
                "escape" => self.answer_tab_close(false, cx),
                "enter" => self.answer_tab_close(true, cx),
                _ => {}
            }
            return;
        };
        let entries = self.tab_entries(menu);
        if entries.is_empty() || (key == "escape" && menu.split.is_none()) {
            self.menu = None;
            cx.notify();
            return;
        }
        match key {
            "escape" | "left" if menu.split.is_some() => self.run_tab_action(Action::Back, cx),
            "enter" | "right" => {
                if let Some(entry) = menu.cursor.and_then(|i| entries.get(i))
                    && entry.enabled
                    && (key == "enter" || matches!(entry.action, Action::Split(_)))
                {
                    self.run_tab_action(entry.action.clone(), cx);
                }
            }
            "up" | "down" => {
                let n = entries.len();
                let step = if key == "up" { n - 1 } else { 1 };
                let start = menu.cursor.unwrap_or(if key == "up" { 0 } else { n - 1 });
                if let Some(next) = (1..=n)
                    .map(|d| (start + d * step) % n)
                    .find(|&i| entries[i].enabled)
                    && let Some(TabMenu::Actions(menu)) =
                        self.menu.as_mut().and_then(|m| m.tab.as_mut())
                {
                    menu.cursor = Some(next);
                    menu.scroll.scroll_to_item(next);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn run_tab_action(&mut self, action: Action, cx: &mut Context<Self>) {
        use Action::*;
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        let Some(TabMenu::Actions(details)) = &mut menu.tab else {
            return;
        };
        let id = details.id;
        let vertical = details.split.unwrap_or(false);
        cx.notify();
        let Some(tab) = self.tab(id).filter(|t| !t.parked) else {
            return;
        };
        if details.origin == Origin::Terminal && self.active() != Some(id) {
            return;
        }
        if matches!(
            action,
            Split(_)
                | Unsplit
                | Swap
                | Separate
                | Detach
                | MoveTo(_)
                | Existing(_)
                | Empty
                | Project(_)
        ) && self.prefs.appearance.splits.locked
        {
            self.layout_locked(cx);
            return;
        }
        if !self
            .tab_entries(details)
            .iter()
            .any(|entry| entry.action == action && entry.enabled)
        {
            return;
        }
        let top = details.origin == Origin::Workspan;
        let pane = self.desktop.leaf(id).map(|l| l.id);
        let tool = tab.tool;
        let title = self.tab_title(tab);
        let alias = tab.title.clone();
        let run_startup = tab.run_startup;
        match action {
            Plugin(shortcut) => self.invoke_plugin(shortcut, cx),
            Select(target) => {
                if self.tab(target).is_some_and(|tab| !tab.parked) {
                    self.select_tab(target, cx);
                }
            }
            Split(_) | Back => {
                details.split = if let Split(down) = action {
                    Some(down)
                } else {
                    None
                };
                details.cursor = None;
                details.scroll = ScrollHandle::new();
                self.menu = Some(menu);
            }
            Close => self.close_strip_item(id, top, cx),
            TerminatePlugin => self.ask(crate::workspace::Confirm::TerminatePlugin(id), cx),
            Park => self.park_tab(id, cx),
            Rename => {
                if let Some(w) = self
                    .desktop
                    .group(id)
                    .filter(|w| top && (w.composite() || !w.name.is_empty()))
                {
                    let group = w.id;
                    self.rename_tab(id, w.title(), cx);
                    self.rename_group = Some(group);
                } else {
                    self.rename_tab(id, title, cx);
                }
            }
            ToggleAutoTitle => {
                let next = !self.prefs.appearance.terminal.auto_tab_title;
                self.edit_style(cx, |s| s.auto_tab_title = next);
            }
            ResetAutoTitle => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.title = None;
                    cx.notify();
                }
            }
            Separate => {
                self.desktop.separate(id);
                self.select_tab(id, cx);
            }
            Detach => {
                self.desktop.detach(id, None);
                self.select_tab(id, cx);
            }
            MoveTo(pane) => {
                if self
                    .desktop
                    .group(id)
                    .is_some_and(|w| w.leaves().iter().any(|l| l.id == pane))
                    && self.desktop.place(id, pane, None, None)
                {
                    self.select_tab(id, cx);
                }
            }
            Others | Left | Right => {
                let mut ids = targets(&self.strip_ids(id, details.origin), id, action);
                if top {
                    ids = ids
                        .into_iter()
                        .filter_map(|t| self.desktop.group(t))
                        .flat_map(Workspan::tabs)
                        .collect();
                }
                self.request_strip_close(id, ids, top, cx);
            }
            SelectAll => {
                if let Some(session) = tab.session() {
                    session.end_input_selection();
                    select_output(&mut session.term.lock());
                }
            }
            CopyAll => {
                let Some(session) = tab.session() else { return };
                let mut output = session.text();
                output.truncate(output.trim_end().len());
                if output.is_empty() {
                    self.show(self.t("暂无终端输出", "No terminal output"), cx);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(output));
                    self.show(self.t("已复制全部输出", "All output copied"), cx);
                }
            }
            Clear => {
                if let Some(session) = tab.session().filter(|s| !s.done()) {
                    clear_viewport(&mut session.term.lock());
                    if !session.input(vec![0x0c]) {
                        self.show(self.t("无法通知终端重绘", "Terminal redraw failed"), cx);
                    }
                }
            }
            Copy if details.origin == Origin::Terminal => self.copy_and_clear(cx),
            ToggleBackground => self.toggle_background(id, cx),
            Existing(peer) => self.pair_tabs(id, peer, vertical, cx),
            Empty | Project(_) => {
                if let Project(project) = action {
                    self.choose(project, cx);
                } else {
                    self.select_tab(id, cx);
                }
                let before = self.tabs.len();
                if action == Empty {
                    self.new_shell(cx);
                } else {
                    self.launch_project(cx);
                }
                if let Some(new) = self.tabs.get(before) {
                    self.pair_tabs(id, new.id, vertical, cx);
                }
            }
            _ => {
                self.select_tab(id, cx);
                match action {
                    New | Duplicate => {
                        let before = self.tabs.len();
                        if action == New {
                            self.new_shell(cx);
                        } else if run_startup && tool == self.default_tool() {
                            self.launch_project(cx)
                        } else {
                            self.launch(tool, false, cx)
                        }
                        if let Some(new) = self.tabs.get_mut(before) {
                            if action == Duplicate {
                                new.title = alias;
                            }
                            if !top && let Some(pane) = pane {
                                let created = new.id;
                                self.desktop.place(created, pane, None, None);
                                self.select_tab(created, cx);
                            }
                        }
                    }
                    Unsplit => self.merge_pane(id, cx),
                    Swap => self.desktop.swap(id),
                    Find => self.open_find(cx),
                    Copy => self.copy(cx),
                    Paste => self.paste(cx),
                    Agents => self.toggle_agents(id, cx),
                    Chat => self.toggle_chat(id, cx),
                    _ => unreachable!(),
                }
            }
        }
    }
}

#[test]
fn batch_close_uses_visual_order_and_rejects_a_stale_target() {
    let tabs = [9, 4, 1, 7];
    assert_eq!(targets(&tabs, 4, Action::Left), [9]);
    assert_eq!(targets(&tabs, 4, Action::Right), [1, 7]);
    assert_eq!(targets(&tabs, 4, Action::Others), [9, 1, 7]);
    assert!(targets(&tabs, 6, Action::Others).is_empty());
}

#[test]
fn select_output_includes_scrollback_and_clear_only_resets_the_viewport() {
    use alacritty_terminal::{
        event::VoidListener, index::Line, term::Config, vte::ansi::Processor,
    };
    let size = crate::terminal::Size {
        cols: 8,
        rows: 2,
        ..crate::terminal::Size::INITIAL
    };
    let mut term = Term::new(Config::default(), &size, VoidListener);
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, "前文\r\nabcdefghij\r\n最后".as_bytes());
    assert!(term.history_size() > 0);
    select_output(&mut term);
    assert_eq!(
        term.selection_to_string().as_deref(),
        Some("前文\nabcdefghij\n最后")
    );
    clear_viewport(&mut term);
    assert_eq!(term.grid().cursor.point, CellPoint::new(Line(0), Column(0)));
    assert!(term.selection.is_none());
    assert_eq!(term.grid()[Line(0)][Column(0)].c, ' ');
    assert_eq!(term.grid()[term.topmost_line()][Column(0)].c, '前');
}
