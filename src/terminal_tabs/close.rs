use super::*;
use gpui::{Anchor, Bounds, Pixels, Point, Role, Size, deferred};
use std::time::{Duration, Instant};

// ScrollHandle 记录的是滚动前的位置；仅在可见区域内对齐目标标签。
fn close_anchor(
    strip: Bounds<Pixels>,
    tab: Bounds<Pixels>,
    scroll_x: Pixels,
    bottom: bool,
) -> (Anchor, Point<Pixels>) {
    let x = (tab.right() + scroll_x).clamp(strip.left(), strip.right());
    if bottom {
        (Anchor::BottomRight, point(x, tab.top() - px(5.)))
    } else {
        (Anchor::TopRight, point(x, tab.bottom() + px(5.)))
    }
}

impl Workspace {
    pub(crate) fn request_close(&mut self, id: u64, cx: &mut Context<Self>) {
        self.request_tab_close(id, vec![id], cx);
    }

    pub(super) fn request_tab_close(&mut self, anchor: u64, ids: Vec<u64>, cx: &mut Context<Self>) {
        self.request_strip_close(anchor, ids, false, cx);
    }
    pub(super) fn request_strip_close(
        &mut self,
        anchor: u64,
        ids: Vec<u64>,
        top: bool,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || self.tab(anchor).is_none() {
            return;
        }
        if !self.prefs.appearance.terminal.confirm_tab_close {
            self.close_tabs(&ids, cx);
            return;
        }
        // 固定这一次请求的标签 ID。确认时不能按顺序重新计算，或误关重开的进程。
        self.popup(0, Point::default(), cx);
        if let Some(menu) = &mut self.menu {
            menu.tab = Some(TabMenu::Close {
                anchor,
                top,
                ids,
                opened: Instant::now(),
            });
        }
    }

    pub(super) fn answer_tab_close(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(TabMenu::Close { ids, .. }) = self.menu.as_mut().and_then(|m| m.tab.as_mut())
        else {
            return;
        };
        let ids = std::mem::take(ids);
        self.menu = None;
        if yes {
            self.close_tabs(&ids, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn close_bubble(
        &self,
        target: (u64, bool, usize),
        opened: Instant,
        viewport: Size<Pixels>,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let (id, top, count) = target;
        let (corner, at) = self
            .strip_position(id, top)
            .and_then(|(handle, index, bottom)| {
                let tab = handle.bounds_for_item(index)?;
                Some(close_anchor(
                    handle.bounds(),
                    tab,
                    handle.offset().x,
                    bottom,
                ))
            })
            .unwrap_or((Anchor::TopRight, point(viewport.width - px(72.), px(56.))));
        let cancel = self.t("取消关闭终端", "Cancel closing terminal");
        let confirm = self.t("确认关闭终端", "Confirm closing terminal");
        let red = if p.light_surface() {
            0xc43432
        } else {
            0xbd3437
        };
        let bubble = row()
            .id("tab-close-bubble")
            .occlude()
            .p(px(6.))
            .gap(px(4.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .rounded_lg()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                // 避免触发关闭的同一轮菜单点击又把气泡收起。
                if opened.elapsed() >= Duration::from_millis(180) {
                    ui.answer_tab_close(false, cx);
                }
            }))
            .child(
                p.icon_button("cancel-tab-close", CROSS)
                    .role(Role::Button)
                    .aria_label(cancel)
                    .size(px(24.))
                    .tooltip(p.tip(cancel))
                    .on_click(cx.listener(|ui, _, _, cx| ui.answer_tab_close(false, cx))),
            )
            .child(
                row()
                    .id("accept-tab-close")
                    .role(Role::Button)
                    .aria_label(confirm)
                    .tooltip(p.tip(confirm))
                    .h(px(24.))
                    .px(px(6.))
                    .gap(px(4.))
                    .rounded_md()
                    .bg(rgb(red))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.88))
                    .child(icon(CHECK, 12., 0xffffff))
                    .child(
                        text(
                            if count > 1 {
                                format!("{} ({count})", self.t("关闭", "Close"))
                            } else {
                                self.t("关闭", "Close").to_owned()
                            },
                            11.,
                            0xffffff,
                        )
                        .whitespace_nowrap(),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.answer_tab_close(true, cx))),
            );
        deferred(
            anchored()
                .anchor(corner)
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(bubble),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[test]
fn bubble_tracks_scrolled_tabs_above_or_below_the_strip() {
    use gpui::size;
    let strip = Bounds::new(point(px(300.), px(26.)), size(px(400.), px(36.)));
    let tab = Bounds::new(point(px(640.), px(30.)), size(px(120.), px(28.)));
    assert_eq!(
        close_anchor(strip, tab, px(-100.), false).1,
        point(px(660.), px(63.))
    );
    assert_eq!(
        close_anchor(strip, tab, px(0.), true).1,
        point(px(700.), px(25.))
    );
    assert_eq!(close_anchor(strip, tab, px(-500.), false).1.x, px(300.));
}
