use super::*;
use gpui::Pixels;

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
}
