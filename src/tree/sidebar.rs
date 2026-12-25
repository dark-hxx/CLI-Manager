use super::*;
use crate::dock::COMPACT_SIDEBAR;

pub(super) struct TreeMetrics {
    pub inset: f32,
    pub gap: f32,
    pub end: f32,
    pub height: f32,
    step: f32,
    branch: f32,
    base: f32,
    available: f32,
}

pub(super) struct RowLayout {
    pub margin: f32,
    pub padding: f32,
    pub label_gap: f32,
    pub badge_width: f32,
}

impl TreeMetrics {
    pub const ACTIONS: f32 = 45.;
    pub const ARROW: f32 = 14.;
    pub const BADGE_ICON: f32 = 17.;

    pub fn row_height(dense: bool) -> f32 {
        if dense { 32. } else { 36. }
    }

    pub fn row_spacing(dense: bool, folder: bool) -> f32 {
        if folder && !dense { 4. } else { 2. }
    }

    pub fn new(width: f32, dense: bool) -> Self {
        let inset = if dense {
            4.
        } else if width < 210. {
            6.
        } else {
            8.
        };
        let (gap, end) = if width < 210. {
            (4., 4.)
        } else if dense {
            (6., 8.)
        } else {
            (8., 10.)
        };
        let inner = width - 1. - 2. * inset;
        Self {
            inset,
            gap,
            end,
            height: Self::row_height(dense),
            step: if dense { 14. } else { 16. },
            branch: if dense { 8. } else { 10. },
            base: if dense { 6. } else { 8. },
            available: inner - end - Self::ACTIONS - 19. - 2. * gap,
        }
    }

    pub fn layout(&self, level: usize, folder: bool, badge: bool, count: usize) -> RowLayout {
        // 原树每层子列表另有外边距，非根目录的外壳再向内 2px，后代继承这个偏移。
        let shells = if folder {
            level
        } else {
            level.saturating_sub(1)
        };
        let margin = level as f32 * self.branch + shells as f32 * 2.;
        let padding = self.base + level as f32 * self.step;
        let label_gap = if badge && count > 0 && self.available < 100. {
            2.
        } else {
            self.gap.min(6.)
        };
        let count_space = if folder || count == 0 {
            0.
        } else {
            label_gap + if count < 10 { 21. } else { 26. }
        };
        let reserve = if folder {
            44. + Self::ARROW + self.gap
        } else if badge {
            let min_badge = if count == 0 { 38. } else { Self::BADGE_ICON };
            28. + label_gap + min_badge + count_space
        } else {
            44. + count_space
        };
        let indent = (margin + padding).min((self.available - reserve).max(4.));
        let margin = margin.min((indent - self.base).max(0.));
        let badge_room = self.available - indent - 28. - label_gap - count_space;
        RowLayout {
            margin,
            padding: indent - margin,
            label_gap,
            badge_width: if badge_room < 38. {
                Self::BADGE_ICON
            } else {
                badge_room.min(64.)
            },
        }
    }
}

#[test]
fn folder_and_project_row_pitch_follow_density() {
    for (dense, folder, project) in [(false, 40., 38.), (true, 34., 34.)] {
        let height = TreeMetrics::new(340., dense).height;
        assert_eq!(height + TreeMetrics::row_spacing(dense, true), folder);
        assert_eq!(height + TreeMetrics::row_spacing(dense, false), project);
    }
}

#[test]
fn narrow_rows_keep_the_badge_and_actions_out_of_the_label() {
    for dense in [false, true] {
        for width in [168., 209., 210., 248., 500.] {
            let metrics = TreeMetrics::new(width, dense);
            for level in [0, 1, 2, 100] {
                for count in [0, 1, 32] {
                    let row = metrics.layout(level, false, true, count);
                    let chip = match count {
                        0 => 0.,
                        1 => 21. + row.label_gap,
                        _ => 26. + row.label_gap,
                    };
                    let label = metrics.available
                        - row.margin
                        - row.padding
                        - row.badge_width
                        - row.label_gap
                        - chip;
                    assert!(label >= 28., "{width} / {level} / {count}");
                    assert!(row.badge_width >= TreeMetrics::BADGE_ICON);
                    if count == 0 {
                        assert!(row.badge_width >= 38.);
                    }
                }
                let folder = metrics.layout(level, true, false, 0);
                assert!(
                    metrics.available
                        - folder.margin
                        - folder.padding
                        - TreeMetrics::ARROW
                        - metrics.gap
                        >= 44.
                );
            }
        }
    }
}

#[test]
fn nested_rows_inherit_their_parent_shell_and_list_margin() {
    for (dense, base, step, branch) in [(false, 8., 16., 10.), (true, 6., 14., 8.)] {
        let metrics = TreeMetrics::new(340., dense);
        let root = metrics.layout(0, true, false, 0);
        assert_eq!((root.margin, root.padding), (0., base));
        let child = metrics.layout(1, false, false, 1);
        assert_eq!((child.margin, child.padding), (branch, base + step));
        let folder = metrics.layout(1, true, false, 0);
        assert_eq!(folder.margin, child.margin + 2.);
        let nested = metrics.layout(2, false, true, 2);
        assert_eq!(nested.margin, folder.margin + branch);
        assert_eq!(nested.padding, base + 2. * step);
    }
}

pub(super) fn count_label(count: usize) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    }
}

pub(super) fn count_chip(count: usize, status: Option<u32>, p: Theme) -> Div {
    let light = p.light_surface();
    let base = if light { p.panel } else { p.rail };
    let fill = mix(base, p.nav, if light { 58 } else { 22 });
    let tint = status.unwrap_or(p.primary);
    let border = mix(fill, tint, if light { 22 } else { 18 });
    row()
        .flex_none()
        .h(px(16.))
        .min_w(px(18.))
        .px(px(if status.is_some() { 4. } else { 5. }))
        .justify_center()
        .gap(px(3.))
        .bg(rgb(fill))
        .border_1()
        .border_color(rgb(border))
        .rounded_full()
        .when_some(status, |el, color| el.child(dot(color).size(px(5.))))
        .child(text(
            count_label(count),
            10.,
            if status.is_some() { p.sub } else { p.muted },
        ))
}

impl Workspace {
    pub(super) fn tree_hover_enabled(&self, cx: &gpui::App) -> bool {
        self.menu.is_none()
            && self.confirm.is_none()
            && self.editor.is_none()
            && self.commands.is_none()
            && self.tree_edit.is_none()
            && self.dragging.is_none()
            && !cx.has_active_drag()
    }

    pub(super) fn tree_count(&self, node: &TreeRow) -> usize {
        if node.folder {
            node.count
        } else {
            self.tabs
                .iter()
                .filter(|tab| tab.project == node.node && tab.live())
                .count()
        }
    }

    pub(super) fn set_tree_filter(&mut self, filter: ProjectFilter, cx: &mut Context<Self>) {
        if self.preferences.project_filter != filter {
            self.preferences.project_filter = filter;
            self.selected.clear();
            self.project_scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    pub(super) fn empty_projects(
        &self,
        filter: ProjectFilter,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let (heading, message, action) = match filter {
            ProjectFilter::All => (
                self.t("欢迎使用 CLI-Manager", "Welcome to CLI-Manager"),
                self.t(
                    "集中管理你的开发项目终端。添加项目后即可快速启动 CLI 工具。",
                    "Manage development project terminals in one place. Add a project to quickly launch CLI tools.",
                ),
                self.t("快速添加项目", "Quick Add Project"),
            ),
            ProjectFilter::Open => (
                self.t("没有已开启的项目", "No open projects"),
                self.t("切换到“全部”以打开终端。", "Switch to All to open a terminal."),
                self.t("显示全部", "Show all"),
            ),
            ProjectFilter::Pinned => (
                self.t("没有已置顶的项目", "No pinned projects"),
                self.t("切换到“全部”，右击项目置顶。", "Switch to All and right-click a project to pin it."),
                self.t("显示全部", "Show all"),
            ),
        };
        col()
            .flex_grow(1.)
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .text_center()
            .px(px(10.))
            .py(px(32.))
            .gap(px(8.))
            .child(
                div()
                    .opacity(0.4)
                    .child(theme.symbol(symbols::TERMINAL, 40.)),
            )
            .child(text(heading, 14., theme.text).font_weight(FontWeight::MEDIUM))
            .child(text(message, 12., theme.muted).line_height(px(19.5)))
            .child(
                theme
                    .primary("quick-add-project")
                    .mt(px(8.))
                    .h(px(32.))
                    .px(px(12.))
                    .child(action)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if filter == ProjectFilter::All {
                            ui.new_project(None, cx);
                        } else {
                            ui.set_tree_filter(ProjectFilter::All, cx);
                        }
                    })),
            )
    }

    pub(super) fn compact_projects(&self, theme: Theme, top: u32, cx: &Context<Self>) -> Div {
        let right = self.prefs.workspace_layout.sidebar_right;
        let button = |id, tip| {
            row()
                .id(id)
                .size(px(32.))
                .flex_none()
                .rounded(px(9.))
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(theme.hover)))
                .active(move |style| style.bg(rgb(theme.pressed)))
                .tooltip(theme.tip(tip))
        };
        let header = col()
            .items_center()
            .flex_none()
            .bg(rgb(top))
            .border_b_1()
            .border_color(rgb(mix(top, theme.line, 16)))
            .py(px(8.))
            .gap(px(4.))
            .child(
                button("expand-projects", self.t("展开侧栏", "Expand sidebar"))
                    .child(theme.tree_icon(
                        if right { "ChevronLeft" } else { CHEVRON },
                        16.,
                        theme.sub,
                    ))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        ui.collapse_projects(false, window, cx);
                    })),
            )
            .when(self.prefs.appearance.sidebar.filter, |header| {
                let (filter, glyph, label) = match self.project_filter() {
                    ProjectFilter::All => (
                        ProjectFilter::Open,
                        "Filter",
                        self.t("显示已开启", "Show open"),
                    ),
                    ProjectFilter::Open => (
                        ProjectFilter::Pinned,
                        PLAY,
                        self.t("显示已置顶", "Show pinned"),
                    ),
                    ProjectFilter::Pinned => {
                        (ProjectFilter::All, PIN, self.t("显示全部", "Show all"))
                    }
                };
                header.child(
                    button("cycle-projects", label)
                        .child(theme.home(glyph, 16., theme.accent))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.set_tree_filter(filter, cx))),
                )
            })
            .child(
                button("new-folder", self.t("新增目录", "New folder"))
                    .child(theme.symbol(symbols::ADD_FOLDER, 17.))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        ui.collapse_projects(false, window, cx);
                        ui.new_folder(None, cx);
                    })),
            )
            .child(
                theme
                    .primary("add-project")
                    .size(px(32.))
                    .px_0()
                    .tooltip(theme.tip(self.t("添加项目", "Add project")))
                    .child(theme.tree_icon(ADD, 16., theme.on_primary))
                    .on_click(cx.listener(|ui, _, _, cx| ui.new_project(None, cx))),
            );
        col()
            .flex_1()
            .min_h_0()
            .w(px(COMPACT_SIDEBAR - 1.))
            .child(header)
            .child(flyout::CompactList {
                workspace: cx.entity(),
                theme,
            })
    }

    pub(super) fn compact_nodes(
        &self,
        roots: &[TreeRow],
        theme: Theme,
        hover: Option<&gpui::Entity<flyout::FolderHover>>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        col()
            .id("compact-projects")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .items_center()
            .gap(px(4.))
            .py(px(6.))
            .children(roots.iter().map(|node| {
                let id = node.node;
                let folder = node.folder;
                let count = self.tree_count(node);
                let selected = !folder && self.project_id() == Some(id) && self.page == Page::Desk;
                row()
                    .id(("compact-node", id))
                    .relative()
                    .flex_none()
                    .size(px(40.))
                    .justify_center()
                    .cursor_pointer()
                    .rounded(px(10.))
                    .when(selected, |item| item.bg(rgb(theme.active)))
                    .hover(move |style| style.bg(rgb(theme.hover)))
                    .when_some(hover, |item, state| {
                        if folder {
                            item.on_hover(flyout::FolderHover::listener(state, id, false))
                        } else {
                            item.tooltip(theme.tree_tip(node.name))
                        }
                    })
                    .child(node_icon(folder, node.color, node.icon, node.tool, theme))
                    .when(node.pin == Pin::Shortcut, |item| {
                        item.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .child(theme.tree_icon(PIN, 10., 0xff9f0a)),
                        )
                    })
                    .when(count > 0 && self.prefs.appearance.counts, |item| {
                        item.child(
                            text(count_label(count), 10., theme.accent)
                                .absolute()
                                .bottom_0()
                                .right_0()
                                .rounded_full()
                                .px(px(3.))
                                .bg(rgb(theme.panel)),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ui, event: &MouseDownEvent, _, cx| {
                            ui.popup(id, event.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(cx.listener(move |ui, event: &ClickEvent, window, cx| {
                        if folder {
                            ui.prefs.expand_ancestors(Some(id));
                            ui.collapse_projects(false, window, cx);
                            if let Some(index) =
                                ui.project_rows().iter().position(|row| row.node == id)
                            {
                                ui.project_scroll.scroll_to_item(index);
                            }
                        } else if event.click_count() == 2 {
                            ui.open_terminal(id, cx);
                        } else {
                            ui.choose(id, cx);
                        }
                    }))
            }))
    }
}
