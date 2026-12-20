use super::*;
use gpui::{Bounds, Pixels, Point};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct DropTarget {
    source: u64,
    pane: u64,
    edge: Option<Edge>,
    bounds: Bounds<Pixels>,
}

fn edge_at(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Option<Edge> {
    let pos = position - bounds.origin;
    let x = f32::from(pos.x) / f32::from(bounds.size.width).max(1.) - 0.5;
    let y = f32::from(pos.y) / f32::from(bounds.size.height).max(1.) - 0.5;
    if x.abs().max(y.abs()) < 0.08 {
        return None;
    }
    Some(if x.abs() >= y.abs() {
        if x < 0. { Edge::Left } else { Edge::Right }
    } else if y < 0. {
        Edge::Top
    } else {
        Edge::Bottom
    })
}

impl Workspace {
    pub(crate) fn layout_locked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.prefs.appearance.splits.locked {
            self.show(
                self.t(
                    "终端布局已锁定，请在终端设置中解锁",
                    "Terminal layout locked. Unlock in Terminal settings.",
                ),
                cx,
            );
            return true;
        }
        false
    }
    pub(crate) fn set_workspan_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.layout_locked(cx) {
            return;
        }
        self.prefs.appearance.splits.workspans = enabled;
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| !t.parked)
            .map(|t| t.id)
            .collect();
        self.desktop.ensure_tabs(&tabs, enabled);
        self.zoomed_pane = None;
        self.save();
        cx.notify();
    }
    pub(crate) fn pair_tabs(
        &mut self,
        first: u64,
        second: u64,
        vertical: bool,
        cx: &mut Context<Self>,
    ) {
        if first == second || self.layout_locked(cx) {
            return;
        }
        if let Some(pane) = self.desktop.leaf(first).map(|l| l.id) {
            self.desktop.activate(first);
            if self
                .desktop
                .place(second, pane, Some(Edge::toward(vertical)), None)
            {
                self.zoomed_pane = None;
                self.select_tab(second, cx);
            }
        }
    }
    pub(crate) fn merge_pane(&mut self, tab: u64, cx: &mut Context<Self>) {
        if self.layout_locked(cx) || !self.desktop.group(tab).is_some_and(Workspan::split) {
            return;
        }
        if self.prefs.appearance.splits.close_on_unsplit {
            if let Some(l) = self.desktop.leaf(tab) {
                self.request_tab_close(tab, l.tabs.clone(), cx);
            }
        } else {
            self.desktop.merge_leaf(tab);
            self.zoomed_pane = None;
            self.select_tab(tab, cx);
        }
    }
    pub(super) fn close_strip_item(&mut self, id: u64, top: bool, cx: &mut Context<Self>) {
        if top && let Some(g) = self.desktop.group(id) {
            self.request_strip_close(id, g.tabs(), true, cx);
        } else {
            self.request_close(id, cx);
        }
    }
    pub(super) fn drop_on_tab(
        &mut self,
        src: &TabDrag,
        id: u64,
        top: bool,
        x: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.drop_hint = None;
        if self.layout_locked(cx) {
            return;
        }
        let Some((handle, index, _)) = self.strip_position(id, top) else {
            return;
        };
        let Some(rect) = handle.bounds_for_item(index) else {
            return;
        };
        let after = x >= rect.center().x + handle.offset().x;
        if top {
            let Some(group) = self.desktop.group(id).map(|g| g.id) else {
                return;
            };
            if let Some(source) = src.group {
                if source == group {
                    return;
                }
                self.desktop.reorder(source, group, after);
            } else if self.prefs.appearance.splits.workspans {
                let before = if after {
                    self.desktop.groups.get(index + 1).map(|w| w.id)
                } else {
                    Some(group)
                };
                self.desktop.detach(src.id, before);
            }
        } else if let Some(dest) = self.desktop.leaf(id) {
            if id == src.id
                || self
                    .desktop
                    .group(src.id)
                    .is_none_or(|g| src.group.is_some() && g.composite())
            {
                return;
            }
            let pane = dest.id;
            let before = dest.tabs.get(index + usize::from(after)).copied();
            if before == Some(src.id) {
                return;
            }
            if before.is_none() && dest.tabs.contains(&src.id) {
                self.desktop.move_to_end(src.id);
            } else if !self.desktop.place(src.id, pane, None, before) {
                return;
            }
        } else {
            return;
        }
        self.select_tab(src.id, cx);
    }

    fn valid_drop(&self, src: &TabDrag, pane: u64, edge: Option<Edge>) -> bool {
        if self.prefs.appearance.splits.locked || self.zoomed_pane.is_some() {
            return false;
        }
        let Some(target) = self.current() else {
            return false;
        };
        if !target.leaves().iter().any(|l| l.id == pane) {
            return false;
        }
        if let Some(group) = src.group {
            if target.id == group {
                return false;
            }
            return self
                .desktop
                .group(src.id)
                .is_some_and(|w| w.id == group && (edge.is_some() || !w.composite()));
        }
        if edge.is_none() {
            self.desktop.leaf(src.id).is_some_and(|l| l.id != pane)
        } else {
            self.desktop.can_split(src.id, pane)
        }
    }
    pub(super) fn drop_area(&self, pane: u64, body: Div, p: Theme, cx: &Context<Self>) -> Div {
        let hint = self
            .drop_hint
            .filter(|h| h.pane == pane && cx.has_active_drag());
        let target = body
            .relative()
            .id(("pane-drop", pane))
            .on_drag_move(cx.listener(move |ui, e: &DragMoveEvent<TabDrag>, _, cx| {
                let src = e.drag(cx);
                let edge = edge_at(e.bounds, e.event.position);
                let next = if e.bounds.contains(&e.event.position) && ui.valid_drop(src, pane, edge)
                {
                    Some(DropTarget {
                        source: src.id,
                        pane,
                        edge,
                        bounds: e.bounds,
                    })
                } else if ui.drop_hint.is_some_and(|h| h.pane == pane) {
                    None
                } else {
                    return;
                };
                if ui.drop_hint != next {
                    ui.drop_hint = next;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |ui, src: &TabDrag, window, cx| {
                let Some(h) = ui
                    .drop_hint
                    .take()
                    .filter(|h| h.pane == pane && h.source == src.id)
                else {
                    return;
                };
                let pt = window.mouse_position();
                cx.notify();
                if !h.bounds.contains(&pt)
                    || edge_at(h.bounds, pt) != h.edge
                    || !ui.valid_drop(src, pane, h.edge)
                {
                    return;
                }
                let moved = if let (Some(group), Some(edge)) = (src.group, h.edge) {
                    ui.desktop.merge_group(group, pane, edge)
                } else {
                    ui.desktop.place(src.id, pane, h.edge, None)
                };
                if moved {
                    ui.select_tab(src.id, cx);
                }
            }))
            .when_some(hint, |el, h| {
                let shade = div()
                    .absolute()
                    .bg(gpui::rgba(0x94a3b83d))
                    .border_1()
                    .border_color(rgb(p.accent));
                el.child(match h.edge {
                    Some(Edge::Left) => shade.left_0().top_0().h_full().w(gpui::relative(0.5)),
                    Some(Edge::Right) => shade.right_0().top_0().h_full().w(gpui::relative(0.5)),
                    Some(Edge::Top) => shade.left_0().top_0().w_full().h(gpui::relative(0.5)),
                    Some(Edge::Bottom) => shade.left_0().bottom_0().w_full().h(gpui::relative(0.5)),
                    None => shade
                        .inset_0()
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(
                            text(self.t("合并标签", "Move tab here"), 14., p.text)
                                .bg(rgb(p.panel))
                                .p(px(8.))
                                .rounded_md(),
                        ),
                })
            });
        col().min_h_0().min_w_0().flex_1().child(target)
    }
}

#[test]
fn drop_edges_use_the_target_pane_bounds() {
    let b = Bounds::new(point(px(120.), px(180.)), gpui::size(px(500.), px(300.)));
    for (x, y, edge) in [
        (370., 330., None),
        (140., 330., Some(Edge::Left)),
        (600., 330., Some(Edge::Right)),
        (370., 190., Some(Edge::Top)),
        (370., 460., Some(Edge::Bottom)),
    ] {
        assert_eq!(edge_at(b, point(px(x), px(y))), edge);
    }
}
