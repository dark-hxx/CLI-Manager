use super::*;
use gpui::{Pixels, Point, ScrollHandle, Size, deferred};
use std::time::Instant;

pub(crate) enum TabMenu {
    Actions(TabActions),
    Close {
        anchor: u64,
        ids: Vec<u64>,
        opened: Instant,
    },
}

pub(crate) struct TabActions {
    id: u64,
    list: bool,
    split: Option<bool>,
    cursor: Option<usize>,
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Select(u64),
    Close,
    Park,
    Rename,
    Others,
    Left,
    Right,
    New,
    Duplicate,
    ToggleBackground,
    Split(bool),
    Unsplit,
    Swap,
    Find,
    Copy,
    Paste,
    Agents,
    Empty,
    Existing(u64),
    Project(u64),
    Back,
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
    pub(crate) fn open_tab_menu(&mut self, id: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.tab(id).is_none() {
            return;
        }
        self.popup(0, at, cx);
        if let Some(menu) = &mut self.menu {
            menu.tab = Some(TabMenu::Actions(TabActions {
                id,
                list: false,
                split: None,
                cursor: None,
                scroll: ScrollHandle::new(),
            }));
        }
    }

    pub(super) fn open_tab_list(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let focused = self.current().and_then(|layout| layout.focus);
        let visible = self.tabs.iter().filter(|tab| !tab.parked);
        let Some(id) = focused.or_else(|| visible.clone().next().map(|tab| tab.id)) else {
            return;
        };
        let cursor = visible.clone().position(|tab| Some(tab.id) == focused);
        self.open_tab_menu(id, at, cx);
        if let Some(TabMenu::Actions(menu)) = self.menu.as_mut().and_then(|menu| menu.tab.as_mut())
        {
            menu.list = true;
            menu.cursor = cursor;
            if let Some(index) = cursor {
                menu.scroll.scroll_to_item(index);
            }
        }
    }

    fn tab_entries(&self, menu: &TabActions) -> Vec<Entry> {
        use Action::*;
        if menu.list {
            return self
                .tabs
                .iter()
                .filter(|tab| !tab.parked)
                .map(|tab| {
                    Entry::new(
                        Select(tab.id),
                        format!(
                            "#{}  {}  ·  {}",
                            tab.id,
                            self.tab_title(tab),
                            self.prefs.tool_label(tab.tool)
                        ),
                        if self.current().and_then(|layout| layout.focus) == Some(tab.id) {
                            CHECK
                        } else {
                            TERMINAL
                        },
                    )
                })
                .collect();
        }
        let Some(index) = self.tabs.iter().position(|t| t.id == menu.id) else {
            return vec![];
        };
        let tab = &self.tabs[index];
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
                        self.prefs.tool_label(peer.tool),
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
        let visible: Vec<_> = self.tabs.iter().filter(|t| !t.parked).collect();
        let index = visible
            .iter()
            .position(|t| t.id == menu.id)
            .unwrap_or_default();
        let mut entries = vec![
            Entry::new(Close, t("关闭当前标签", "Close tab"), CROSS),
            Entry::new(Rename, t("重命名", "Rename"), PEN),
            Entry::new(
                Park,
                t("转入后台", "Move to background"),
                crate::style::LAYERS,
            )
            .enabled(tab.live()),
            Entry::new(Others, t("关闭其他标签", "Close other tabs"), GRID)
                .enabled(visible.len() > 1),
            Entry::new(Left, t("关闭左侧标签", "Close tabs to the left"), BACK).enabled(index > 0),
            Entry::new(Right, t("关闭右侧标签", "Close tabs to the right"), ARROW)
                .enabled(index + 1 < visible.len()),
            Entry::new(New, t("新建终端", "New terminal"), ADD)
                .group()
                .enabled(available),
            Entry::new(Duplicate, t("复制会话", "Duplicate session"), COPY).enabled(available),
        ];
        if self.has_terminal_background() {
            let label = if self.background_visible(tab.id) {
                t("隐藏背景", "Hide background")
            } else {
                t("显示背景", "Show background")
            };
            entries.push(Entry::new(ToggleBackground, label, PALETTE));
        }
        entries.extend([
            Entry::new(Split(false), t("向右分屏", "Split right"), SPLIT).group(),
            Entry::new(Split(true), t("向下分屏", "Split down"), SPLIT_DOWN),
        ]);
        if self
            .layouts
            .get(&tab.project)
            .is_some_and(|l| l.right.is_some() && l.visible(tab.id))
        {
            entries.push(Entry::new(Swap, t("交换窗格", "Swap panes"), TRANSFER));
            entries.push(Entry::new(Unsplit, t("合并分屏", "Unsplit"), GRID));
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
                .enabled(tab.live() && tab.session().is_some()),
        );
        if let Some(label) = self.agent_action_label(tab.id) {
            entries.push(Entry::new(Agents, label, BRANCH));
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
            TabMenu::Close { anchor, opened, .. } => {
                return self.close_bubble(*anchor, *opened, viewport, p, cx);
            }
            TabMenu::Actions(menu) => menu,
        };
        let height = f32::from(viewport.height);
        let p = if menu.list { self.terminal_theme() } else { p };
        let entries = self.tab_entries(menu);
        let list = col()
            .id("tab-context")
            .w(px(if menu.list {
                256.
            } else if menu.split.is_some() {
                276.
            } else {
                229.
            }))
            .occlude()
            .max_h(px(if menu.list {
                (height - 90.).clamp(150., 360.)
            } else {
                (height - 46.).max(150.)
            }))
            .track_scroll(&menu.scroll)
            .overflow_y_scroll()
            .p(px(5.))
            .rounded_lg()
            .shadow_lg()
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }))
            .children(entries.into_iter().enumerate().map(|(i, entry)| {
                let action = entry.action;
                let ink = if action == Action::Close {
                    p.red
                } else {
                    p.text
                };
                col()
                    .flex_none()
                    .when(entry.separator, |el| {
                        el.child(div().mx(px(5.)).my(px(4.)).h(px(1.)).bg(rgb(p.line)))
                    })
                    .child(
                        row()
                            .id(("tab-action", i))
                            .h(px(29.))
                            .rounded_md()
                            .px(px(9.))
                            .gap(px(9.))
                            .when(!entry.enabled, |el| el.opacity(0.4))
                            .when(menu.cursor == Some(i), |el| el.bg(rgb(p.active)))
                            .when(entry.enabled, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.run_tab_action(action, cx)
                                    }))
                            })
                            .child(p.home(
                                entry.glyph,
                                14.,
                                if action == Action::Close {
                                    p.red
                                } else {
                                    p.sub
                                },
                            ))
                            .child(text(entry.label, 13., ink).flex_1().truncate())
                            .when(matches!(action, Action::Split(_)), |el| {
                                el.child(p.symbol(symbols::RIGHT_ARROW, 12.))
                            }),
                    )
            }));
        let anchor = if menu.list {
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
                    self.run_tab_action(entry.action, cx);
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
        let Some(tab) = self.tab(id) else { return };
        let tool = tab.tool;
        let title = self.tab_title(tab);
        let alias = tab.title.clone();
        let host = tab.ssh.clone();
        let run_startup = tab.run_startup;
        match action {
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
            Close => self.request_close(id, cx),
            Park => self.park_tab(id, cx),
            Rename => self.rename_tab(id, title, cx),
            Others | Left | Right => {
                let ids = targets(
                    &self
                        .tabs
                        .iter()
                        .filter(|t| !t.parked)
                        .map(|t| t.id)
                        .collect::<Vec<_>>(),
                    id,
                    action,
                );
                self.request_tab_close(id, ids, cx);
            }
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
                    New => self.new_shell(cx),
                    Duplicate => {
                        let before = self.tabs.len();
                        if let Some(host) = host {
                            self.connect_host(host, cx)
                        } else if run_startup && tool == self.default_tool() {
                            self.launch_project(cx)
                        } else {
                            self.launch(tool, false, cx)
                        }
                        if let Some(new) = self.tabs.get_mut(before) {
                            new.title = alias;
                        }
                    }
                    Unsplit => self.unpair_tab(id),
                    Swap => self.swap_panes(id),
                    Find => self.open_find(cx),
                    Copy => self.copy(cx),
                    Paste => self.paste(cx),
                    Agents => self.toggle_agents(id, cx),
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
