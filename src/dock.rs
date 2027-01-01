use crate::settings::SideView;
use crate::{
    model::{Panel, PanelWidths, SIDEBAR_MAX, SIDEBAR_MIN, Settings, Tool, WorkspaceLayout},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    CursorStyle, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Stateful, Window, div,
    prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub struct Resize {
    start: f32,
    width: f32,
    sidebar: bool,
    grows_right: bool,
}

const GRIP: f32 = 4.;
const WELL_INSET: f32 = 6.;
pub(crate) const COMPACT_SIDEBAR: f32 = 64.;
const RAIL: f32 = 38.;
const RAIL_BUTTON: f32 = RAIL - 8.;
const DOCK_MIN: f32 = 272.;
const TERMINAL_MIN: f32 = 420.;

fn side_limit(view: f32) -> f32 {
    (view * 0.45).min(f32::from(SIDEBAR_MAX))
}
pub(crate) const TREE_ROW: f32 = 26.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailAction {
    Panel(Panel),
    Resources,
    Tasks,
}

impl Page {
    pub(crate) fn well_inset(self, fullscreen: bool) -> f32 {
        if self == Self::Desk && !fullscreen {
            WELL_INSET
        } else {
            0.
        }
    }
}

pub(crate) fn tree_indent(depth: usize) -> f32 {
    8. + depth.min(7) as f32 * 14.
}

impl Theme {
    pub(crate) fn panel_header(self) -> Div {
        row()
            .h(px(36.))
            .flex_none()
            .px(px(8.))
            .gap(px(4.))
            .bg(rgb(self.panel))
            .border_b_1()
            .border_color(rgb(self.line))
    }

    pub(crate) fn panel_message(self, glyph: &'static str, label: &str, color: u32) -> Div {
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(14.))
            .child(self.home(glyph, 20., color))
            .child(
                text(label, 12., self.sub)
                    .line_height(px(18.))
                    .text_center(),
            )
    }

    pub(crate) fn panel_card(self, selected: bool) -> Div {
        col()
            .flex_none()
            .min_w_0()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if selected { self.accent } else { self.line }))
            .bg(rgb(if selected { self.active } else { self.panel }))
    }
}

pub(crate) struct Widths {
    pub sidebar: f32,
    pub dock: f32,
    pub terminal: f32,
}

// 左右停靠都按实际占用计算；在窄窗临时收起项目栏，不改变持久化的宽度和可见性。
fn widths(view: f32, layout: WorkspaceLayout, project_width: u16, panel: Option<u16>) -> Widths {
    // 隐藏辅助面板时仍可通过竖向工具栏唤回它（与原版 frame 和 actions 的职责一致）。
    let panel = panel.filter(|_| !layout.panel_hidden);
    let room = (view - RAIL - TERMINAL_MIN).max(0.);
    let mut free = room;
    let sidebar_budget = room - panel.map_or(0., |w| DOCK_MIN.min(f32::from(w)) + GRIP);
    let sidebar = if layout.sidebar_hidden || sidebar_budget < COMPACT_SIDEBAR {
        0.
    } else if layout.sidebar_collapsed.unwrap_or(view < 900.)
        || sidebar_budget < f32::from(SIDEBAR_MIN)
    {
        COMPACT_SIDEBAR
    } else {
        f32::from(project_width)
            .min(sidebar_budget)
            .min(side_limit(view))
    };
    free -= sidebar;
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

    fn panel_at(&mut self, x: f32, extra: f32, min: u16, limit: f32) -> u16 {
        let raw = self.width_at(x) - extra;
        let width = raw.clamp(f32::from(min), limit.max(f32::from(min)));
        if width != raw {
            self.width = width + extra;
            self.start = x;
        }
        width.round() as u16
    }
}

impl Settings {
    fn panel_size(&self, panel: Panel, view: SideView) -> (u16, u16) {
        if self.appearance.sidebar.merged {
            let min = if panel == Panel::Files {
                PanelWidths::default().files
            } else {
                300
            };
            return (self.right_width.clamp(min, SIDEBAR_MAX), min);
        }
        let min = PanelWidths::default().get(panel, view);
        (
            self.panel_widths.get(panel, view).clamp(min, SIDEBAR_MAX),
            min,
        )
    }

    fn set_panel_size(&mut self, panel: Panel, view: SideView, width: u16) {
        if self.appearance.sidebar.merged {
            self.panel_widths.merged_resized = true;
            self.right_width = width;
        } else {
            *self.panel_widths.slot(panel, view) = width;
        }
    }
}

impl Workspace {
    fn chat_focused(&self) -> bool {
        self.page == Page::Desk
            && !self.file_pane_visible()
            && self
                .current()
                .and_then(|g| g.focus)
                .is_some_and(|id| self.chat_shown(id))
    }

    fn chat_hiding_stats(&self) -> bool {
        self.chat_options().focus_hide_stats
            && self.preferences.chat_stats_override != Some(false)
            && self.chat_focused()
    }

    pub(crate) fn effective_panel_hidden(&self) -> bool {
        self.prefs.workspace_layout.panel_hidden
            || (self.prefs.panel == Some(Panel::Stats) && self.chat_hiding_stats())
    }

    pub(crate) fn is_stats_open(&self) -> bool {
        !self.effective_panel_hidden()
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
        self.refresh_stats();
    }
    fn raw_dual_dock(&self) -> bool {
        let s = &self.prefs.appearance.sidebar;
        self.prefs.panel == Some(Panel::Git)
            && self.preferences.stats_beside_git
            && !s.single
            && !s.merged
    }
    fn dual_dock(&self) -> bool {
        self.raw_dual_dock() && !self.chat_hiding_stats()
    }

    fn extra_width(&self) -> u16 {
        if self.dual_dock() {
            self.prefs
                .panel_size(Panel::Stats, self.preferences.side_view)
                .0
        } else {
            0
        }
    }

    pub(crate) fn show_workspace_tools(&self) -> bool {
        !matches!(self.page, Page::Settings | Page::Sessions)
    }

    pub(crate) fn workspace_widths(&self, window: &Window) -> Widths {
        let viewport = f32::from(window.viewport_size().width);
        let inset = self.page.well_inset(window.is_fullscreen());
        let panel = self.prefs.panel.filter(|_| self.page == Page::Desk);
        let mut layout = self.prefs.workspace_layout;
        layout.sidebar_hidden |= self.immersive;
        layout.panel_hidden = self.effective_panel_hidden();
        layout
            .sidebar_collapsed
            .get_or_insert(viewport < 900. && !self.sidebar_files_visible());
        let available = viewport - 2. * inset
            + if self.show_workspace_tools() {
                0.
            } else {
                RAIL
            };
        let measured = widths(
            available,
            layout,
            self.prefs.left_width,
            panel.map(|p| {
                let (width, min) = self.prefs.panel_size(p, self.preferences.side_view);
                width.min((side_limit(available) as u16).max(min)) + self.extra_width()
            }),
        );
        // 缩窄窗口也不能把正在接收输入的目录编辑框挤出视口。
        if measured.sidebar <= COMPACT_SIDEBAR
            && (self.sidebar_files_visible()
                || self
                    .tree_edit
                    .as_ref()
                    .is_some_and(|edit| edit.tab.is_none()))
        {
            return widths(
                available,
                WorkspaceLayout {
                    sidebar_hidden: false,
                    sidebar_collapsed: Some(false),
                    ..layout
                },
                self.prefs.left_width,
                None,
            );
        }
        measured
    }

    pub(crate) fn collapse_projects(
        &mut self,
        collapsed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.workspace_layout.sidebar_collapsed = Some(collapsed);
        if !collapsed && self.workspace_widths(window).sidebar <= COMPACT_SIDEBAR {
            self.prefs.workspace_layout.panel_hidden = true;
        }
        self.save();
        cx.notify();
    }

    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.prefs.workspace_layout.panel_hidden = false;
        if panel == Panel::Stats {
            self.preferences.chat_stats_override = Some(false);
        }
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
            if panel == Panel::Stats && self.chat_hiding_stats() {
                self.preferences.chat_stats_override = Some(false);
            }
            if self.page == Page::Desk
                && (self.prefs.panel == Some(panel) || panel == Panel::Stats && self.dual_dock())
            {
                self.save();
                cx.notify();
                return;
            }
        }
        if panel == Panel::Stats && (self.prefs.panel == Some(Panel::Stats) || self.raw_dual_dock())
        {
            if self.chat_hiding_stats() {
                self.preferences.chat_stats_override = Some(false);
                cx.notify();
                return;
            }
            if self.chat_options().focus_hide_stats
                && self.preferences.chat_stats_override == Some(false)
                && self.chat_focused()
            {
                self.preferences.chat_stats_override = None;
                cx.notify();
                return;
            }
        }
        let options = &self.prefs.appearance.sidebar;
        if self.page == Page::Desk && !options.merged && !options.single {
            match (self.prefs.panel, panel) {
                (Some(Panel::Git), Panel::Stats) => {
                    self.preferences.stats_beside_git = !self.preferences.stats_beside_git;
                    if self.preferences.stats_beside_git {
                        self.preferences.chat_stats_override = Some(false);
                    }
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
            .when(sidebar, |grip| {
                grip.absolute()
                    .top_0()
                    .when(self.prefs.workspace_layout.sidebar_right, |el| el.left_0())
                    .when(!self.prefs.workspace_layout.sidebar_right, |el| {
                        el.right_0()
                    })
            })
            .when(!sidebar, |grip| {
                grip.bg(rgb(p.bg)).border_l_1().border_color(rgb(p.line))
            })
            .when(
                self.dragging.is_some_and(|drag| drag.sidebar == sidebar),
                |grip| grip.bg(rgb(p.line)),
            )
            .cursor(CursorStyle::ResizeLeftRight)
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
    pub fn resize_dock(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(mut drag) = self.dragging else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_resize(cx);
            return;
        }
        let measured = self.workspace_widths(window);
        let spare = (measured.terminal - TERMINAL_MIN).max(0.);
        let available = f32::from(window.viewport_size().width)
            - 2. * self.page.well_inset(window.is_fullscreen());
        let cap = side_limit(available);
        let x = e.position.x.into();
        let width = drag.width_at(x);
        if drag.sidebar {
            self.prefs.workspace_layout.sidebar_collapsed = Some(width < 140.);
            if width >= 140. {
                let reserve = (measured.dock - DOCK_MIN).max(0.);
                let max = cap.min(measured.sidebar + spare + reserve);
                if width > max {
                    self.prefs.left_width = drag.panel_at(x, 0., SIDEBAR_MIN, max);
                    self.dragging = Some(drag);
                } else {
                    self.prefs.left_width = (width as u16).max(SIDEBAR_MIN);
                }
            }
        } else if let Some(panel) = self.prefs.panel {
            let view = self.preferences.side_view;
            let (_, min) = self.prefs.panel_size(panel, view);
            let extra = f32::from(self.extra_width());
            let effective_extra = if measured.dock >= extra + f32::from(min) {
                extra
            } else {
                0.
            };
            let width = drag.panel_at(
                x,
                effective_extra,
                min,
                cap.min(measured.dock + spare - effective_extra),
            );
            self.prefs.set_panel_size(panel, view, width);
            self.dragging = Some(drag);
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
        let (glyph, label, hint) = match panel {
            Panel::Stats => (
                symbols::STATS,
                self.t("统计", "Stats"),
                self.t("实时统计", "Live stats").to_owned(),
            ),
            Panel::Files => (
                symbols::FILES,
                self.t("文件", "Files"),
                self.shortcut_tip("e", self.t("浏览文件", "Explorer")),
            ),
            Panel::Git => (
                symbols::GIT,
                "Git",
                self.shortcut_tip("g", self.t("Git 变更", "Git changes")),
            ),
            Panel::Providers => (
                symbols::PROVIDERS,
                self.t("供应商", "Providers"),
                self.shortcut_tip("p", self.t("切换供应商", "Providers")),
            ),
        };
        let color = glyph.color(p);
        let active = self.page == Page::Desk
            && !self.effective_panel_hidden()
            && (panel != Panel::Stats || self.preferences.side_view == SideView::Stats)
            && (self.prefs.panel == Some(panel) || panel == Panel::Stats && self.is_stats_open());
        row()
            .id(format!(
                "{}-{label}",
                if rail { "rail-tab" } else { "dock-tab" }
            ))
            .rounded_md()
            .h(px(26.))
            .justify_center()
            .gap(px(5.))
            .cursor_pointer()
            .text_color(rgb(if active { color } else { p.sub }))
            .text_size(px(12.))
            .when(rail, |el| {
                el.size(px(RAIL_BUTTON)).rounded(px(9.)).flex_none()
            })
            .when(!rail, |el| el.flex_1().min_w_0())
            .when(active, |el| {
                el.bg(if p.light_surface() {
                    rgb(p.active)
                } else {
                    gpui::rgba((color << 8) | 0x22)
                })
                .border_1()
                .border_color(gpui::rgba((color << 8) | 0x48))
            })
            .hover(move |s| s.bg(rgb(p.hover)))
            .active(move |style| style.bg(rgb(p.pressed)))
            .child(p.symbol(glyph, if rail { 16. } else { 15. }))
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
        let extra = f32::from(self.extra_width());
        if width >= extra + f32::from(PanelWidths::default().git) {
            row()
                .w(px(width))
                .h_full()
                .flex_none()
                .when(self.prefs.workspace_layout.panel_left, |el| {
                    el.flex_row_reverse()
                })
                .child(self.dock_content(Panel::Git, width - extra, p, cx))
                .child(
                    self.dock_content(Panel::Stats, extra, p, cx)
                        .when(self.prefs.workspace_layout.panel_left, |el| el.border_r_1())
                        .when(!self.prefs.workspace_layout.panel_left, |el| {
                            el.border_l_1()
                        })
                        .border_color(rgb(p.line)),
                )
        } else {
            let git_share = if self.git.reviewing() { 0.75 } else { 0.60 };
            col()
                .w(px(width))
                .h_full()
                .flex_none()
                .child(
                    self.dock_content(Panel::Git, width, p, cx)
                        .h(gpui::relative(git_share)),
                )
                .child(
                    self.dock_content(Panel::Stats, width, p, cx)
                        .h(gpui::relative(1. - git_share))
                        .border_t_1()
                        .border_color(rgb(p.line)),
                )
        }
    }

    fn dock_content(&self, panel: Panel, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let empty = self.project_id().is_none()
            && match panel {
                Panel::Files | Panel::Git => self.remote_scope().is_none(),
                _ => false,
            };
        let body = if empty {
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
                Panel::Git => self.git_panel(width, p, cx),
                Panel::Files => self.files_panel(p, cx),
                Panel::Providers => self.providers_panel(p, cx),
            }
        };
        let dock = col()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(p.bg));
        // 独立面板自带标题栏时仅在合并模式保留切换入口。
        let files_header = panel == Panel::Files && self.work_scope().is_some();
        if !self.prefs.appearance.sidebar.merged && (files_header || panel == Panel::Stats) {
            return dock.child(body);
        }
        dock.child(
            p.panel_header()
                .gap(px(3.))
                .bg(sheen(crate::settings::mix(p.bg, p.text, 5), p.bg))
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
                            13.,
                            p.text,
                        )
                        .ml(px(4.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                })
                .when(!files_header, |el| {
                    el.child(
                        p.icon_button(("close-dock", panel as usize), CROSS)
                            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_panel(panel, cx))),
                    )
                }),
        )
        .child(body)
    }

    pub fn tool_rail(&self, hidden: bool, fullscreen: bool, cx: &Context<Self>) -> Div {
        let p = self.side_theme();
        let sidebar = &self.prefs.appearance.sidebar;
        let shortcuts = sidebar.shortcuts;
        let action = |id: &'static str, glyph| {
            row()
                .id(id)
                .size(px(RAIL_BUTTON))
                .flex_none()
                .rounded(px(9.))
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .active(move |style| style.bg(rgb(p.pressed)))
                .child(p.symbol(glyph, 16.))
        };
        let extra = |view: SideView, id, glyph, label: &'static str| {
            action(id, glyph)
                .tooltip(p.tip(label))
                .when(
                    self.is_stats_open() && self.preferences.side_view == view,
                    |e| e.bg(rgb(p.hover)),
                )
                .on_click(cx.listener(move |ui, _, _, cx| ui.show_side_view(view, cx)))
        };
        let parked = !sidebar.extra[1] && self.tabs.iter().any(|tab| tab.parked);
        let tasks = || {
            let count = self.background_tasks().count();
            action("rail-tasks", symbols::LAYERS)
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
                .bg(rgb(p.bg))
                .when(self.prefs.workspace_layout.panel_left, |el| el.border_r_1())
                .when(!self.prefs.workspace_layout.panel_left, |el| {
                    el.border_l_1()
                })
                .border_color(rgb(p.line))
                .py(px(6.))
                .gap(px(8.))
                .child(
                    action("rail-shell", symbols::NEW)
                        .tooltip(p.tip(self.shortcut_tip(
                            "t",
                            self.t(
                                "新建终端 · 右键选择类型",
                                "New terminal · Right-click for types",
                            ),
                        )))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                                ui.launch_menu(e.position, cx)
                            }),
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.new_shell(cx))),
                )
                .when(shortcuts[0], |e| {
                    e.child(
                        action("rail-templates", symbols::TEMPLATE.classic(COMMAND))
                            .when(self.quick_target().is_none(), |button| {
                                button.tooltip(p.tip(self.shortcut_tip(
                                    "templates",
                                    self.t("命令模板", "Command templates"),
                                )))
                            })
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_quick_templates(cx))),
                    )
                })
                .when(shortcuts[1], |e| {
                    e.child(
                        action(
                            "rail-fullscreen",
                            if fullscreen {
                                symbols::EXIT
                            } else {
                                symbols::FULL
                            },
                        )
                        .tooltip(p.tip(self.shortcut_tip(
                            "fullscreen",
                            if fullscreen {
                                self.t("退出终端全屏", "Exit terminal fullscreen")
                            } else {
                                self.t("终端全屏", "Terminal fullscreen")
                            },
                        )))
                        .on_click(
                            cx.listener(|ui, _, window, cx| ui.toggle_fullscreen(window, cx)),
                        ),
                    )
                })
                .when(shortcuts[2], |e| {
                    e.child(
                        action("rail-sessions", symbols::HISTORY)
                            .tooltip(p.tip(
                                self.shortcut_tip(
                                    "sessions",
                                    self.t("历史会话", "Session history"),
                                ),
                            ))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                let tool = ui
                                    .current()
                                    .and_then(|g| g.focus)
                                    .and_then(|id| ui.tab(id))
                                    .map(|t| t.tool);
                                ui.open_sessions_for(ui.project_id(), tool, cx)
                            })),
                    )
                })
                .children(
                    self.prefs
                        .appearance
                        .rail_actions()
                        .into_iter()
                        .filter(|&(action, on)| on || (action == RailAction::Tasks && parked))
                        .map(|(action, _)| match action {
                            RailAction::Panel(panel) => {
                                self.panel_button(panel, true, false, p, cx)
                            }
                            RailAction::Resources => extra(
                                SideView::Resources,
                                "rail-resources",
                                symbols::CPU,
                                self.t("系统资源监控", "System resources"),
                            ),
                            RailAction::Tasks => tasks(),
                        }),
                )
                .child(div().flex_1())
                .children(
                    self.plugins
                        .commands_at("sidebar", self.lang())
                        .into_iter()
                        .take(4)
                        .enumerate()
                        .map(|(i, s)| {
                            let tip = format!("{} · {}", s.title, s.name);
                            let glyph = s.glyph;
                            let plugin_id = s.plugin.clone();
                            let click_s = s.clone();
                            row()
                                .id(("rail-plugin", i))
                                .size(px(RAIL_BUTTON))
                                .flex_none()
                                .rounded(px(9.))
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |st| st.bg(rgb(p.hover)))
                                .active(move |st| st.bg(rgb(p.pressed)))
                                .tooltip(p.tip(tip))
                                .child(p.home(glyph, 16., p.blue))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                                        ui.open_plugin_menu(&plugin_id, e.position, cx);
                                    }),
                                )
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.invoke_plugin(click_s.clone(), cx);
                                }))
                        }),
                )
                .when(sidebar.cpu_cat, |e| {
                    e.child(self.cpu_cat(p).on_click(cx.listener(|ui, _, _, cx| {
                        ui.show_side_view(SideView::Resources, cx);
                    })))
                })
                .when(hidden, |el| {
                    el.child(
                        p.icon_button("rail-settings", GEAR)
                            .size(px(RAIL_BUTTON))
                            .tooltip(p.tip(self.t("设置  Ctrl+,", "Settings  Ctrl+,")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_settings(cx))),
                    )
                }),
        )
    }
}

#[test]
fn fullscreen_reclaims_both_margins_before_hiding_a_panel() {
    let layout = WorkspaceLayout {
        sidebar_collapsed: Some(false),
        ..Default::default()
    };
    let measure = |viewport: f32, fullscreen| {
        widths(
            viewport - 2. * Page::Desk.well_inset(fullscreen),
            layout,
            248,
            Some(330),
        )
    };
    for viewport in 902..914 {
        let full = measure(viewport as f32, true);
        assert!(full.sidebar >= f32::from(SIDEBAR_MIN));
        assert_eq!((full.dock, full.terminal), (DOCK_MIN, 420.));
        assert_eq!(measure(viewport as f32, false).sidebar, COMPACT_SIDEBAR);
    }
    assert_eq!(measure(901., true).sidebar, COMPACT_SIDEBAR);
    assert_eq!(measure(914., false).sidebar, f32::from(SIDEBAR_MIN));
    assert_eq!(Page::Sessions.well_inset(false), 0.);
}

#[test]
fn collapsing_does_not_replace_width_or_override_hiding() {
    let mut layout = WorkspaceLayout::default();
    assert_eq!(widths(899., layout, 311, None).sidebar, COMPACT_SIDEBAR);
    assert_eq!(widths(900., layout, 311, None).sidebar, 311.);
    layout.sidebar_collapsed = Some(true);
    assert_eq!(widths(1200., layout, 311, None).sidebar, COMPACT_SIDEBAR);
    layout.sidebar_hidden = true;
    assert_eq!(widths(1200., layout, 311, None).sidebar, 0.);
    layout.sidebar_hidden = false;
    layout.sidebar_collapsed = Some(false);
    assert_eq!(widths(820., layout, 311, None).sidebar, 311.);
    assert_eq!(
        widths(820., layout, 311, Some(300)).sidebar,
        COMPACT_SIDEBAR
    );
}

#[test]
fn file_width_migrates_without_inheriting_an_oversized_preview() -> anyhow::Result<()> {
    let mut prefs = Settings::from_bytes(br#"{"version":11,"right_width":696}"#)?;
    let view = SideView::Stats;
    assert_eq!(prefs.panel_size(Panel::Files, view), (300, 220));
    prefs.set_panel_size(Panel::Files, view, 365);
    prefs.appearance.sidebar.merged = false;
    assert_eq!(prefs.panel_size(Panel::Files, view), (220, 220));
    prefs.set_panel_size(Panel::Files, view, 245);
    prefs.set_panel_size(Panel::Git, view, 470);
    let mut loaded = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
    assert_eq!(loaded.panel_size(Panel::Files, view), (245, 220));
    assert_eq!(loaded.panel_size(Panel::Git, view), (470, 196));
    assert_eq!(loaded.panel_size(Panel::Stats, view), (203, 203));
    assert_eq!(
        loaded.panel_size(Panel::Stats, SideView::Resources),
        (300, 300)
    );
    assert_eq!(loaded.panel_size(Panel::Providers, view), (320, 320));
    loaded.appearance.sidebar.merged = true;
    assert_eq!(loaded.panel_size(Panel::Files, view), (365, 220));
    Ok(())
}

#[test]
fn reverse_drag_responds_immediately_after_overshooting_either_edge() {
    for panel_left in [true, false] {
        let sign = if panel_left { 1. } else { -1. };
        let mut drag = Resize::new(
            false,
            0.,
            300.,
            WorkspaceLayout {
                panel_left,
                ..Default::default()
            },
        );
        assert_eq!(drag.panel_at(400. * sign, 0., 220, 500.), 500);
        assert_eq!(drag.panel_at(399. * sign, 0., 220, 500.), 499);
        assert_eq!(drag.panel_at(-50. * sign, 0., 220, 500.), 220);
        assert_eq!(drag.panel_at(-49. * sign, 0., 220, 500.), 221);
    }
}

#[test]
fn nested_tree_keeps_room_for_labels_and_actions() {
    assert_eq!(tree_indent(0), 8.);
    assert_eq!(tree_indent(1), 22.);
    let controls = 8. + 12. + 16. + 16. + 3. * 5. + 5.;
    assert!(220. - tree_indent(usize::MAX) - controls >= 36.);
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
                (64., 294., 420.)
            );
            let wide = widths(1180., layout, 248, Some(330));
            assert_eq!((wide.sidebar, wide.dock), (248., 330.));
            let mid = widths(1000., layout, 300, Some(440));
            assert_eq!((mid.sidebar, mid.dock, mid.terminal), (266., 272., 420.));
            let hidden = widths(
                820.,
                WorkspaceLayout {
                    panel_hidden: true,
                    sidebar_collapsed: Some(false),
                    ..layout
                },
                248,
                Some(400),
            );
            assert_eq!(
                (hidden.sidebar, hidden.dock, hidden.terminal),
                (248., 0., 534.)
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

#[test]
fn adaptive_docks_preserve_wide_choices_and_keep_terminal_space() -> anyhow::Result<()> {
    let mut prefs = Settings::default();
    prefs.left_width = 780;
    let view = SideView::Stats;
    for width in [230, 800] {
        prefs.set_panel_size(Panel::Files, view, width);
        let saved = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        assert_eq!(saved.left_width, 780);
        assert_eq!(saved.panel_size(Panel::Files, view), (width, 220));
        assert!(saved.panel_size(Panel::Git, view).0 >= 300);
    }
    for view in [800., 1000., 1600., 2560.] {
        let size = widths(view, prefs.workspace_layout, 780, Some(800));
        assert!(size.sidebar <= side_limit(view) && size.terminal >= TERMINAL_MIN);
    }
    assert!(widths(2560., prefs.workspace_layout, 780, Some(800)).dock > 500.);
    Ok(())
}
