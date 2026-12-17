use super::*;
use crate::model::Layout;
use gpui::{CursorStyle, relative};

#[derive(Clone)]
struct SplitGrip(u64, u64);

impl Render for SplitGrip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

fn resize_percent(offset: f32, extent: f32) -> u8 {
    let min = (130. / extent.max(1.)).clamp(0.12, 0.42);
    ((offset / extent.max(1.)).clamp(min, 1. - min) * 100.).round() as u8
}

impl Workspace {
    pub(crate) fn pane_header(
        &self,
        tab: &Tab,
        active: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = tab.id;
        let zoomed = self.zoomed_pane == Some(id);
        let title = self.tab_title(tab);
        let fill = if active { theme.active } else { theme.panel };
        row()
            .h(px(32.))
            .flex_none()
            .px(px(5.))
            .gap(px(2.))
            .bg(rgb(fill))
            .border_b_1()
            .border_color(rgb(if active { theme.accent } else { theme.line }))
            .child(
                row()
                    .id(("pane-title", id))
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .h_full()
                    .pl(px(5.))
                    .gap(px(6.))
                    .cursor_pointer()
                    .child(crate::editor::tool_icon(tab.tool, theme))
                    .child(
                        text(title, 12., if active { theme.text } else { theme.sub })
                            .min_w_0()
                            .truncate(),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ui, event: &MouseDownEvent, _, cx| {
                            ui.open_tab_menu(id, event.position, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, _, _, cx| ui.focus_tab(id, cx)),
                    ),
            )
            .child(
                theme
                    .icon_button(
                        ("pane-zoom", id),
                        if zoomed { "Minimize2" } else { "Maximize2" },
                    )
                    .size(px(24.))
                    .when(self.menu.is_none(), |el| {
                        el.tooltip(theme.tip(if zoomed {
                            self.t("还原分屏", "Restore split")
                        } else {
                            self.t("最大化窗格", "Maximize pane")
                        }))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.select_tab(id, cx);
                        ui.zoomed_pane = (!zoomed).then_some(id);
                        cx.notify();
                    })),
            )
            .child(
                theme
                    .icon_button(("pane-close", id), CROSS)
                    .size(px(24.))
                    .when(self.menu.is_none(), |el| {
                        el.tooltip(theme.tip(self.t("关闭会话", "Close session")))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| ui.request_close(id, cx))),
            )
    }

    // 跨项目分屏时两个项目看到相同顺序，但各自只记住自己拥有的输入目标。
    pub(crate) fn pair_tabs(
        &mut self,
        first: u64,
        second: u64,
        vertical: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(a), Some(b)) = (self.tab(first), self.tab(second)) else {
            return;
        };
        if first == second {
            return;
        }
        let (a, b) = (a.project, b.project);
        for project in [a, b] {
            if let Some(id) = self.layouts.get(&project).and_then(|l| l.focus) {
                self.unpair_tab(id);
            }
        }
        let layout = Layout {
            left: Some(first),
            right: Some(second),
            focus: Some(first),
            vertical,
            split_percent: None,
        };
        self.layouts.insert(a, layout);
        self.layouts.insert(
            b,
            Layout {
                focus: Some(second),
                ..layout
            },
        );
        self.select_tab(second, cx);
        cx.notify();
    }

    pub(crate) fn unpair_tab(&mut self, id: u64) {
        for layout in self.layouts.values_mut().filter(|l| l.visible(id)) {
            layout.collapse();
            layout.split_percent = None;
        }
    }

    pub(super) fn swap_panes(&mut self, id: u64) {
        for layout in self
            .layouts
            .values_mut()
            .filter(|l| l.visible(id) && l.right.is_some())
        {
            std::mem::swap(&mut layout.left, &mut layout.right);
        }
    }

    pub(crate) fn terminal_panes(&self, layout: &Layout, p: Theme, cx: &Context<Self>) -> Div {
        let content = row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .bg(rgb(p.bg));
        let Some(first) = layout.left.and_then(|id| self.tab(id)) else {
            return content;
        };
        let Some(second) = layout.right.and_then(|id| self.tab(id)) else {
            return content.child(self.pane(first, false, cx));
        };
        if let Some(zoomed) = self.zoomed_pane.and_then(|id| self.tab(id)) {
            return content.child(self.pane(zoomed, true, cx));
        }
        let vertical = layout.vertical;
        let proportion = relative(f32::from(layout.split_percent.unwrap_or(50)) / 100.);
        let ids = (first.id, second.id);
        let grip = div()
            .id("terminal-split-grip")
            .flex_none()
            .bg(rgb(p.line))
            .when(vertical, |el| {
                el.h(px(5.)).cursor(CursorStyle::ResizeUpDown)
            })
            .when(!vertical, |el| {
                el.w(px(5.)).cursor(CursorStyle::ResizeLeftRight)
            })
            .hover(move |s| s.bg(rgb(p.accent)))
            .on_drag(SplitGrip(ids.0, ids.1), |drag, _, _, cx| {
                cx.new(|_| drag.clone())
            })
            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    ui.resize_panes(ids, 50, cx);
                }
            }));
        let group = content
            .id("split-terminals")
            .when(vertical, |el| el.flex_col())
            .child(
                self.pane(first, true, cx)
                    .flex_none()
                    .when(vertical, |el| el.h(proportion))
                    .when(!vertical, |el| el.w(proportion)),
            )
            .child(grip)
            .child(self.pane(second, true, cx))
            .on_drag_move(cx.listener(move |ui, e: &DragMoveEvent<SplitGrip>, _, cx| {
                let grip = e.drag(cx);
                if (grip.0, grip.1) != ids {
                    return;
                }
                let pos = e.event.position - e.bounds.origin;
                let size = e.bounds.size;
                let (offset, total) = if vertical {
                    (pos.y, size.height)
                } else {
                    (pos.x, size.width)
                };
                ui.resize_panes(ids, resize_percent(offset.into(), total.into()), cx);
            }));
        col().flex_1().min_h_0().min_w_0().child(group)
    }

    fn resize_panes(&mut self, ids: (u64, u64), percent: u8, cx: &mut Context<Self>) {
        for layout in self.layouts.values_mut() {
            if layout.left == Some(ids.0)
                && layout.right == Some(ids.1)
                && layout.split_percent != Some(percent)
            {
                layout.split_percent = Some(percent);
                cx.notify();
            }
        }
    }
}

#[test]
fn split_ratio_keeps_both_sides_reachable() {
    assert_eq!(resize_percent(500., 1000.), 50);
    assert_eq!(resize_percent(1., 1000.), 13);
    assert_eq!(resize_percent(1001., 1000.), 87);
    assert_eq!(resize_percent(-1., 80.), 42);
}
