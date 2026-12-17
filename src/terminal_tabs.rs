//! 标签只显示会话标题；运行时信息放在悬浮提示中，操作按右击的标签 ID 分发。
mod close;
mod hover;
pub(crate) use hover::Hover;
mod menu;
mod panes;
pub(crate) use menu::TabMenu;

use crate::{
    settings::{Event, mix},
    style::*,
    workspace::{Process, Tab, Workspace},
};
use gpui::{
    Animation, AnimationExt, ClickEvent, Div, DragMoveEvent, MouseButton, MouseDownEvent, Render,
    ScrollEvent, Window, anchored, div, point, prelude::*, px, rgb,
};

#[derive(Clone)]
struct TabDrag {
    id: u64,
    name: String,
    theme: Theme,
}

impl Render for TabDrag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        anchored()
            .position(window.mouse_position())
            .offset(point(px(10.), px(14.)))
            .child(
                row()
                    .h(px(28.))
                    .rounded_lg()
                    .shadow_md()
                    .px(px(11.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .child(text(&self.name, 13., p.text).max_w(px(180.)).truncate()),
            )
    }
}

fn move_tab<T>(tabs: &mut Vec<T>, source: usize, target: usize) {
    if source != target && source < tabs.len() && target < tabs.len() {
        let item = tabs.remove(source);
        tabs.insert(target, item);
    }
}

impl Workspace {
    pub(crate) fn tab_title(&self, tab: &Tab) -> String {
        tab.title
            .clone()
            .or_else(|| self.prefs.project(tab.project).map(|p| p.name.clone()))
            .unwrap_or_else(|| self.prefs.tool_label(tab.tool).to_owned())
    }

    pub(crate) fn select_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(project) = self.tab(id).map(|t| t.project) else {
            return;
        };
        if self.project_id() != Some(project) {
            self.choose(project, cx);
        }
        self.focus_tab(id, cx);
    }

    fn tab_chip(&self, tab: &Tab, p: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let id = tab.id;
        if let Some(edit) = self.tree_edit.as_ref().filter(|edit| edit.tab == Some(id)) {
            return row()
                .id(("tab-name", id))
                .flex_none()
                .w(px(173.))
                .child(self.line_field(&edit.line, "", p, cx).h(px(28.)))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui
                        .tree_edit
                        .as_ref()
                        .is_some_and(|edit| edit.tab == Some(id))
                    {
                        ui.save_tree_edit(cx);
                    }
                }))
                .into_any_element();
        }
        let title = self.tab_title(tab);
        let active = self.current().and_then(|l| l.focus) == Some(id);
        let theme = self.prefs.appearance.terminal_palette(self.prefs.light);
        let bg = theme.background;
        let fg = theme.foreground;
        let light = crate::settings::contrast_ratio(bg, 0x000000) > 5.;
        let tint = if light { 0xffffff } else { 0 };
        let hook = tab.live().then(|| self.tab_hook_event(id)).flatten();
        let mark = if !tab.live() {
            match &tab.process {
                Process::Open(session) if session.code() == Some(0) => p.muted,
                _ => p.red,
            }
        } else {
            match hook {
                Some(Event::Running) => 0x8b5cf6,
                Some(Event::Waiting) => 0xff9e64,
                Some(Event::Finished) => 0x8fbf7f,
                Some(Event::Failure) => 0xf7768e,
                Some(Event::Interrupted | Event::SessionStart) => 0x565f89,
                _ if tab.unread => p.green,
                _ => mix(bg, theme.ansi[4], 45),
            }
        };
        let indicator = row()
            .size(px(14.))
            .rounded_full()
            .justify_center()
            .flex_none()
            .bg(rgb(mix(bg, mark, 18)))
            .child(dot(mark).size(px(8.)));
        let indicator = if matches!(hook, Some(Event::Waiting | Event::Running)) {
            indicator
                .with_animation(
                    ("cli-phase", id),
                    Animation::new(std::time::Duration::from_millis(1600))
                        .repeat()
                        .with_max_fps(if self.prefs.appearance.low_memory {
                            8.
                        } else {
                            20.
                        })
                        .with_easing(crate::tree::hook_expansion),
                    |el, t| el.opacity(1. - 0.45 * t),
                )
                .into_any_element()
        } else {
            indicator.into_any_element()
        };
        let ink = if active { fg } else { mix(bg, fg, 78) };
        let drag = TabDrag {
            id,
            name: title.clone(),
            theme: p,
        };
        row()
            .id(("tab", id))
            .group("terminal-tab")
            .when(self.prefs.appearance.terminal.tab_hover, |el| {
                el.on_hover(
                    cx.listener(move |ui, inside, _, cx| ui.hover_tab(id, *inside, false, cx)),
                )
            })
            .flex_none()
            .h(px(28.))
            .min_w(px(118.))
            .max_w(px(196.))
            .px(px(8.))
            .pl(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .cursor_pointer()
            .border_1()
            .border_color(rgb(mix(bg, fg, if active { 38 } else { 13 })))
            .bg(rgb(mix(bg, tint, if active { 37 } else { 7 })))
            .when(!active, |el| {
                el.hover(move |s| s.bg(rgb(mix(bg, tint, 25))))
            })
            .child(indicator)
            .child(crate::editor::tool_icon(
                tab.tool,
                Theme {
                    text: ink,
                    sub: ink,
                    ..p
                },
            ))
            .child(
                text(title, 13., ink)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .whitespace_nowrap(),
            )
            .child(
                row()
                    .id(("close", id))
                    .size(px(19.))
                    .flex_none()
                    .rounded_full()
                    .justify_center()
                    .when(!active, |el| {
                        el.invisible().group_hover("terminal-tab", |s| s.visible())
                    })
                    .hover(move |s| s.bg(rgb(mix(bg, fg, 20))))
                    .child(icon(CROSS, 13., mix(bg, fg, 65)))
                    .tooltip(p.tip(self.t("关闭会话", "Close session")))
                    .on_hover(cx.listener(move |ui, inside, _, cx| {
                        if *inside {
                            ui.tab_hover = Default::default();
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.request_close(id, cx)
                    })),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.open_tab_menu(id, e.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |ui, _, _, cx| {
                    cx.stop_propagation();
                    ui.request_close(id, cx);
                }),
            )
            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                ui.tab_hover = Default::default();
                ui.select_tab(id, cx);
                if e.click_count() == 2
                    && let Some(tab) = ui.tab(id)
                {
                    ui.rename_tab(id, ui.tab_title(tab), cx);
                }
            }))
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<TabDrag>(move |s, _, _, _| s.border_color(rgb(p.blue)).bg(rgb(p.active)))
            .on_drop(cx.listener(move |ui, source: &TabDrag, _, cx| {
                if let (Some(a), Some(b)) = (
                    ui.tabs.iter().position(|t| t.id == source.id),
                    ui.tabs.iter().position(|t| t.id == id),
                ) {
                    move_tab(&mut ui.tabs, a, b);
                    ui.tab_scroll.scroll_to_item(b);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    pub(crate) fn tabs_bar(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        if let Some(find) = &self.find {
            return self.find_bar(find, p, cx);
        }
        let theme = self.prefs.appearance.terminal_palette(self.prefs.light);
        let bg = theme.background;
        let fg = theme.foreground;
        let bar = row()
            .id("tabs")
            .h_full()
            .min_w_0()
            .flex_1()
            .gap(px(8.))
            .track_scroll(&self.tab_scroll)
            .overflow_x_scroll()
            .on_scroll(cx.listener(|ui, e: &ScrollEvent, _, cx| {
                let dy = e.delta.pixel_delta(px(26.)).y;
                if dy != px(0.) {
                    let scroll = &ui.tab_scroll;
                    scroll.set_offset(point(scroll.offset().x + dy, px(0.)));
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_drag_move(cx.listener(|ui, e: &DragMoveEvent<TabDrag>, _, cx| {
                let x = e.event.position.x;
                if e.bounds.contains(&e.event.position) {
                    let dx = if x < e.bounds.left() + px(20.) {
                        16.
                    } else if x > e.bounds.right() - px(20.) {
                        -16.
                    } else {
                        return;
                    };
                    ui.tab_scroll
                        .set_offset(point(ui.tab_scroll.offset().x + px(dx), px(0.)));
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                    ui.launch_menu(e.position, cx);
                }),
            )
            .children(
                self.tabs
                    .iter()
                    .filter(|t| !t.parked)
                    .map(|t| self.tab_chip(t, p, cx)),
            );
        row()
            .flex_none()
            .h(px(36.))
            .px(px(8.))
            .gap(px(5.))
            .bg(sheen(mix(bg, fg, 11), mix(bg, 0, 12)))
            .border_b_1()
            .border_color(rgb(mix(bg, 0, 32)))
            .when(hidden, |el| {
                el.child(
                    p.icon_button("rail", PANEL)
                        .tooltip(
                            p.tip(self.shortcut_tip("b", self.t("切换侧栏", "Toggle sidebar"))),
                        )
                        .on_click(cx.listener(|ui, _, w, cx| {
                            ui.toggle_sidebar(w.viewport_size().width.into(), cx)
                        })),
                )
            })
            .child(bar)
    }
}

#[test]
fn drag_reorders_tabs_without_changing_their_ids() {
    let mut ids = vec![11, 22, 33, 44];
    move_tab(&mut ids, 0, 2);
    assert_eq!(ids, [22, 33, 11, 44]);
    move_tab(&mut ids, 2, 0);
    move_tab(&mut ids, 4, 3);
    assert_eq!(ids, [11, 22, 33, 44]);
}
