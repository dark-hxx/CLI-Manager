use crate::settings::SideView;
use crate::{
    model::{Panel, Tool},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    CursorStyle, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Stateful, div, prelude::*, px,
    rgb,
};
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub struct Resize {
    start: f32,
    width: f32,
    left: bool,
}

pub fn widths(view: f32, compact: bool, left: u16, right: Option<u16>) -> (f32, f32) {
    let mut side = if compact { 0. } else { left as f32 };
    let mut dock = right.map(f32::from).unwrap_or(0.);
    // Preserve room to type on small displays, without changing saved widths.
    let room = (view - 44. - 420.).max(0.);
    if side + dock > room {
        if dock > 0. && room < 468. {
            side = 0.;
        } else if side > 0. {
            side = side.min(room - if dock > 0. { 272. } else { 0. });
        }
        dock = dock.min((room - side).max(0.));
    }
    (side, dock)
}

// Keep the hit target larger than the artwork. Only functional icons opt into the color set.
fn rail_tile(glyph: &'static str, top: u32, bottom: u32) -> Div {
    row()
        .size(px(14.))
        .justify_center()
        .rounded(px(3.5))
        .bg(sheen(top, bottom))
        .child(bold_icon(glyph, 11., 0xffffff))
}

fn rail_panel(panel: Panel, light: bool) -> Div {
    match panel {
        Panel::Files => col()
            .w(px(14.))
            .h(px(12.))
            .child(
                div()
                    .h(px(3.))
                    .w(px(7.))
                    .rounded_t(px(2.))
                    .bg(rgb(0x82b7ff)),
            )
            .child(
                div()
                    .mt(px(-1.))
                    .h(px(10.))
                    .rounded(px(1.8))
                    .bg(sheen(0xacd4ff, 0x3386fa))
                    .border_t_2()
                    .border_color(rgb(0x69a4fd)),
            ),
        Panel::Stats => {
            let bars = [
                (7., 0x47ae6a, 0x116034),
                (13., 0x74e390, 0x209449),
                (10., 0x55c775, 0x0c753a),
            ];
            row()
                .items_end()
                .gap(px(1.5))
                .h(px(14.))
                .children(bars.map(|(height, top, bottom)| {
                    div()
                        .w(px(3.4))
                        .h(px(height))
                        .rounded(px(1.4))
                        .bg(sheen(top, bottom))
                }))
        }
        Panel::Providers => {
            let (outgoing, incoming) = if light {
                (0x5842bf, 0x846eef)
            } else {
                (0x6457e8, 0x413d93)
            };
            col()
                .relative()
                .size(px(17.))
                .child(bold_icon("M4 7h16l-4-4 M20 7l-4 4", 16., outgoing))
                .child(div().absolute().top_0().left_0().child(bold_icon(
                    "M20 17H4l4-4 M4 17l4 4",
                    16.,
                    incoming,
                )))
        }
        Panel::Git => {
            let branch = "M5 3a2 2 0 1 0 0 4a2 2 0 1 0 0-4 M5 7v10 M5 17a2 2 0 1 0 0 4a2 2 0 1 0 0-4 M19 5a2 2 0 1 0 0 4a2 2 0 1 0 0-4 M18 9c0 6-10 2-13 6";
            row().child(filled_icon(
                branch,
                17.,
                if light { 0xc06900 } else { 0xffa000 },
            ))
        }
    }
}

impl Workspace {
    pub(crate) fn is_stats_open(&self) -> bool {
        self.prefs.panel == Some(Panel::Stats) || self.dual_dock()
    }

    pub(crate) fn resources_open(&self) -> bool {
        self.page == Page::Desk
            && self.is_stats_open()
            && self.preferences.side_view == SideView::Resources
    }
    fn show_side_view(&mut self, view: SideView, cx: &mut Context<Self>) {
        if self.page == Page::Desk && self.is_stats_open() && self.preferences.side_view != view {
            self.preferences.side_view = view;
            cx.notify();
        } else {
            self.toggle_panel(Panel::Stats, cx);
            self.preferences.side_view = view;
        }
    }
    fn dual_dock(&self) -> bool {
        let s = &self.prefs.appearance.sidebar;
        self.prefs.panel == Some(Panel::Git)
            && self.preferences.stats_beside_git
            && !s.single
            && !s.merged
    }

    pub(crate) fn dock_width(&self) -> u16 {
        self.prefs.right_width + if self.dual_dock() { 272 } else { 0 }
    }

    pub fn toggle_sidebar(&mut self, view: f32, cx: &mut Context<Self>) {
        // A narrow window cannot fit both sidebars. Make the left button useful there too.
        if self.page == Page::Desk
            && self.prefs.panel.is_some()
            && widths(view, false, self.prefs.left_width, Some(self.dock_width())).0 == 0.
        {
            self.catalog.clear_target();
            self.preferences.stats_beside_git = false;
            self.prefs.panel = None;
            self.compact = false;
            self.reload_panel(cx);
            self.save();
        } else {
            self.compact = !self.compact;
        }
        cx.notify();
    }

    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.navigate(Page::Desk, cx);
        self.catalog.clear_target();
        self.preferences.stats_beside_git = false;
        self.prefs.panel = Some(panel);
        self.reload_panel(cx);
        self.save();
    }
    pub fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let options = &self.prefs.appearance.sidebar;
        if self.page == Page::Desk && !options.merged && !options.single {
            match (self.prefs.panel, panel) {
                (Some(Panel::Git), Panel::Stats) => {
                    self.preferences.stats_beside_git = !self.preferences.stats_beside_git;
                    cx.notify();
                    return;
                }
                (Some(Panel::Stats), Panel::Git) => {
                    self.open_panel(Panel::Git, cx);
                    self.preferences.stats_beside_git = true;
                    cx.notify();
                    return;
                }
                (Some(Panel::Git), Panel::Git) if self.dual_dock() => {
                    self.open_panel(Panel::Stats, cx);
                    return;
                }
                _ => {}
            }
        }
        if self.page == Page::Desk && self.prefs.panel == Some(panel) {
            self.catalog.clear_target();
            self.prefs.panel = None;
            self.reload_panel(cx);
            self.save();
            cx.notify();
        } else {
            if panel == Panel::Providers {
                let app = self
                    .active()
                    .and_then(|id| self.tab(id))
                    .map(|tab| tab.tool)
                    .unwrap_or_else(|| self.default_tool());
                if matches!(app, Tool::Codex | Tool::Claude) {
                    self.provider_tool = app;
                }
            }
            self.open_panel(panel, cx);
        }
    }
    pub fn preview_file(&mut self, relative: PathBuf, cx: &mut Context<Self>) {
        // From Git: retain the status snapshot and read only the requested document.
        self.navigate(Page::Desk, cx);
        self.preferences.stats_beside_git = false;
        self.prefs.panel = Some(Panel::Files);
        self.save();
        self.open_preview(relative, cx);
    }

    pub fn divider(&self, left: bool, width: f32, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id(if left { "left-grip" } else { "right-grip" })
            .h_full()
            .flex_none()
            .w(px(4.))
            .bg(rgb(if self.dragging.is_some_and(|d| d.left == left) {
                p.accent
            } else {
                p.bg
            }))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |s| s.bg(rgb(p.accent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.dragging = Some(Resize {
                        left,
                        start: f32::from(e.position.x),
                        width,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }
    pub fn resize_dock(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.dragging else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_resize(cx);
            return;
        }
        let dx = f32::from(e.position.x) - drag.start;
        if drag.left {
            self.prefs.left_width = (drag.width + dx).clamp(196., 400.) as u16;
        } else {
            let extra = if self.dual_dock() { 272. } else { 0. };
            self.prefs.right_width = (drag.width - dx - extra).clamp(272., 820.) as u16;
        }
        cx.notify();
    }
    pub fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if self.dragging.take().is_some() {
            self.save();
            cx.notify();
        }
    }

    fn panel_button(
        &self,
        panel: Panel,
        rail: bool,
        show_label: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (glyph, color, label, hint) = match panel {
            Panel::Stats => (
                "M5 20v-6h2v6zM11 20V4h2v16zM17 20V9h2v11z",
                p.green,
                self.t("统计", "Stats"),
                self.t("实时统计", "Live stats").to_string(),
            ),
            Panel::Files => (
                FOLDER,
                p.blue,
                self.t("文件", "Files"),
                self.shortcut_tip("e", self.t("浏览文件", "Explorer")),
            ),
            Panel::Git => (
                BRANCH,
                if self.prefs.light { 0x996400 } else { 0xf1b353 },
                "Git",
                self.shortcut_tip("g", self.t("Git 变更", "Git changes")),
            ),
            Panel::Providers => (
                TRANSFER,
                if self.prefs.light { 0x6040bc } else { 0xb09afd },
                self.t("供应商", "Providers"),
                self.shortcut_tip("p", self.t("切换供应商", "Providers")),
            ),
        };
        let color = if !rail && crate::settings::contrast_ratio(p.bg, color) < 3. {
            p.accent
        } else {
            color
        };
        let active = self.page == Page::Desk
            && (panel != Panel::Stats || self.preferences.side_view == SideView::Stats)
            && (self.prefs.panel == Some(panel) || panel == Panel::Stats && self.is_stats_open());
        row()
            .id(format!(
                "{}-{label}",
                if rail { "rail-tab" } else { "dock-tab" }
            ))
            .rounded_md()
            .h(px(34.))
            .justify_center()
            .gap(px(5.))
            .cursor_pointer()
            .text_color(rgb(if active { color } else { p.sub }))
            .text_size(px(12.))
            .when(rail, |el| el.w(px(34.)).flex_none())
            .when(!rail, |el| el.flex_1().min_w_0())
            .when(active, |el| {
                el.bg(if self.prefs.light {
                    rgb(p.hover)
                } else {
                    gpui::rgba((color << 8) | 0x22)
                })
                .border_1()
                .border_color(gpui::rgba((color << 8) | 0x48))
            })
            .hover(move |s| s.bg(rgb(p.hover)))
            .when(rail && !self.prefs.appearance.general.classic, |el| {
                el.child(rail_panel(panel, self.prefs.light))
            })
            .when(!rail || self.prefs.appearance.general.classic, |el| {
                el.child(icon(glyph, if rail { 17. } else { 15. }, color))
            })
            .when(show_label, |el| el.child(label))
            .tooltip(p.tip(hint))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if panel == Panel::Stats && rail {
                    ui.show_side_view(SideView::Stats, cx);
                } else if rail {
                    ui.toggle_panel(panel, cx);
                } else {
                    ui.preferences.side_view = SideView::Stats;
                    ui.open_panel(panel, cx);
                }
            }))
    }

    pub fn dock(&self, panel: Panel, width: f32, cx: &Context<Self>) -> Div {
        let p = self.side_theme();
        if !self.dual_dock() {
            return self.dock_content(panel, width, p, cx);
        }
        if width >= 544. {
            row()
                .w(px(width))
                .h_full()
                .flex_none()
                .child(self.dock_content(Panel::Git, width - 272., p, cx))
                .child(
                    self.dock_content(Panel::Stats, 272., p, cx)
                        .border_l_1()
                        .border_color(rgb(p.line)),
                )
        } else {
            col()
                .w(px(width))
                .h_full()
                .flex_none()
                .child(
                    self.dock_content(Panel::Git, width, p, cx)
                        .h(gpui::relative(0.55)),
                )
                .child(
                    self.dock_content(Panel::Stats, width, p, cx)
                        .h(gpui::relative(0.45))
                        .border_t_1()
                        .border_color(rgb(p.line)),
                )
        }
    }

    fn dock_content(&self, panel: Panel, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let body = if self.project_id().is_none() && matches!(panel, Panel::Files | Panel::Git) {
            col()
                .flex_1()
                .justify_center()
                .items_center()
                .gap(px(14.))
                .child(text(
                    self.t("先选择项目目录", "Choose a project first"),
                    13.,
                    p.sub,
                ))
                .child(
                    p.button("dock-folder", self.t("新增终端", "Add terminal"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.new_project(None, cx))),
                )
        } else {
            match panel {
                Panel::Stats => self.stats_panel(p, cx),
                Panel::Git => self.git_panel(p, cx),
                Panel::Files => self.files_panel(p, cx),
                Panel::Providers => self.providers_panel(p, cx),
            }
        };
        col()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(
                row()
                    .h(px(49.))
                    .px(px(5.))
                    .gap(px(3.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .when(self.prefs.appearance.sidebar.merged, |e| {
                        e.children(
                            self.prefs
                                .appearance
                                .panels()
                                .chain(
                                    (!self.prefs.appearance.panels().any(|v| v == panel))
                                        .then_some(panel),
                                )
                                .map(|panel| self.panel_button(panel, false, width >= 332., p, cx)),
                        )
                    })
                    .when(!self.prefs.appearance.sidebar.merged, |e| {
                        e.child(
                            text(
                                match panel {
                                    Panel::Git => self.t("Git 变更", "Git changes"),
                                    Panel::Stats => self.side_name(),
                                    Panel::Files => self.t("文件", "Files"),
                                    Panel::Providers => self.t("供应商", "Providers"),
                                },
                                14.,
                                p.text,
                            )
                            .ml(px(9.))
                            .flex_1(),
                        )
                    })
                    .child(
                        p.icon_button(("close-dock", panel as usize), CROSS)
                            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_panel(panel, cx))),
                    ),
            )
            .child(body)
    }

    pub fn tool_rail(&self, p: Theme, hidden: bool, cx: &Context<Self>) -> Div {
        let sidebar = &self.prefs.appearance.sidebar;
        let shortcuts = sidebar.shortcuts;
        let classic = self.prefs.appearance.general.classic;
        let action = |id: &'static str, glyph: &'static str, tile: Div| {
            row()
                .id(id)
                .size(px(32.))
                .flex_none()
                .rounded_md()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .when(classic, |el| el.child(icon(glyph, 16., p.sub)))
                .when(!classic, |el| el.child(tile))
        };
        let extra = |view: SideView, id, glyph, label: &'static str, color| {
            action(id, glyph, rail_tile(glyph, color, color))
                .tooltip(p.tip(label))
                .when(
                    self.is_stats_open() && self.preferences.side_view == view,
                    |e| e.bg(rgb(p.hover)),
                )
                .on_click(cx.listener(move |ui, _, _, cx| ui.show_side_view(view, cx)))
        };
        let fullscreen = "M3 10V4h6M15 4h6v6M21 14v6h-6M9 20H3v-6";
        let clock = "M12 3a9 9 0 1 1 0 18 9 9 0 1 1 0-18 M12 7v5l4 2";
        div().h_full().w(px(44.)).flex_none().child(
            col()
                .id("terminal-rail-scroll")
                .overflow_y_scroll()
                .w(px(44.))
                .h_full()
                .flex_none()
                .items_center()
                .bg(rgb(if self.prefs.light || classic {
                    p.nav
                } else {
                    crate::style::darken(p.bg)
                }))
                .border_l_1()
                .border_color(rgb(p.line))
                .py(px(8.))
                .gap(px(6.))
                .child(
                    action(
                        "rail-shell",
                        ADD,
                        rail_tile("M12 5v14M5 12h14", 0x68e4a5, 0x21be75),
                    )
                    .tooltip(p.tip(self.shortcut_tip("t", self.t("新建终端", "New terminal"))))
                    .on_click(cx.listener(|ui, _, _, cx| ui.new_shell(cx))),
                )
                .when(shortcuts[0], |e| {
                    e.child(
                        action(
                            "rail-templates",
                            COMMAND,
                            rail_tile(COMMAND, 0xeaa7d8, 0xba62b6),
                        )
                        .tooltip(p.tip(
                            self.shortcut_tip("templates", self.t("命令模板", "Command templates")),
                        ))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.navigate(Page::Settings, cx);
                            ui.section = crate::settings::Section::Templates;
                        })),
                    )
                })
                .when(shortcuts[1], |e| {
                    e.child(
                        action(
                            "rail-fullscreen",
                            fullscreen,
                            rail_tile(fullscreen, 0x90baff, 0x477def),
                        )
                        .tooltip(p.tip(
                            self.shortcut_tip(
                                "fullscreen",
                                self.t("切换全屏", "Toggle fullscreen"),
                            ),
                        ))
                        .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen())),
                    )
                })
                .when(shortcuts[2], |e| {
                    e.child(
                        action(
                            "rail-sessions",
                            clock,
                            row()
                                .size(px(14.))
                                .rounded_full()
                                .justify_center()
                                .bg(sheen(0xfbe28b, 0xe8b335))
                                .child(bold_icon("M12 5v7l5 3", 13., 0xffffff)),
                        )
                        .tooltip(p.tip(
                            self.shortcut_tip("sessions", self.t("历史会话", "Session history")),
                        ))
                        .on_click(
                            cx.listener(|ui, _, _, cx| ui.open_sessions(ui.project_id(), cx)),
                        ),
                    )
                })
                .when(sidebar.extra[0], |e| {
                    e.child(extra(
                        SideView::Timeline,
                        "rail-timeline",
                        "M3 6h18M3 12h12M3 18h7M17 13l5 4-5 4z",
                        self.t("时间轴", "Timeline"),
                        0x9b85dd,
                    ))
                })
                .when(hidden, |el| {
                    el.child(
                        p.icon_button("rail-history", HISTORY)
                            .size(px(32.))
                            .tooltip(p.tip(self.t("启动记录", "Recent launches")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::History, cx))),
                    )
                })
                .children(
                    self.prefs
                        .appearance
                        .panels()
                        .map(|panel| self.panel_button(panel, true, false, p, cx)),
                )
                .when(sidebar.extra[1], |e| {
                    e.child(extra(
                        SideView::Resources,
                        "rail-resources",
                        "M2 12h5l3-8 4 16 3-8h5",
                        self.t("系统资源监控", "System resources"),
                        0x46bca6,
                    ))
                })
                .when(sidebar.extra[2], |e| {
                    e.child(extra(
                        SideView::Tasks,
                        "rail-tasks",
                        "M3 6l2 2 4-5M12 6h9M3 15l2 2 4-5M12 15h9",
                        self.t("后台任务", "Background tasks"),
                        0xe1a348,
                    ))
                })
                .child(div().flex_1())
                .when(sidebar.cpu_cat, |e| e.child(self.cpu_cat(p)))
                .child(
                    p.icon_button("language", GLOBE)
                        .size(px(32.))
                        .tooltip(p.tip(self.t("切换至 English", "Switch to 简体中文")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.toggle_language(cx))),
                )
                .child(
                    p.icon_button("theme", if self.prefs.light { MOON } else { SUN })
                        .size(px(32.))
                        .tooltip(p.tip(self.t("切换主题", "Change theme")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.prefs.appearance.general.follow = false;
                            ui.prefs.light = !ui.prefs.light;
                            ui.save();
                            cx.notify();
                        })),
                )
                .when(hidden, |el| {
                    el.child(
                        p.icon_button("rail-settings", GEAR)
                            .size(px(32.))
                            .tooltip(p.tip(self.t("设置  Ctrl+,", "Settings  Ctrl+,")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_settings(cx))),
                    )
                }),
        )
    }
}

#[test]
fn narrow_dock_does_not_cover_terminal() {
    assert_eq!(widths(820., false, 248, Some(400)), (0., 356.));
    assert_eq!(widths(1180., false, 248, Some(330)), (248., 330.));
    assert_eq!(widths(1000., false, 300, Some(440)), (264., 272.));
}
