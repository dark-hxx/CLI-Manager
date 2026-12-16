use crate::settings::SideView;
use crate::{
    model::{Panel, Tool, WorkspaceLayout},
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
    sidebar: bool,
    grows_right: bool,
}

const GRIP: f32 = 4.;
const RAIL: f32 = 44.;

pub(crate) struct Widths {
    pub sidebar: f32,
    pub dock: f32,
    pub terminal: f32,
}

impl Widths {
    pub fn sidebar_total(&self) -> f32 {
        if self.sidebar > 0. {
            self.sidebar + GRIP
        } else {
            0.
        }
    }
}

// 左右停靠都按实际占用计算；在窄窗临时收起项目栏，不改变持久化的宽度和可见性。
fn widths(view: f32, layout: WorkspaceLayout, project_width: u16, panel: Option<u16>) -> Widths {
    // 隐藏辅助面板时仍可通过竖向工具栏唤回它（与原版 frame 和 actions 的职责一致）。
    let panel = panel.filter(|_| !layout.panel_hidden);
    let room = (view - RAIL - 420.).max(0.);
    let mut free = room;
    let sidebar_budget = room - GRIP - if panel.is_some() { 272. + GRIP } else { 0. };
    let sidebar = if layout.sidebar_hidden || sidebar_budget < 196. {
        0.
    } else {
        let width = f32::from(project_width).min(sidebar_budget);
        free -= width + GRIP;
        width
    };
    let dock = if let Some(width) = panel {
        let width = f32::from(width).min((free - GRIP).max(0.));
        free -= width + GRIP;
        width
    } else {
        0.
    };
    Widths {
        sidebar,
        dock,
        terminal: view - RAIL - (room - free),
    }
}

impl Resize {
    fn new(sidebar: bool, start: f32, width: f32, layout: WorkspaceLayout) -> Self {
        let grows_right = if sidebar {
            !layout.sidebar_right
        } else {
            layout.panel_left
        };
        Self {
            start,
            width,
            sidebar,
            grows_right,
        }
    }

    fn width_at(self, x: f32) -> f32 {
        let delta = x - self.start;
        if self.grows_right {
            self.width + delta
        } else {
            self.width - delta
        }
    }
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
        !self.prefs.workspace_layout.panel_hidden
            && (self.prefs.panel == Some(Panel::Stats) || self.dual_dock())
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

    pub(crate) fn workspace_widths(&self, viewport: f32) -> Widths {
        let panel = self.prefs.panel.filter(|_| self.page == Page::Desk);
        let layout = self.prefs.workspace_layout;
        let measured = widths(
            viewport,
            layout,
            self.prefs.left_width,
            panel.map(|_| self.dock_width()),
        );
        // 缩窄窗口也不能把正在接收输入的目录编辑框挤出视口。
        if measured.sidebar == 0. && self.tree_edit.as_ref().is_some_and(|e| e.tab.is_none()) {
            return widths(
                viewport,
                WorkspaceLayout {
                    sidebar_hidden: false,
                    ..layout
                },
                self.prefs.left_width,
                None,
            );
        }
        measured
    }

    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.prefs.workspace_layout.panel_hidden = false;
        self.navigate(Page::Desk, cx);
        self.catalog.clear_target();
        self.preferences.stats_beside_git = false;
        self.prefs.panel = Some(panel);
        self.reload_panel(cx);
        self.save();
    }
    pub fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if self.prefs.workspace_layout.panel_hidden {
            self.prefs.workspace_layout.panel_hidden = false;
            if self.page == Page::Desk
                && (self.prefs.panel == Some(panel) || panel == Panel::Stats && self.dual_dock())
            {
                self.save();
                cx.notify();
                return;
            }
        }
        let options = &self.prefs.appearance.sidebar;
        if self.page == Page::Desk && !options.merged && !options.single {
            match (self.prefs.panel, panel) {
                (Some(Panel::Git), Panel::Stats) => {
                    self.preferences.stats_beside_git = !self.preferences.stats_beside_git;
                    self.save();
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
        self.prefs.workspace_layout.panel_hidden = false;
        self.navigate(Page::Desk, cx);
        self.preferences.stats_beside_git = false;
        self.prefs.panel = Some(Panel::Files);
        self.save();
        self.open_preview(relative, cx);
    }

    pub fn divider(
        &self,
        sidebar: bool,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(if sidebar {
                "project-grip"
            } else {
                "panel-grip"
            })
            .h_full()
            .flex_none()
            .w(px(GRIP))
            .bg(rgb(
                if self.dragging.is_some_and(|d| d.sidebar == sidebar) {
                    p.accent
                } else {
                    p.bg
                },
            ))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |s| s.bg(rgb(p.accent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.dragging = Some(Resize::new(
                        sidebar,
                        e.position.x.into(),
                        width,
                        ui.prefs.workspace_layout,
                    ));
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
        let width = drag.width_at(e.position.x.into());
        if drag.sidebar {
            self.prefs.left_width = width.clamp(196., 400.) as u16;
        } else {
            let extra = if self.dual_dock() { 272. } else { 0. };
            self.prefs.right_width = (width - extra).clamp(272., 820.) as u16;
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
            && !self.prefs.workspace_layout.panel_hidden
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
                .when(self.prefs.workspace_layout.panel_left, |el| {
                    el.flex_row_reverse()
                })
                .child(self.dock_content(Panel::Git, width - 272., p, cx))
                .child(
                    self.dock_content(Panel::Stats, 272., p, cx)
                        .when(self.prefs.workspace_layout.panel_left, |el| el.border_r_1())
                        .when(!self.prefs.workspace_layout.panel_left, |el| {
                            el.border_l_1()
                        })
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
        let show_tasks = sidebar.extra[2] || self.tabs.iter().any(|tab| tab.parked);
        let tasks = || {
            let count = self.background_tasks().count();
            let tile = col()
                .size(px(18.))
                .relative()
                .child(filled_icon("M1 13l11 6 11-6v4l-11 6-11-6z", 18., 0x8e4766).absolute())
                .child(filled_icon("M1 8l11 6 11-6v4l-11 6-11-6z", 18., 0xc36b88).absolute())
                .child(filled_icon("M1 7L12 1L23 7L12 13Z", 18., 0xf29abb).absolute());
            action("rail-tasks", LAYERS, tile)
                .relative()
                .tooltip(p.tip(self.t("后台任务", "Background tasks")))
                .when(count > 0, |e| {
                    e.child(
                        text(count.to_string(), 10., 0xffffff)
                            .absolute()
                            .top(px(0.))
                            .right(px(0.))
                            .rounded_full()
                            .px(px(3.))
                            .bg(rgb(p.red)),
                    )
                })
                .when(self.menu.as_ref().is_some_and(|m| m.tasks), |e| {
                    e.bg(rgb(p.hover))
                })
                .on_click(
                    cx.listener(|ui, e: &gpui::ClickEvent, _, cx| ui.open_tasks(e.position(), cx)),
                )
        };
        div().h_full().w(px(RAIL)).flex_none().child(
            col()
                .id("terminal-rail-scroll")
                .overflow_y_scroll()
                .w(px(RAIL))
                .h_full()
                .flex_none()
                .items_center()
                .bg(rgb(if self.prefs.light || classic {
                    p.nav
                } else {
                    crate::style::darken(p.bg)
                }))
                .when(self.prefs.workspace_layout.panel_left, |el| el.border_r_1())
                .when(!self.prefs.workspace_layout.panel_left, |el| {
                    el.border_l_1()
                })
                .border_color(rgb(p.line))
                .py(px(8.))
                .gap(px(6.))
                .child(
                    action(
                        "rail-shell",
                        ADD,
                        rail_tile("M12 5v14M5 12h14", 0x68e4a5, 0x21be75),
                    )
                    .tooltip(p.tip(self.shortcut_tip(
                        "t",
                        self.t(
                            "新建终端 · 右键选择类型",
                            "New terminal · Right-click for types",
                        ),
                    )))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|ui, e: &MouseDownEvent, _, cx| ui.launch_menu(e.position, cx)),
                    )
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
                .when(
                    show_tasks && !self.prefs.appearance.panels().any(|v| v == Panel::Files),
                    |e| e.child(tasks()),
                )
                .children(self.prefs.appearance.panels().map(|panel| {
                    col()
                        .flex_none()
                        .child(self.panel_button(panel, true, false, p, cx))
                        .when(panel == Panel::Files && show_tasks, |e| {
                            e.gap(px(6.)).child(tasks())
                        })
                }))
                .when(sidebar.extra[1], |e| {
                    e.child(extra(
                        SideView::Resources,
                        "rail-resources",
                        "M2 12h5l3-8 4 16 3-8h5",
                        self.t("系统资源监控", "System resources"),
                        0x46bca6,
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
    for sidebar_right in [false, true] {
        for panel_left in [false, true] {
            let layout = WorkspaceLayout {
                sidebar_right,
                panel_left,
                ..Default::default()
            };
            let narrow = widths(820., layout, 248, Some(400));
            assert_eq!(
                (narrow.sidebar, narrow.dock, narrow.terminal),
                (0., 352., 420.)
            );
            let wide = widths(1180., layout, 248, Some(330));
            assert_eq!((wide.sidebar, wide.dock), (248., 330.));
            let mid = widths(1000., layout, 300, Some(440));
            assert_eq!((mid.sidebar, mid.dock, mid.terminal), (256., 272., 420.));
            let hidden = widths(
                820.,
                WorkspaceLayout {
                    panel_hidden: true,
                    ..layout
                },
                248,
                Some(400),
            );
            assert_eq!(
                (hidden.sidebar, hidden.dock, hidden.terminal),
                (248., 0., 524.)
            );
            let project = Resize::new(true, 10., 250., layout);
            assert_eq!(
                project.width_at(16.),
                if sidebar_right { 244. } else { 256. }
            );
            let auxiliary = Resize::new(false, 10., 330., layout);
            assert_eq!(
                auxiliary.width_at(16.),
                if panel_left { 336. } else { 324. }
            );
        }
    }
}
