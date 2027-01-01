use super::{HEIGHT, WINDOW_BUTTON_WIDTH};
use crate::{
    model::WorkspaceLayout,
    style::{Theme, col, row, symbols, text},
    workspace::Workspace,
};
use gpui::{Anchor, FontWeight, Role, Window, anchored, deferred, div, point, prelude::*, px, rgb};

#[derive(Clone, Copy)]
enum Action {
    ToggleSidebar,
    SidebarLeft,
    SidebarRight,
    TogglePanel,
    PanelLeft,
    PanelRight,
    ToggleTabs,
    TabsTop,
    TabsBottom,
    Reset,
}

impl Action {
    const ITEMS: [Self; 10] = [
        Self::ToggleSidebar,
        Self::SidebarLeft,
        Self::SidebarRight,
        Self::TogglePanel,
        Self::PanelLeft,
        Self::PanelRight,
        Self::ToggleTabs,
        Self::TabsTop,
        Self::TabsBottom,
        Self::Reset,
    ];

    fn enabled(self, has_tabs: bool) -> bool {
        has_tabs || !matches!(self, Self::ToggleTabs | Self::TabsTop | Self::TabsBottom)
    }

    fn apply(self, layout: &mut WorkspaceLayout) {
        match self {
            Self::ToggleSidebar => layout.sidebar_hidden = !layout.sidebar_hidden,
            Self::SidebarLeft => layout.sidebar_right = false,
            Self::SidebarRight => layout.sidebar_right = true,
            Self::TogglePanel => layout.panel_hidden = !layout.panel_hidden,
            Self::PanelLeft => layout.panel_left = true,
            Self::PanelRight => layout.panel_left = false,
            Self::ToggleTabs => layout.tabs_hidden = !layout.tabs_hidden,
            Self::TabsTop => layout.tabs_bottom = false,
            Self::TabsBottom => layout.tabs_bottom = true,
            Self::Reset => *layout = WorkspaceLayout::default(),
        }
    }

    fn step(cursor: usize, backward: bool, has_tabs: bool) -> usize {
        let count = Self::ITEMS.len();
        let step = if backward { count - 1 } else { 1 };
        (1..=count)
            .map(|n| (cursor + n * step) % count)
            .find(|&idx| Self::ITEMS[idx].enabled(has_tabs))
            .unwrap_or(0)
    }
}

impl Workspace {
    pub fn toggle_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.apply_layout(Action::ToggleSidebar, window, cx);
    }

    pub(crate) fn toggle_fullscreen(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.immersive = !window.is_fullscreen();
        self.zoomed_pane = None;
        window.toggle_fullscreen();
        cx.notify();
    }

    fn apply_layout(&mut self, action: Action, window: &Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.immersive && matches!(action, Action::ToggleSidebar) {
            // 与原版一致：全屏中切换侧栏即退出全屏，不改写侧栏偏好。
            self.toggle_fullscreen(window, cx);
            return;
        }
        if matches!(action, Action::TogglePanel)
            && !self.prefs.workspace_layout.panel_hidden
            && self.effective_panel_hidden()
        {
            self.preferences.chat_stats_override = Some(false);
            cx.notify();
            return;
        }
        if matches!(action, Action::Reset) {
            self.preferences.chat_stats_override = None;
        }
        if action.enabled(self.tabs.iter().any(|t| !t.parked)) {
            let reveal = matches!(action, Action::ToggleSidebar)
                && self.workspace_widths(window).sidebar == 0.;
            action.apply(&mut self.prefs.workspace_layout);
            if reveal {
                // 窄窗自动折叠不改变保存的偏好。显式展开时保留辅助面板及其编辑状态。
                self.prefs.workspace_layout.sidebar_hidden = false;
                if self.workspace_widths(window).sidebar == 0. {
                    self.prefs.workspace_layout.panel_hidden = true;
                }
            }
            self.save();
        }
        cx.notify();
    }

    pub(crate) fn layout_key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(cursor) = self.menu.as_mut().and_then(|menu| menu.layout.as_mut()) else {
            return;
        };
        match key {
            "escape" => self.menu = None,
            "up" | "down" | "tab" => {
                *cursor = Action::step(*cursor, key == "up", self.tabs.iter().any(|t| !t.parked));
            }
            "enter" | "space" => {
                let action = Action::ITEMS[*cursor];
                self.apply_layout(action, window, cx);
                return;
            }
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn layout_menu(
        &self,
        cursor: usize,
        p: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let layout = self.prefs.workspace_layout;
        let panel_hidden = self.effective_panel_hidden();
        let viewport = f32::from(window.viewport_size().width);
        let sidebar = self.workspace_widths(window).sidebar > 0.;
        let has_tabs = self.tabs.iter().any(|t| !t.parked);
        let mut menu = col()
            .id("workspace-layout")
            .occlude()
            .w(px(266.))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(p.line))
            .p(px(6.))
            .bg(rgb(p.panel))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.menu = None;
                cx.notify();
            }));
        for (idx, action) in Action::ITEMS.into_iter().enumerate() {
            let heading = match action {
                Action::ToggleSidebar => Some(self.t("项目侧边栏", "Project sidebar")),
                Action::TogglePanel => Some(self.t("终端辅助面板", "Terminal auxiliary panel")),
                Action::ToggleTabs => Some(self.t("终端标签栏", "Terminal tab bar")),
                _ => None,
            };
            if let Some(name) = heading {
                menu = menu.child(
                    text(name, 11., p.muted)
                        .font_weight(FontWeight::SEMIBOLD)
                        .px(px(8.))
                        .py(px(5.)),
                );
            }
            if matches!(action, Action::Reset) {
                if !has_tabs {
                    menu = menu.child(
                        text(
                            self.t("当前没有可用的终端标签", "No terminal tabs available"),
                            11.,
                            p.muted,
                        )
                        .px(px(8.))
                        .py(px(4.)),
                    );
                }
                menu = menu.child(div().h(px(1.)).my(px(5.)).mx(px(4.)).bg(rgb(p.line)));
            }
            let (glyph, label, selected) = match action {
                Action::ToggleSidebar => (
                    if sidebar {
                        symbols::LEFT_CLOSE
                    } else {
                        symbols::LEFT_OPEN
                    },
                    if sidebar {
                        self.t("隐藏项目侧边栏", "Hide project sidebar")
                    } else {
                        self.t("显示项目侧边栏", "Show project sidebar")
                    },
                    sidebar,
                ),
                Action::SidebarLeft => (
                    symbols::LEFT,
                    self.t("项目侧边栏停靠左侧", "Dock the project sidebar on the left"),
                    !layout.sidebar_right,
                ),
                Action::SidebarRight => (
                    symbols::RIGHT,
                    self.t(
                        "项目侧边栏停靠右侧",
                        "Dock the project sidebar on the right",
                    ),
                    layout.sidebar_right,
                ),
                Action::TogglePanel => (
                    if panel_hidden {
                        symbols::RIGHT_OPEN
                    } else {
                        symbols::RIGHT_CLOSE
                    },
                    if panel_hidden {
                        self.t("显示终端辅助面板", "Show terminal auxiliary panel")
                    } else {
                        self.t("隐藏终端辅助面板", "Hide terminal auxiliary panel")
                    },
                    !panel_hidden,
                ),
                Action::PanelLeft => (
                    symbols::LEFT,
                    self.t("停靠到左侧", "Dock on the left"),
                    layout.panel_left,
                ),
                Action::PanelRight => (
                    symbols::RIGHT,
                    self.t("停靠到右侧", "Dock on the right"),
                    !layout.panel_left,
                ),
                Action::ToggleTabs => (
                    if layout.tabs_hidden {
                        symbols::TOP_OPEN
                    } else {
                        symbols::TOP_CLOSE
                    },
                    if layout.tabs_hidden {
                        self.t("显示终端标签栏", "Show terminal tab bar")
                    } else {
                        self.t("隐藏终端标签栏", "Hide terminal tab bar")
                    },
                    !layout.tabs_hidden,
                ),
                Action::TabsTop => (
                    symbols::TOP,
                    self.t("标签栏置于顶部", "Place tabs at the top"),
                    !layout.tabs_bottom,
                ),
                Action::TabsBottom => (
                    symbols::BOTTOM,
                    self.t("标签栏置于底部", "Place tabs at the bottom"),
                    layout.tabs_bottom,
                ),
                Action::Reset => (
                    symbols::RESET,
                    self.t("恢复默认布局", "Reset workspace layout"),
                    false,
                ),
            };
            let enabled = action.enabled(has_tabs);
            let ink = if selected { p.accent } else { p.sub };
            menu = menu.child(
                row()
                    .id(("layout-action", idx))
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .aria_selected(selected)
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .when(!enabled, |el| el.opacity(0.42))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .when(idx == cursor, |el| el.bg(rgb(p.active)))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                ui.apply_layout(action, window, cx)
                            }))
                    })
                    .child(p.symbol(glyph, 15.))
                    .child(text(label, 12., ink).flex_1().min_w_0().truncate())
                    .when(selected, |el| el.child(p.status(symbols::CHECK, 14., ink))),
            );
        }
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position(point(
                    px(viewport
                        - if cfg!(windows) {
                            WINDOW_BUTTON_WIDTH * 3.
                        } else {
                            0.
                        }
                        - 3.),
                    px(HEIGHT + 4.),
                ))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;

    #[test]
    fn layout_controls_skip_unavailable_tabs() {
        assert_eq!(Action::step(5, false, false), 9);
        assert_eq!(Action::step(9, true, false), 5);
        assert_eq!(Action::step(5, false, true), 6);
        assert_eq!(Action::step(0, true, true), 9);
        assert_eq!(Action::step(9, false, false), 0);
    }

    #[test]
    fn old_workspace_round_trips_layout_without_losing_widths() -> anyhow::Result<()> {
        let mut prefs =
            Settings::from_bytes(br#"{"version":8,"left_width":260,"right_width":373}"#)?;
        assert_eq!(prefs.workspace_layout, WorkspaceLayout::default());
        prefs.workspace_layout.sidebar_collapsed = Some(true);
        for action in [
            Action::SidebarRight,
            Action::PanelLeft,
            Action::TogglePanel,
            Action::ToggleTabs,
            Action::TabsBottom,
        ] {
            action.apply(&mut prefs.workspace_layout);
        }
        let mut loaded = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        let layout = loaded.workspace_layout;
        assert!(
            layout.sidebar_right
                && layout.sidebar_collapsed == Some(true)
                && layout.panel_left
                && layout.panel_hidden
                && layout.tabs_hidden
                && layout.tabs_bottom
        );
        Action::Reset.apply(&mut loaded.workspace_layout);
        assert_eq!(loaded.workspace_layout, WorkspaceLayout::default());
        assert_eq!((loaded.left_width, loaded.right_width), (260, 373));
        Ok(())
    }
}
