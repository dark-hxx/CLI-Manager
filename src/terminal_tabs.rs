//! 标签只显示会话标题；运行时信息放在悬浮提示中，操作按右击的标签 ID 分发。
mod close;
mod hover;
pub(crate) use hover::Hover;
mod menu;
mod movement;
mod panes;
use crate::layout::{Edge, PaneLeaf, PaneNode, Workspan};
pub(crate) use menu::TabMenu;
pub(crate) use movement::DropTarget;
pub(crate) use panes::SplitGrip;

use crate::{
    settings::{Event, mix},
    style::*,
    workspace::{Process, Tab, Workspace},
};
use gpui::{
    Animation, AnimationExt, ClickEvent, Div, DragMoveEvent, MouseButton, MouseDownEvent, Render,
    ScrollEvent, Window, anchored, div, point, prelude::*, px, rgb,
};

pub(crate) const BAR_HEIGHT: f32 = 36.;
const TAB_GAP: f32 = 8.;
const BAR_PADDING: f32 = 8.;
const BUTTON_WIDTH: f32 = 28.;
const BUTTON_GAP: f32 = 4.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TabOverflow {
    back: bool,
    forward: bool,
}

impl TabOverflow {
    fn measure(
        content: f32,
        width: f32,
        hidden: bool,
        offset: f32,
        max_offset: f32,
    ) -> Option<Self> {
        let slot = BUTTON_WIDTH + BUTTON_GAP;
        let available = width - 2. * BAR_PADDING - if hidden { slot } else { 0. };
        (content > available + 0.5).then_some(Self {
            back: offset < -0.5,
            forward: max_offset + offset > 0.5,
        })
    }
}

fn tab_status_color(
    live: bool,
    exit_code: Option<i32>,
    hook: Option<Event>,
    unread: bool,
    splits: &crate::settings::terminal::SplitSettings,
    p: Theme,
) -> u32 {
    if !live {
        return if exit_code == Some(0) { p.muted } else { p.red };
    }
    match hook {
        Some(Event::Running) => 0x8b5cf6,
        Some(Event::Waiting) => splits.attention_color,
        Some(Event::Finished) => splits.done_color,
        Some(Event::Failure) => splits.failed_color,
        Some(Event::Interrupted | Event::SessionStart) => 0x565f89,
        _ if unread => p.green,
        // 无活跃 Hook 时保持中性灰蓝，避免被 terminal_theme().accent（ANSI 青色）误染。
        _ => 0x565f89,
    }
}

fn tab_colors(theme: Theme, active: bool) -> (u32, u32, u32) {
    let bg = theme.bg;
    let fg = theme.text;
    if theme.light_surface() {
        let border = mix(bg, fg, 18);
        let hover = mix(bg, fg, 14);
        if active {
            (bg, mix(border, theme.accent, 42), hover)
        } else {
            (hover, mix(hover, border, 64), hover)
        }
    } else {
        let fill = if active {
            mix(bg, 0, 38)
        } else {
            mix(bg, fg, 2)
        };
        let border = mix(fill, mix(bg, fg, 52), if active { 92 } else { 34 });
        (fill, border, mix(bg, 0, 28))
    }
}

#[derive(Clone)]
struct TabDrag {
    id: u64,
    group: Option<u64>,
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

impl Workspace {
    pub(crate) fn tab_title(&self, tab: &Tab) -> String {
        tab.title
            .clone()
            .or_else(|| self.prefs.project(tab.project).map(|p| p.name.clone()))
            .unwrap_or_else(|| self.prefs.tool_label(tab.tool).to_owned())
    }

    pub(crate) fn select_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        // 布局操作可能已经更新了焦点，不能把旧窗格的输入法预编辑和选区拖动带过去。
        self.preedit.clear();
        self.selecting = None;
        self.cursor = None;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.scroll_remainder = 0.;
        }
        self.focus_tab(id, cx);
    }

    fn tab_chip(&self, tab: &Tab, top: bool, p: Theme, cx: &Context<Self>) -> gpui::AnyElement {
        let id = tab.id;
        let workspan = self.desktop.group(id);
        let group = workspan
            .filter(|w| top && (w.composite() || !w.name.is_empty()))
            .map(|w| w.id);
        let renaming = if self.rename_group.is_some() {
            top && self.rename_group == group
        } else {
            !top || !workspan.is_some_and(|g| g.composite())
        };
        if let Some(edit) = self
            .tree_edit
            .as_ref()
            .filter(|edit| renaming && edit.tab == Some(id))
        {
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
        let title = if top && group.is_some() {
            workspan.unwrap().title()
        } else {
            self.tab_title(tab)
        };
        let active = !self.file_pane_visible()
            && if top {
                self.desktop.focus() == Some(id)
            } else {
                self.desktop.leaf(id).is_some_and(|l| l.active == id)
            };
        let group_title = title.clone();
        let (fill, border, hover) = tab_colors(p, active);
        let bg = p.bg;
        let fg = p.text;
        let hook = tab.live().then(|| self.tab_hook_event(id)).flatten();
        let exit_code = match &tab.process {
            Process::Open(session) => session.code(),
            _ => None,
        };
        let mark = tab_status_color(
            tab.live(),
            exit_code,
            hook,
            tab.unread,
            &self.prefs.appearance.splits,
            p,
        );
        let indicator = row()
            .size(px(14.))
            .rounded_full()
            .justify_center()
            .flex_none()
            .bg(rgb(mix(fill, mark, 18)))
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
            group: top.then(|| workspan.map(|w| w.id)).flatten(),
            name: title.clone(),
            theme: p,
        };
        row()
            .id((if top { "workspan-tab" } else { "pane-tab" }, id))
            .group("terminal-tab")
            .when(self.prefs.appearance.terminal.tab_hover, |el| {
                el.on_hover(
                    cx.listener(move |ui, inside, _, cx| ui.hover_tab(id, *inside, false, top, cx)),
                )
            })
            .flex_none()
            .h(px(28.))
            .min_w(px(92.))
            .max_w(px(180.))
            .px(px(9.))
            .gap(px(5.))
            .rounded(px(8.))
            .cursor_pointer()
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(fill))
            .when(!active, |el| {
                el.hover(move |style| style.bg(rgb(hover)).border_color(rgb(mix(bg, fg, 40))))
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
                text(title, 12., ink)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .whitespace_nowrap(),
            )
            .child(
                row()
                    .id(("close", id))
                    .size(px(20.))
                    .flex_none()
                    .rounded_full()
                    .justify_center()
                    .when(!active, |el| {
                        el.invisible().group_hover("terminal-tab", |s| s.visible())
                    })
                    .hover(move |s| s.bg(rgb(mix(bg, fg, 20))))
                    .child(p.status(symbols::X, 13., mix(bg, fg, 65)))
                    .when(self.menu.is_none(), |el| {
                        el.tooltip(p.tip(if top && workspan.is_some_and(Workspan::composite) {
                            self.t("关闭工作区内全部终端", "Close entire workspan")
                        } else {
                            self.t("关闭会话", "Close session")
                        }))
                    })
                    .on_hover(cx.listener(move |ui, inside, _, cx| {
                        if *inside {
                            ui.tab_hover = Default::default();
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.close_strip_item(id, top, cx)
                    })),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.open_strip_menu(id, top, e.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |ui, _, _, cx| {
                    cx.stop_propagation();
                    ui.close_strip_item(id, top, cx);
                }),
            )
            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                ui.tab_hover = Default::default();
                ui.select_tab(id, cx);
                if e.click_count() == 2
                    && let Some(tab) = ui.tab(id)
                {
                    if let Some(group) = group {
                        ui.rename_tab(id, group_title.clone(), cx);
                        ui.rename_group = Some(group);
                    } else {
                        ui.rename_tab(id, ui.tab_title(tab), cx);
                    }
                }
            }))
            .when(!self.prefs.appearance.splits.locked, |el| {
                el.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<TabDrag>(move |s, _, _, _| {
                        s.border_color(rgb(p.blue)).bg(rgb(p.active))
                    })
                    .on_drop(cx.listener(move |ui, source: &TabDrag, window, cx| {
                        ui.drop_on_tab(source, id, top, window.mouse_position().x, cx);
                    }))
            })
            .into_any_element()
    }

    pub(crate) fn tabs_bar(&self, hidden: bool, width: f32, cx: &Context<Self>) -> Div {
        let p = self.terminal_theme();
        if let Some(find) = &self.find {
            return self.find_bar(find, p, cx);
        }
        let bg = p.bg;
        let fg = p.text;
        let light = p.light_surface();
        let overflow = self.tab_overflow;
        let workspace = cx.weak_entity();
        let scroll = self.tab_scroll.clone();
        let last_index =
            (self.desktop.groups.len() + usize::from(self.has_file_tabs())).saturating_sub(1);
        let bar = row()
            .id("tabs")
            .h_full()
            .min_w_0()
            .flex_1()
            .gap(px(TAB_GAP))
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
            .on_drop(cx.listener(|ui, source: &TabDrag, _, cx| {
                if !ui.layout_locked(cx)
                    && source.group.is_none()
                    && ui.prefs.appearance.splits.workspans
                {
                    ui.desktop.detach(source.id, None);
                    ui.select_tab(source.id, cx);
                }
            }))
            .children(
                self.desktop
                    .groups
                    .iter()
                    .filter_map(|w| self.tab(w.focus?))
                    .map(|t| self.tab_chip(t, true, p, cx)),
            )
            .children(self.file_session_tab(p, cx));
        let page = |back: bool, enabled: bool| {
            let (id, glyph, tip) = if back {
                (
                    "tabs-left",
                    "ChevronLeft",
                    self.t("向左滚动", "Scroll left"),
                )
            } else {
                ("tabs-right", CHEVRON, self.t("向右滚动", "Scroll right"))
            };
            p.icon_button(id, glyph)
                .size(px(BUTTON_WIDTH))
                .rounded_full()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .when(!enabled, |el| el.opacity(0.4).cursor_default())
                .when(enabled, |el| {
                    el.when(self.menu.is_none(), |el| el.tooltip(p.tip(tip)))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            let scroll = &ui.tab_scroll;
                            let delta = scroll.bounds().size.width * if back { 0.8 } else { -0.8 };
                            let next =
                                (scroll.offset().x + delta).clamp(-scroll.max_offset().x, px(0.));
                            scroll.set_offset(point(next, px(0.)));
                            ui.tab_hover = Default::default();
                            cx.notify();
                        }))
                })
        };
        row()
            .on_children_prepainted(move |_, window, _| {
                let content = scroll
                    .bounds_for_item(0)
                    .zip(scroll.bounds_for_item(last_index))
                    .map_or(0., |(first, last)| f32::from(last.right() - first.left()));
                let needed = TabOverflow::measure(
                    content,
                    width,
                    hidden,
                    scroll.offset().x.into(),
                    scroll.max_offset().x.into(),
                );
                if needed != overflow {
                    let workspace = workspace.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = workspace.update(cx, |ui, cx| {
                            ui.tab_overflow = needed;
                            if needed.is_some() != overflow.is_some() {
                                ui.reveal_focused_tab();
                            }
                            cx.notify();
                        });
                    });
                }
            })
            .flex_none()
            .h(px(BAR_HEIGHT))
            .px(px(BAR_PADDING))
            .gap(px(BUTTON_GAP))
            .bg(if light {
                sheen(mix(bg, fg, 4), mix(bg, fg, 10))
            } else {
                sheen(mix(bg, fg, 12), mix(bg, 0, 12))
            })
            .when(self.tabs_bottom(), |el| el.border_t_1().pb(px(1.)))
            .when(!self.tabs_bottom(), |el| el.border_b_1().pt(px(1.)))
            .border_color(rgb(if light { p.line } else { mix(bg, 0, 28) }))
            .when(hidden, |el| el.child(self.reveal_sidebar(p, cx)))
            .when_some(overflow, |el, state| el.child(page(true, state.back)))
            .child(bar)
            .when_some(overflow, |el, state| {
                el.child(page(false, state.forward)).child(
                    p.icon_button("tab-list", DOWN)
                        .size(px(BUTTON_WIDTH))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .when(self.menu.is_none(), |el| {
                            el.tooltip(p.tip(self.t("所有标签", "All tabs")))
                        })
                        .on_click(cx.listener(|ui, event: &ClickEvent, _, cx| {
                            ui.open_tab_list(event.position(), cx);
                        })),
                )
            })
    }

    pub(crate) fn reveal_focused_tab(&self) {
        if self.file_pane_visible() {
            self.tab_scroll.scroll_to_item(self.desktop.groups.len());
            return;
        }
        if let Some(idx) = self
            .desktop
            .groups
            .iter()
            .position(|w| Some(w.id) == self.desktop.selected)
        {
            self.tab_scroll.scroll_to_item(idx);
        }
        if let Some(tab) = self.desktop.focus()
            && let Some(leaf) = self.desktop.leaf(tab)
            && let Some(scroll) = self.strips.get(&leaf.id)
            && let Some(i) = leaf.tabs.iter().position(|&v| v == tab)
        {
            scroll.scroll_to_item(i);
        }
    }
}

#[test]
fn overflow_uses_the_unobstructed_strip_width() {
    assert!(TabOverflow::measure(404., 420., false, 0., 96.).is_none());
    assert!(TabOverflow::measure(372., 420., true, 0., 0.).is_none());
    assert!(TabOverflow::measure(373., 420., true, 0., 32.).is_some());
    let start = TabOverflow::measure(405., 420., false, 0., 96.).unwrap();
    assert!(!start.back && start.forward);
    let end = TabOverflow::measure(405., 420., false, -96., 96.).unwrap();
    assert!(end.back && !end.forward);
}

#[test]
fn active_tab_follows_terminal_tone_not_application_tone() {
    for light in [true, false] {
        let palette = Theme::new(light);
        let (selected, border, _) = tab_colors(palette, true);
        let (rest, inactive_border, _) = tab_colors(palette, false);
        assert_ne!(selected, rest);
        assert_ne!(border, inactive_border);
        assert_eq!(selected == palette.bg, light);
        assert!(crate::settings::contrast_ratio(selected, palette.text) > 4.5);
    }
}

#[test]
fn idle_live_tab_uses_neutral_status_dot_instead_of_terminal_cyan_accent() {
    let splits = crate::settings::terminal::SplitSettings::default();
    let terminal_theme = Theme {
        accent: 0x61d8d4,
        ..Theme::new(false)
    };
    assert_eq!(
        tab_status_color(true, None, None, false, &splits, terminal_theme),
        0x565f89
    );
    assert_eq!(
        tab_status_color(
            true,
            None,
            Some(Event::SessionStart),
            false,
            &splits,
            terminal_theme
        ),
        0x565f89
    );
    assert_eq!(
        tab_status_color(true, None, Some(Event::Running), false, &splits, terminal_theme),
        0x8b5cf6
    );
    assert_eq!(
        tab_status_color(true, None, Some(Event::Waiting), false, &splits, terminal_theme),
        splits.attention_color
    );
    assert_eq!(
        tab_status_color(true, None, Some(Event::Finished), false, &splits, terminal_theme),
        splits.done_color
    );
    assert_eq!(
        tab_status_color(true, None, Some(Event::Failure), false, &splits, terminal_theme),
        splits.failed_color
    );
    assert_eq!(
        tab_status_color(true, None, None, true, &splits, terminal_theme),
        terminal_theme.green
    );
    assert_eq!(
        tab_status_color(false, Some(0), None, false, &splits, terminal_theme),
        terminal_theme.muted
    );
    assert_eq!(
        tab_status_color(false, Some(1), None, false, &splits, terminal_theme),
        terminal_theme.red
    );
}
