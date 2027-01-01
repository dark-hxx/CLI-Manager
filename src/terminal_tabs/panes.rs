use super::*;
use gpui::{CursorStyle, ScrollHandle, relative};

// 分屏节点和主终端的 ID 可能相同；拖动只作用于起点对应的窗格和方向。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum SplitGrip {
    Terminal(u64, bool),
    Agent(u64, bool),
}

impl SplitGrip {
    fn resize(self, ui: &mut Workspace, percent: f32) {
        match self {
            Self::Terminal(key, _) => ui.desktop.percent(key, percent.round() as u8),
            Self::Agent(id, vertical) => ui.agents.resize(id, vertical, percent),
        }
    }
}

impl Render for SplitGrip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

impl Workspace {
    pub(crate) fn tabs_bottom(&self) -> bool {
        self.prefs.workspace_layout.tabs_bottom
    }
    pub(crate) fn sync_tab_strips(&mut self) {
        let panes: std::collections::HashSet<_> = self
            .desktop
            .groups
            .iter()
            .flat_map(|g| g.leaves())
            .map(|l| l.id)
            .collect();
        self.strips.retain(|id, _| panes.contains(id));
        if let Some(group) = self.desktop.current() {
            for l in group.leaves() {
                // 批量启动或快照恢复时，焦点可能先于窗格的首次渲染确定。
                self.strips.entry(l.id).or_insert_with(|| {
                    let scroll = ScrollHandle::new();
                    if let Some(i) = l.tabs.iter().position(|&id| id == l.active) {
                        scroll.scroll_to_item(i);
                    }
                    scroll
                });
            }
        }
    }
    pub(super) fn strip_position(
        &self,
        id: u64,
        top: bool,
    ) -> Option<(&ScrollHandle, usize, bool)> {
        let g = self.desktop.group(id)?;
        if !top
            && (g.composite() || !self.prefs.appearance.splits.workspans)
            && Some(g.id) == self.desktop.selected
        {
            let l = g.root.leaf(id)?;
            return Some((
                self.strips.get(&l.id)?,
                l.tabs.iter().position(|&t| t == id)?,
                false,
            ));
        }
        if self.prefs.workspace_layout.tabs_hidden {
            return None;
        }
        Some((
            &self.tab_scroll,
            self.desktop.groups.iter().position(|v| v.id == g.id)?,
            self.tabs_bottom(),
        ))
    }

    fn pane_strip(
        &self,
        l: &PaneLeaf,
        split: bool,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let pane = l.id;
        let tab = l.active;
        let zoom = self.zoomed_pane == Some(pane);
        let scroll = self.strips.get(&pane).cloned().unwrap_or_default();
        let active_index = l.tabs.iter().position(|&id| id == tab).unwrap_or_default();
        let before_width = scroll.bounds().size.width;
        let tabs = row()
            .on_children_prepainted({
                let handle = scroll.clone();
                move |_, window, _| {
                    // 窗格变窄时重新露出活动标签；手动横向滚动不回弹。
                    if handle.bounds().size.width != before_width {
                        handle.scroll_to_item(active_index);
                        window.on_next_frame(|window, _| window.refresh());
                    }
                }
            })
            .id(("pane-strip", pane))
            .min_w_0()
            .flex_1()
            .h_full()
            .gap(px(6.))
            .track_scroll(&scroll)
            .overflow_x_scroll()
            .on_scroll(cx.listener(move |ui, e: &ScrollEvent, _, cx| {
                if let Some(s) = ui.strips.get(&pane) {
                    let d = e.delta.pixel_delta(px(26.)).y;
                    if d != px(0.) {
                        s.set_offset(point(s.offset().x + d, px(0.)));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_drag_move(cx.listener(move |ui, e: &DragMoveEvent<TabDrag>, _, cx| {
                if e.bounds.contains(&e.event.position)
                    && let Some(handle) = ui.strips.get(&pane)
                {
                    let x = e.event.position.x;
                    let dx = if x < e.bounds.left() + px(20.) {
                        16.
                    } else if x > e.bounds.right() - px(20.) {
                        -16.
                    } else {
                        return;
                    };
                    handle.set_offset(point(handle.offset().x + px(dx), px(0.)));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |ui, src: &TabDrag, _, cx| {
                if ui.layout_locked(cx)
                    || ui
                        .desktop
                        .group(src.id)
                        .is_none_or(|g| src.group.is_some() && g.composite())
                {
                    return;
                }
                if ui.desktop.leaf(src.id).is_some_and(|l| l.id == pane) {
                    ui.desktop.move_to_end(src.id);
                } else if !ui.desktop.place(src.id, pane, None, None) {
                    return;
                }
                ui.select_tab(src.id, cx);
            }))
            .children(
                l.tabs
                    .iter()
                    .filter_map(|&id| self.tab(id))
                    .map(|t| self.tab_chip(t, false, p, cx)),
            )
            .when(
                !self.prefs.appearance.splits.workspans
                    && self.find.is_none()
                    && !self.prefs.workspace_layout.tabs_hidden
                    && self.desktop.focus() == Some(tab),
                |el| el.children(self.file_session_tab(p, cx)),
            );
        let button = |key: &'static str, glyph: &'static str, tip: &'static str| {
            p.icon_button((key, pane), glyph)
                .size(px(23.))
                .when(self.menu.is_none(), |e| e.tooltip(p.tip(tip)))
        };
        row()
            .flex_none()
            .h(px(BAR_HEIGHT))
            .min_w_0()
            .gap(px(2.))
            .px(px(4.))
            .bg(rgb(p.panel))
            .border_b_1()
            .border_color(rgb(if self.desktop.focus() == Some(tab) {
                p.accent
            } else {
                p.line
            }))
            .child(tabs)
            .when(l.tabs.len() > 1, |el| {
                el.child(
                    button("pane-list", DOWN, self.t("窗格标签", "Pane tabs")).on_click(
                        cx.listener(move |ui, event: &ClickEvent, _, cx| {
                            ui.open_pane_list(tab, event.position(), cx)
                        }),
                    ),
                )
            })
            .when(width > 200., |el| {
                el.child(
                    button(
                        "pane-new",
                        ADD,
                        self.t("在此窗格新建终端", "New shell in this pane"),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.select_tab(tab, cx);
                        let before = ui.tabs.len();
                        ui.new_shell(cx);
                        if let Some(new) = ui.tabs.get(before).map(|t| t.id) {
                            ui.desktop.place(new, pane, None, None);
                            ui.select_tab(new, cx);
                        }
                    })),
                )
            })
            .when(split, |el| {
                el.child(
                    button(
                        "pane-zoom",
                        if zoom { "Minimize2" } else { "Maximize2" },
                        if zoom {
                            self.t("还原分屏", "Restore split")
                        } else {
                            self.t("最大化窗格", "Maximize pane")
                        },
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.select_tab(tab, cx);
                        ui.zoomed_pane = (!zoom).then_some(pane);
                        cx.notify();
                    })),
                )
                .child(
                    button(
                        "pane-close",
                        CROSS,
                        self.t("关闭此窗格内全部终端", "Close all tabs in pane"),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(l) = ui.desktop.leaf(tab).filter(|l| l.id == pane) {
                            ui.request_tab_close(tab, l.tabs.clone(), cx)
                        }
                    })),
                )
            })
    }
    pub(crate) fn terminal_panes(
        &self,
        g: &Workspan,
        width: f32,
        reveal: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let content = if self.zoomed_pane.is_some()
            && let Some(l) = g.focus.and_then(|id| g.root.leaf(id))
        {
            self.leaf_view(l, true, width, p, cx)
        } else {
            self.node_view(&g.root, g.split(), width, p, cx)
        };
        content.relative().when(reveal, |el| {
            el.child(
                self.reveal_sidebar(p, cx)
                    .absolute()
                    .top(px(4.))
                    .right(px(5.)),
            )
        })
    }
    fn leaf_view(
        &self,
        l: &PaneLeaf,
        split: bool,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = l.active;
        let Some(tab) = self.tab(id) else {
            return div();
        };
        let settings = self.prefs.appearance.splits;
        let show_bar = split
            || l.tabs.len() > 1
            || (!settings.workspans && !self.prefs.workspace_layout.tabs_hidden);
        let remote_banner = tab.remote.as_ref().and_then(|meta| {
            let sess = tab.session()?;
            let conn = sess.remote_conn_state()?;
            let role = sess.remote_role()?;
            use crate::plugins::remote_terminal::{RemoteConnState, RemoteControlRole};
            let (msg, color, show_take) = match (conn, role) {
                (RemoteConnState::Reconnecting, _) => (
                    format!(
                        "{} · {}",
                        meta.host_label,
                        self.t(
                            "连接已中断，正在重连（输入已冻结）",
                            "Connection lost; reconnecting (input frozen)"
                        )
                    ),
                    0xe7c54e,
                    false,
                ),
                (RemoteConnState::Disconnected, _) => (
                    format!(
                        "{} · {}",
                        meta.host_label,
                        self.t(
                            "已断开远程连接（输入已冻结）",
                            "Remote session disconnected (input frozen)"
                        )
                    ),
                    p.red,
                    false,
                ),
                (RemoteConnState::Connected, RemoteControlRole::Reader) => (
                    format!(
                        "{} · {}",
                        meta.host_label,
                        self.t(
                            "只读模式（控制权在另一端）",
                            "Read-only mode (another device holds control)"
                        )
                    ),
                    p.blue,
                    true,
                ),
                (RemoteConnState::Connected, RemoteControlRole::Writer) => {
                    if !sess.remote_truncated() {
                        return None;
                    }
                    (
                        format!(
                            "{} · {}",
                            meta.host_label,
                            self.t(
                                "重连期间部分滚屏输出已截断（超过 512 KiB 缓冲）",
                                "Some scrollback output was truncated during reconnect (> 512 KiB buffer)"
                            )
                        ),
                        0xe7c54e,
                        false,
                    )
                }
            };
            let mut bar = row()
                .flex_none()
                .h(px(24.))
                .px(px(10.))
                .gap(px(8.))
                .items_center()
                .bg(rgb(mix(p.panel, color, 16)))
                .border_b_1()
                .border_color(rgb(mix(p.line, color, 35)))
                .child(text(msg, 11., p.text).flex_1().min_w_0().truncate());
            if show_take {
                bar = bar.child(
                    div()
                        .id(gpui::SharedString::from(format!("remote-take:{id}")))
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(rgb(p.raised))
                        .text_size(gpui::rems(10. / 16.))
                        .text_color(rgb(p.accent))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(self.t("接管控制权", "Take Control"))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(t) = ui.tab(id)
                                && let Some(s) = t.session()
                            {
                                s.take_remote_control();
                                cx.notify();
                            }
                        })),
                );
            }
            Some(bar)
        });
        let terminal = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when_some(remote_banner, |el, banner| el.child(banner))
            .child(self.pane(tab, cx));
        let content = self.with_agent_pane(id, terminal, width, p, cx);
        let content = self.drop_area(l.id, content, p, cx);
        let marker = if !settings.markers || !split {
            None
        } else if self.desktop.focus() == Some(id) {
            Some(p.accent)
        } else {
            match self.tab_hook_event(id) {
                Some(Event::Finished) => Some(settings.done_color),
                Some(Event::Waiting) => Some(settings.attention_color),
                Some(Event::Failure) => Some(settings.failed_color),
                _ => None,
            }
        };
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .when_some(marker, |el, color| {
                el.border_color(rgb(color))
                    .when(settings.full_border, |e| e.border_2())
                    .when(!settings.full_border, |e| e.border_t_2())
            })
            .when(show_bar, |el| {
                el.child(self.pane_strip(l, split, width, p, cx))
            })
            .child(content)
    }
    fn node_view(
        &self,
        node: &PaneNode,
        split: bool,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let s = match node {
            PaneNode::Leaf(l) => return self.leaf_view(l, split, width, p, cx),
            PaneNode::Split(s) => s,
        };
        let vertical = s.vertical;
        let ratio = f32::from(s.percent) / 100.;
        let first = self.node_view(
            &s.first,
            true,
            if vertical { width } else { width * ratio },
            p,
            cx,
        );
        let second = self.node_view(
            &s.second,
            true,
            if vertical {
                width
            } else {
                width * (1. - ratio)
            },
            p,
            cx,
        );
        self.split_group(
            SplitGrip::Terminal(s.id, vertical),
            first
                .flex_none()
                .when(vertical, |e| e.h(relative(ratio)))
                .when(!vertical, |e| e.w(relative(ratio))),
            second,
            p,
            cx,
        )
    }

    pub(crate) fn split_group(
        &self,
        target: SplitGrip,
        first: Div,
        second: impl IntoElement,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let (key, vertical, group_id) = match target {
            SplitGrip::Terminal(id, vertical) => (id, vertical, "split-group"),
            SplitGrip::Agent(id, vertical) => (id, vertical, "agent-split-group"),
        };
        let locked = self.prefs.appearance.splits.locked;
        let tip = if locked {
            self.t("终端布局已锁定", "Terminal layout is locked")
        } else {
            self.t(
                "拖动调整大小，双击均分",
                "Drag to resize, double-click to split evenly",
            )
        };
        let grip = div()
            .id(("split-grip", key))
            .flex_none()
            .bg(rgb(p.line))
            .tooltip(p.tip(tip))
            .when(vertical, |el| el.h(px(4.)).w_full())
            .when(!vertical, |el| el.w(px(4.)).h_full())
            .when(!locked, |el| {
                el.cursor(if vertical {
                    CursorStyle::ResizeUpDown
                } else {
                    CursorStyle::ResizeLeftRight
                })
                .hover(move |s| s.bg(rgb(p.accent)))
                .on_drag(target, |d, _, _, cx| cx.new(|_| *d))
                .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                    if e.click_count() == 2 && !ui.layout_locked(cx) {
                        target.resize(ui, 50.);
                        cx.notify();
                    }
                }))
            });
        let group = row()
            .id((group_id, key))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_stretch()
            .overflow_hidden()
            .when(vertical, |e| e.flex_col())
            .child(first)
            .child(grip)
            .child(second)
            .on_drag_move(cx.listener(move |ui, e: &DragMoveEvent<SplitGrip>, _, cx| {
                if *e.drag(cx) != target || ui.prefs.appearance.splits.locked {
                    return;
                }
                let offset = e.event.position - e.bounds.origin;
                let (at, extent) = if vertical {
                    (offset.y, e.bounds.size.height)
                } else {
                    (offset.x, e.bounds.size.width)
                };
                target.resize(ui, 100. * f32::from(at) / f32::from(extent).max(1.));
                cx.notify();
            }));
        col().flex_1().min_w_0().min_h_0().child(group)
    }
}
