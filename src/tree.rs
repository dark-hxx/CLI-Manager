mod drag;
mod flyout;
mod hook_light;
pub(crate) mod picker;
mod pinned;
mod sessions;
mod sidebar;
use crate::{
    find::Line,
    model::{Settings, Tool},
    settings::mix,
    style::*,
    workspace::{Page, Workspace},
};
pub use drag::DropHint;
use drag::{DragNode, Zone, insertion_line};
use gpui::{
    ClickEvent, ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, div,
    prelude::*, px, rgb,
};
pub(crate) use hook_light::expansion as hook_expansion;
use sidebar::{RowLayout, TreeMetrics, count_chip, count_label};
use std::collections::{HashMap, HashSet};

pub struct TreeEdit {
    pub line: Line,
    pub(crate) tab: Option<u64>,
    rename: Option<u64>,
    parent: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum SidebarMode {
    #[default]
    Projects,
    Sessions,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ProjectFilter {
    #[default]
    All,
    Open,
    Pinned,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pin {
    None,
    Original,
    Shortcut,
}

#[derive(Clone, Copy)]
pub struct TreeRow<'a> {
    node: u64,
    parent: Option<u64>,
    folder: bool,
    pin: Pin,
    collapsed: bool,
    color: Option<u32>,
    icon: Option<&'a str>,
    name: &'a str,
    tool: Option<Tool>,
    level: usize,
    count: usize,
    checked: usize,
    profile: Option<&'a str>,
    path: Option<&'a std::path::Path>,
}

impl TreeRow<'_> {
    pub fn id(&self) -> Option<u64> {
        (!self.folder).then_some(self.node)
    }
}

struct TreeRows<'a> {
    pins: Vec<TreeRow<'a>>,
    main: Vec<TreeRow<'a>>,
}

impl<'a> TreeRows<'a> {
    fn pinned_only(self) -> Self {
        Self {
            pins: vec![],
            main: self.pins,
        }
    }

    // 图标栏只提供一个入口，避免同一根项目出现两次。
    fn compact(self) -> impl Iterator<Item = TreeRow<'a>> {
        self.pins.into_iter().chain(
            self.main
                .into_iter()
                .filter(|item| item.level == 0 && item.pin != Pin::Original),
        )
    }
}

fn rows<'a>(prefs: &'a Settings, selected: &HashSet<u64>) -> TreeRows<'a> {
    filtered_rows(prefs, selected, None, None)
}

fn filtered_rows<'a>(
    prefs: &'a Settings,
    selected: &HashSet<u64>,
    open: Option<&HashSet<u64>>,
    flyout: Option<u64>,
) -> TreeRows<'a> {
    let mut nodes = HashMap::new();
    for f in &prefs.folders {
        nodes.insert(
            f.id,
            TreeRow {
                node: f.id,
                parent: f.parent,
                folder: true,
                pin: Pin::None,
                collapsed: f.collapsed,
                color: f.color,
                icon: f.icon.as_deref(),
                name: &f.name,
                tool: None,
                level: 0,
                count: 0,
                checked: 0,
                profile: None,
                path: None,
            },
        );
    }
    let profiles: HashMap<_, _> = prefs
        .providers
        .iter()
        .map(|v| (v.id, v.name.as_str()))
        .collect();
    for p in &prefs.projects {
        if open.is_some_and(|ids| !ids.contains(&p.id)) {
            continue;
        }
        nodes.insert(
            p.id,
            TreeRow {
                node: p.id,
                parent: p.parent,
                folder: false,
                pin: if p.pinned { Pin::Original } else { Pin::None },
                collapsed: false,
                color: p.color,
                icon: p.icon.as_deref(),
                name: &p.name,
                tool: p.default_app(),
                level: 0,
                count: 1,
                checked: usize::from(selected.contains(&p.id)),
                profile: p
                    .default_app()
                    .and_then(|t| p.provider(t))
                    .and_then(|id| profiles.get(&id).copied()),
                path: Some(&p.path),
            },
        );
    }
    let mut children: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
    for id in &prefs.order {
        if let Some(node) = nodes.get(id) {
            children.entry(node.parent).or_default().push(*id);
        }
    }
    let mut stack: Vec<_> = children
        .remove(&flyout)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|id| (id, 0, true))
        .collect();
    let mut seen = vec![];
    while let Some((id, level, visible)) = stack.pop() {
        let Some(node) = nodes.get_mut(&id) else {
            continue;
        };
        node.level = level;
        seen.push((id, visible));
        if let Some(items) = children.remove(&Some(id)) {
            stack.extend(items.into_iter().rev().map(|child| {
                (
                    child,
                    level + 1,
                    visible && (flyout.is_some() || !node.collapsed),
                )
            }));
        }
    }
    // Postorder accumulation, without recursion on user-supplied nesting.
    for (id, _) in seen.iter().rev() {
        let n = &nodes[id];
        let (parent, count, checked) = (n.parent, n.count, n.checked);
        if let Some(owner) = parent.and_then(|id| nodes.get_mut(&id)) {
            owner.count += count;
            owner.checked += checked;
        }
    }
    // 置顶是独立快捷入口。普通树保留真实层级，计数和拖放索引只按原节点计算。
    let mut pins = vec![];
    if flyout.is_none() {
        for id in &prefs.order {
            if let Some(pin) = nodes.get(id).filter(|n| n.pin == Pin::Original) {
                pins.push(TreeRow {
                    level: 0,
                    pin: Pin::Shortcut,
                    ..*pin
                });
            }
        }
    }
    let main = seen
        .into_iter()
        .filter(|(_, visible)| *visible)
        .filter_map(|(id, _)| nodes.remove(&id))
        .filter(|item| open.is_none() || item.count > 0)
        .collect();
    TreeRows { pins, main }
}

fn badge_label(name: &str) -> String {
    let name = name.trim();
    let (first, rest) = name.split_once('-').unwrap_or((name, ""));
    // 模型系列保留版本或系列名，避免 gpt-4 和 gpt-5 都显示为 gpt。
    let label = if !rest.is_empty()
        && (first.eq_ignore_ascii_case("gpt") || first.eq_ignore_ascii_case("claude"))
    {
        let suffix = rest.split(['-', '_', '/', ' ']).next().unwrap_or("");
        &name[..first.len() + 1 + suffix.len()]
    } else {
        name.split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '/'))
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
    };
    label.chars().take(10).collect()
}

pub(crate) fn is_single_mark(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 32 || trimmed.chars().any(char::is_control) {
        return false;
    }
    if trimmed.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if chars.clone().next().is_none() {
        return true;
    }
    !first.is_ascii()
        && trimmed
            .chars()
            .all(|ch| !ch.is_ascii() || matches!(ch, '\u{200d}' | '\u{fe0e}' | '\u{fe0f}'))
        && trimmed.chars().count() <= 8
}

pub(crate) fn node_icon(
    folder: bool,
    color: Option<u32>,
    mark: Option<&str>,
    tool: Option<Tool>,
    theme: Theme,
) -> Div {
    let base = row().size(px(18.)).relative().flex_none().justify_center();
    if let Some(mark) = mark.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(asset) = crate::artwork::node_asset(mark) {
            let size = if asset.starts_with("brand-") {
                16.
            } else {
                14.
            };
            return base.child(crate::artwork::brand(asset, size, theme.text));
        }
        if is_single_mark(mark) {
            return base.child(
                text(mark, 14., theme.text)
                    .line_height(px(16.))
                    .text_center(),
            );
        }
    }
    if let Some(tool) = tool {
        return crate::editor::sized_tool_icon(tool, 14., theme);
    }
    if theme.classic {
        return base.child(icon(
            if folder { FOLDER } else { TERMINAL },
            16.,
            color.unwrap_or(theme.sub),
        ));
    }
    if !folder {
        return base.child(crate::artwork::image("tree/Terminal", 18.));
    }
    let shade = color.unwrap_or(0x4b95fb);
    if shade != 0x4b95fb && !NODE_COLORS.contains(&shade) {
        return base.child(icon("v7/files", 18., shade));
    }
    base.child(crate::artwork::image(format!("tree/{shade:06x}"), 18.))
}

impl Workspace {
    fn project_filter(&self) -> ProjectFilter {
        if self.prefs.appearance.sidebar.filter {
            self.preferences.project_filter
        } else {
            ProjectFilter::All
        }
    }

    pub(crate) fn matches_project_filter(&self, id: u64) -> bool {
        match self.project_filter() {
            ProjectFilter::All => true,
            ProjectFilter::Open => self.tabs.iter().any(|t| t.project == id),
            ProjectFilter::Pinned => self.prefs.project(id).is_some_and(|p| p.pinned),
        }
    }

    fn sidebar_rows(&self) -> TreeRows<'_> {
        match self.project_filter() {
            ProjectFilter::Open => {
                let open = self.tabs.iter().map(|t| t.project).collect();
                filtered_rows(&self.prefs, &self.selected, Some(&open), None)
            }
            ProjectFilter::Pinned => rows(&self.prefs, &self.selected).pinned_only(),
            ProjectFilter::All => rows(&self.prefs, &self.selected),
        }
    }

    // 与 project_scroll 的直接子项一一对应，供选择、快捷键、编辑和拖放共同使用。
    pub fn project_rows(&self) -> Vec<TreeRow<'_>> {
        self.sidebar_rows().main
    }

    pub fn new_folder(&mut self, parent: Option<u64>, cx: &mut Context<Self>) {
        self.preferences.sidebar_mode = SidebarMode::Projects;
        self.preferences.project_filter = ProjectFilter::All;
        self.reset_input();
        self.prefs.expand_ancestors(parent);
        self.tree_edit = Some(TreeEdit {
            line: Line::default(),
            tab: None,
            parent,
            rename: None,
        });
        let index = parent
            .and_then(|id| self.project_rows().iter().position(|n| n.node == id))
            .map_or(0, |i| i + 1);
        self.project_scroll.scroll_to_item(index);
        cx.notify();
    }
    pub fn rename_node(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((name, parent)) = self
            .prefs
            .folder(id)
            .map(|f| (f.name.clone(), f.parent))
            .or_else(|| self.prefs.project(id).map(|p| (p.name.clone(), p.parent)))
        else {
            return;
        };
        self.reset_input();
        self.preferences.sidebar_mode = SidebarMode::Projects;
        if self.project_filter() != ProjectFilter::Pinned {
            self.prefs.expand_ancestors(parent);
        }
        self.tree_edit = Some(TreeEdit {
            line: Line::from_text(name),
            tab: None,
            parent,
            rename: Some(id),
        });
        if let Some(index) = self.project_rows().iter().position(|row| row.node == id) {
            self.project_scroll.scroll_to_item(index);
        }
        cx.notify();
    }
    pub(crate) fn rename_tab(&mut self, id: u64, name: String, cx: &mut Context<Self>) {
        self.reset_input();
        self.reveal_focused_tab();
        self.tree_edit = Some(TreeEdit {
            line: Line::from_text(name),
            tab: Some(id),
            rename: None,
            parent: None,
        });
        cx.notify();
    }
    pub(crate) fn save_tree_edit(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.tree_edit.take() else {
            return;
        };
        let name = draft.line.query.trim().to_owned();
        if let Some(id) = draft.tab {
            if let Some(group) = self.rename_group.take() {
                if let Some(w) = self
                    .desktop
                    .groups
                    .iter_mut()
                    .find(|w| w.id == group && w.focus == Some(id))
                {
                    w.name = name.chars().take(128).collect();
                }
                self.preedit.clear();
                self.cursor = None;
                cx.notify();
                return;
            }
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                if name.is_empty() {
                    tab.title = None;
                } else if tab.title.is_some() || tab.auto_title.as_deref() != Some(name.as_str()) {
                    tab.title = Some(name);
                }
            }
            self.preedit.clear();
            self.cursor = None;
            cx.notify();
            return;
        }
        let result = match draft.rename {
            None => self.prefs.create_folder(name, draft.parent),
            Some(id) if self.prefs.folder(id).is_some() => {
                let color = self.prefs.folder(id).and_then(|f| f.color);
                self.prefs
                    .edit_folder(id, name, draft.parent, color)
                    .map(|_| id)
            }
            Some(id) => {
                if let Some(item) = self.prefs.project_mut(id)
                    && !name.is_empty()
                {
                    item.name = name;
                    Ok(id)
                } else {
                    Err(anyhow::anyhow!(self.t("请填写名称", "A name is required")))
                }
            }
        };
        match result {
            Ok(id) => {
                self.message = None;
                self.save();
                if let Some(index) = self.project_rows().iter().position(|n| n.node == id) {
                    self.project_scroll.scroll_to_item(index);
                }
            }
            Err(err) => {
                self.tree_edit = Some(draft);
                self.show(err.to_string(), cx);
            }
        }
        cx.notify();
    }
    pub fn tree_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.tree_edit else {
            return;
        };
        match key.key.as_str() {
            "escape" => self.reset_input(),
            "enter" => self.save_tree_edit(cx),
            "v" if key.modifiers.control => self.paste(cx),
            "a" if key.modifiers.control => draft.line.select_all(),
            "c" if key.modifiers.control && draft.line.selected() => cx.write_to_clipboard(
                ClipboardItem::new_string(draft.line.selected_text().to_owned()),
            ),
            name => draft.line.edit(name),
        }
        cx.notify();
    }
    fn inline_name(
        &self,
        draft: &TreeEdit,
        layout: RowLayout,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let folder = draft.rename.and_then(|id| self.prefs.folder(id));
        let project = draft.rename.and_then(|id| self.prefs.project(id));
        let dense = self.prefs.appearance.dense;
        row()
            .id("inline-name")
            .flex_none()
            .h(px(TreeMetrics::row_height(dense)))
            .mb(px(TreeMetrics::row_spacing(dense, project.is_none())))
            .gap(px(6.))
            .ml(px(layout.margin))
            .pl(px(layout.padding))
            .pr(px(6.))
            .child(node_icon(
                project.is_none(),
                folder
                    .and_then(|item| item.color)
                    .or_else(|| project.and_then(|item| item.color)),
                folder
                    .and_then(|item| item.icon.as_deref())
                    .or_else(|| project.and_then(|item| item.icon.as_deref())),
                project.and_then(|item| item.default_app()),
                p,
            ))
            .child(
                self.line_field(&draft.line, "", p, cx)
                    .h(px(28.))
                    .rounded_lg(),
            )
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.tree_edit = None;
                ui.preedit.clear();
                cx.notify();
            }))
    }

    fn tree_entry(
        &self,
        item: &TreeRow,
        metrics: &TreeMetrics,
        mark: Option<Zone>,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = item.node;
        let folder = item.folder;
        let color = item.color;
        let checked = item.checked > 0 && item.checked == item.count;
        let selected = !folder && self.project_id() == Some(id) && self.page == Page::Desk;
        let target = self.menu.as_ref().is_some_and(|menu| menu.target == id);
        // GPUI 的提示框位于菜单之上，打开菜单时也要撤销已经排队的悬停提示。
        let hover_actions = self.tree_hover_enabled(cx);
        let unread = !folder && self.tabs.iter().any(|t| t.project == id && t.unread);
        let count = self.tree_count(item);
        let show_count = count > 0 && self.prefs.appearance.counts;
        let dense = self.prefs.appearance.dense;
        let light = self.prefs.light;
        let base = if light { p.panel } else { p.rail };
        let highlight = target || selected || checked;
        let hover = if highlight {
            mix(base, p.accent, if light { 15 } else { 17 })
        } else {
            mix(base, p.nav, if light { 62 } else { 26 })
        };
        let layout = metrics.layout(
            item.level,
            folder,
            item.profile.is_some(),
            if show_count { count } else { 0 },
        );
        let font_size = if dense { 12. } else { 13. } - f32::from(folder);
        let drag = DragNode {
            id,
            folder,
            icon: item.icon.map(str::to_owned),
            color,
            tool: item.tool,
            name: item.name.to_string(),
            theme: p,
        };
        let shortcut = item.pin == Pin::Shortcut;
        let folder_open = folder && !item.collapsed;
        let accent_bar_h = if selected { 16. } else { 12. };
        let accent_bar_top = ((metrics.height - accent_bar_h) * 0.5).max(0.).floor();
        let workspace = cx.weak_entity();
        row()
            .id((if shortcut { "pinned-node" } else { "tree-node" }, id))
            .relative()
            .group("node")
            .flex_none()
            .h(px(metrics.height))
            .mb(px(TreeMetrics::row_spacing(dense, folder)))
            .ml(px(layout.margin))
            .pl(px(layout.padding))
            .pr(px(metrics.end))
            .gap(px(metrics.gap))
            .rounded(px(8.))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when(folder_open && !highlight, |el| {
                if light {
                    el.bg(rgb(p.rail))
                        .border_color(rgb(mix(p.rail, p.line, 18)))
                } else {
                    el.bg(rgb(mix(base, p.nav, 28)))
                        .border_color(rgb(mix(base, p.line, 12)))
                }
            })
            .when(folder && !folder_open && !light && !highlight, |el| {
                el.bg(rgb(mix(base, p.nav, 18)))
            })
            .when(highlight, |el| {
                let tint = if light { p.primary } else { p.accent };
                el.bg(rgb(mix(base, tint, if folder { 16 } else { 12 })))
                    .when(folder, |el| el.border_color(rgb(mix(base, tint, 36))))
            })
            .hover(move |style| style.bg(rgb(hover)))
            .active(move |style| style.bg(rgb(p.pressed)))
            .when_some(color, |e, accent| {
                e.child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(accent_bar_top))
                        .w(px(2.))
                        .h(px(accent_bar_h))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(if selected { 1.0 } else { 0.55 }),
                )
            })
            .when_some(mark, |e, zone| match zone {
                Zone::Inside => e.bg(rgb(p.active)).border_1().border_color(rgb(p.accent)),
                other => e.child(insertion_line(p, other == Zone::After, layout.padding)),
            })
            .when(folder, |e| {
                e.child(
                    row()
                        .w(px(TreeMetrics::ARROW))
                        .flex_none()
                        .justify_center()
                        .child(p.tree_icon(
                            if item.collapsed { CHEVRON } else { DOWN },
                            12.,
                            p.muted,
                        )),
                )
            })
            .child(
                node_icon(folder, color, item.icon, item.tool, p)
                    .size(px(19.))
                    .flex_none(),
            )
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(layout.label_gap))
                    .child(
                        text(item.name, font_size, if selected { p.text } else { p.sub })
                            .id(("tree-label", id))
                            .font_weight(if folder {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .min_w_0()
                            .truncate()
                            .when(hover_actions, |label| {
                                let hint = item.path.map_or_else(
                                    || item.name.to_owned(),
                                    |path| format!("{}    {}", item.name, path.display()),
                                );
                                label.tooltip(p.tree_tip(hint))
                            }),
                    )
                    .when_some(item.profile, |e, name| {
                        let icon_only = layout.badge_width == TreeMetrics::BADGE_ICON;
                        e.child(
                            row()
                                .id(("provider-badge", id))
                                .flex_none()
                                .h(px(15.))
                                .max_w(px(layout.badge_width))
                                .px(px(if icon_only { 3. } else { 4. }))
                                .gap(px(2.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(if self.prefs.light { p.line } else { p.active }))
                                .bg(rgb(mix(base, p.nav, if light { 38 } else { 14 })))
                                .child(crate::artwork::brand(
                                    if item.tool == Some(Tool::Claude) {
                                        "brand/Claude/Color"
                                    } else {
                                        "brand/OpenAI/Mono"
                                    },
                                    9.,
                                    p.sub,
                                ))
                                .when(!icon_only, |el| {
                                    el.child(
                                        text(badge_label(name), 10., p.sub).min_w_0().truncate(),
                                    )
                                })
                                .when(hover_actions, |chip| {
                                    chip.tooltip(p.tree_tip(format!(
                                        "{}: {name}",
                                        self.t("供应商", "Provider")
                                    )))
                                }),
                        )
                    })
                    .when(!folder && show_count, |e| {
                        e.child(count_chip(
                            count,
                            Some(if unread { p.accent } else { p.green }),
                            p,
                        ))
                    }),
            )
            .child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap(px(2.))
                    .w(px(TreeMetrics::ACTIONS))
                    .when(hover_actions, |el| {
                        el.group_hover("node", |style| style.invisible())
                    })
                    .when(item.pin != Pin::None && item.checked == 0, |el| {
                        el.child(p.tree_icon(PIN, 11., 0xff9f0a))
                    })
                    .when(unread && !show_count, |el| el.child(dot(p.accent)))
                    .when(item.checked > 0, |e| {
                        e.child(icon(if checked { CHECK } else { MINUS }, 13., p.accent))
                    })
                    .when(folder && show_count, |e| {
                        e.child(count_chip(count, None, p))
                    }),
            )
            .when(hover_actions, |e| {
                e.child(
                    row()
                        .absolute()
                        .right(px(metrics.end))
                        .gap(px(1.))
                        .invisible()
                        .group_hover("node", |s| s.visible())
                        .when(!folder, |el| {
                            el.child(
                                row()
                                    .id(("quick-pin", id))
                                    .size(px(22.))
                                    .rounded_md()
                                    .justify_center()
                                    .hover(move |s| s.bg(rgb(p.panel)))
                                    .tooltip(p.tree_tip(if item.pin != Pin::None {
                                        self.t("取消置顶", "Unpin")
                                    } else {
                                        self.t("置顶项目", "Pin project")
                                    }))
                                    .child(p.tree_icon(PIN, 13., 0xff9f0a))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        ui.toggle_project_pin(id, cx);
                                    })),
                            )
                        })
                        .when(!folder || count > 0, |el| {
                            el.child(
                                row()
                                    .id(("quick-start", id))
                                    .size(px(22.))
                                    .rounded_md()
                                    .justify_center()
                                    .hover(move |s| s.bg(rgb(p.panel)))
                                    .tooltip(p.tree_tip(if folder {
                                        self.t("启动本目录", "Start folder")
                                    } else {
                                        self.t("新开终端", "New terminal")
                                    }))
                                    .child(p.tree_icon(PLAY, 14., 0x34c759))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        if folder {
                                            ui.start_folder(id, cx);
                                        } else {
                                            ui.new_terminal(id, cx);
                                        }
                                    })),
                            )
                        })
                        .when(folder, |el| {
                            el.child(
                                p.icon_button(("more", id), MORE)
                                    .size(px(22.))
                                    .tooltip(p.tree_tip(self.t("更多操作", "More actions")))
                                    .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        ui.popup(id, e.position(), cx);
                                    })),
                            )
                        }),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.popup(id, e.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_drag(drag, move |node, _, _, cx| {
                let preview = cx.new(|_| node.clone());
                let _ = workspace.update(cx, |ui, cx| {
                    ui.tree_drop = Some(DropHint::new(&preview));
                    cx.notify();
                });
                preview
            })
            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                if e.modifiers().control {
                    ui.select_for_batch(id, cx);
                } else if folder {
                    if let Some(f) = ui.prefs.folder_mut(id) {
                        f.collapsed = !f.collapsed;
                    }
                    ui.save();
                    cx.notify();
                } else if e.click_count() == 2 {
                    ui.new_terminal(id, cx);
                } else {
                    ui.choose(id, cx);
                }
            }))
    }

    pub fn sidebar(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let compact = width == crate::dock::COMPACT_SIDEBAR;
        let dense = self.prefs.appearance.dense;
        let base = if self.prefs.light { p.panel } else { p.rail };
        let top = mix(base, p.rail, 82);
        let bottom = mix(base, p.rail, 78);
        let frame = col()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(base))
            .when(self.prefs.workspace_layout.sidebar_right, |el| {
                el.border_l_1()
            })
            .when(!self.prefs.workspace_layout.sidebar_right, |el| {
                el.border_r_1()
            })
            .border_color(rgb(mix(base, p.line, 12)));
        let footer = self
            .sidebar_footer(width, p, cx)
            .bg(rgb(bottom))
            .border_t_1()
            .border_color(rgb(mix(bottom, p.line, 16)));
        if !compact && self.sidebar_files_visible() {
            return frame.child(self.files_panel(p, cx)).child(footer);
        }
        if compact {
            return frame.child(self.compact_projects(p, top, cx)).child(footer);
        }
        let filter = self.prefs.appearance.sidebar.filter;
        let current = self.project_filter();
        let mode = self.preferences.sidebar_mode;
        let session_count = self.active_session_count();
        let session_attention = (mode == SidebarMode::Projects)
            .then(|| self.session_attention_color(p))
            .flatten();
        let editing = self.tree_edit.as_ref().filter(|e| e.tab.is_none());
        let metrics = TreeMetrics::new(width, dense);
        let tree_drag = DropHint::current(self.tree_drop.as_ref(), cx.has_active_drag());
        let dragging = tree_drag.is_some();
        let destination = tree_drag.and_then(|drag| drag.destination);
        let mut entries = vec![];
        if let Some(edit) = editing
            && edit.rename.is_none()
            && edit.parent.is_none()
        {
            let indent = metrics.layout(0, true, false, 0);
            entries.push(self.inline_name(edit, indent, p, cx).into_any_element());
        }
        let TreeRows { pins, main: rows } = self.sidebar_rows();
        let pinned = (!pins.is_empty()).then(|| pinned::PinnedProjects {
            entries: pins
                .iter()
                .map(|item| {
                    self.tree_entry(item, &metrics, None, p, cx)
                        .into_any_element()
                })
                .collect(),
            title: self.t("已置顶", "Pinned"),
            counts: self.prefs.appearance.counts,
            dense,
            inset: metrics.inset,
            theme: p,
        });
        let starts_with_folder = rows.first().is_some_and(|item| item.folder);
        for item in rows {
            if let Some(edit) = editing
                && edit.rename == Some(item.node)
            {
                let indent = metrics.layout(item.level, item.folder, item.profile.is_some(), 0);
                entries.push(self.inline_name(edit, indent, p, cx).into_any_element());
                continue;
            }
            let mark = destination
                .filter(|d| item.pin != Pin::Shortcut && d.target == Some(item.node))
                .map(|d| d.zone);
            entries.push(
                self.tree_entry(&item, &metrics, mark, p, cx)
                    .into_any_element(),
            );
            if let Some(edit) = editing
                && edit.rename.is_none()
                && edit.parent == Some(item.node)
            {
                let indent = metrics.layout(item.level + 1, true, false, 0);
                entries.push(self.inline_name(edit, indent, p, cx).into_any_element());
            }
        }
        let empty = entries.is_empty();
        let narrow = width < 200.;
        let compact_actions = dense || width < 276.;
        let active_terminal = self.active_terminal_project().is_some();
        let projects_selected = mode == SidebarMode::Projects;
        let sessions_selected = mode == SidebarMode::Sessions;
        let heading = row()
            .id("tree-heading")
            .h(px(if dense { 45. } else { 49. }))
            .bg(rgb(top))
            .border_b_1()
            .border_color(rgb(mix(top, p.line, 16)))
            .pt(px(4.))
            .flex_none()
            .px(px(if narrow {
                5.
            } else if width < 220. {
                6.
            } else if compact_actions {
                10.
            } else {
                12.
            }))
            .gap(px(if compact_actions { 2. } else { 4. }))
            .when(!dragging, |el| {
                el.child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            row()
                                .id("sidebar-mode-projects")
                                .h(px(26.))
                                .px(px(7.))
                                .rounded(px(7.))
                                .flex_none()
                                .cursor_pointer()
                                .when(projects_selected, |el| el.bg(rgb(p.active)))
                                .when(!projects_selected, |el| {
                                    el.hover(move |s| s.bg(rgb(p.hover)))
                                })
                                .active(move |s| s.bg(rgb(p.pressed)))
                                .child(
                                    text(
                                        self.t("项目", "Projects"),
                                        12.,
                                        if projects_selected { p.accent } else { p.muted },
                                    )
                                    .font_weight(if projects_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .whitespace_nowrap(),
                                )
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.set_sidebar_mode(SidebarMode::Projects, cx);
                                })),
                        )
                        .child(
                            row()
                                .id("sidebar-mode-sessions")
                                .h(px(26.))
                                .px(px(7.))
                                .gap(px(4.))
                                .rounded(px(7.))
                                .flex_none()
                                .cursor_pointer()
                                .when(sessions_selected, |el| el.bg(rgb(p.active)))
                                .when(!sessions_selected, |el| {
                                    el.hover(move |s| s.bg(rgb(p.hover)))
                                })
                                .active(move |s| s.bg(rgb(p.pressed)))
                                .child(
                                    text(
                                        self.t("会话", "Sessions"),
                                        12.,
                                        if sessions_selected { p.accent } else { p.muted },
                                    )
                                    .font_weight(if sessions_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .whitespace_nowrap(),
                                )
                                .when(session_count > 0, |el| {
                                    el.child(text(
                                        count_label(session_count),
                                        10.5,
                                        if sessions_selected { p.accent } else { p.sub },
                                    ))
                                })
                                .when_some(session_attention, |el, color| {
                                    el.child(dot(color).size(px(5.)))
                                })
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.set_sidebar_mode(SidebarMode::Sessions, cx);
                                })),
                        ),
                )
                .child(
                    p.icon_button(
                        "collapse-tree",
                        if self.prefs.workspace_layout.sidebar_right {
                            CHEVRON
                        } else {
                            "ChevronLeft"
                        },
                    )
                    .w(px(if compact_actions { 28. } else { 32. }))
                    .rounded(px(10.))
                    .bg(rgb(p.raised))
                    .tooltip(p.tip(self.t("折叠侧栏", "Collapse sidebar")))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        ui.collapse_projects(true, window, cx);
                    })),
                )
                .when(projects_selected && width >= 208., |header| {
                    header.child(
                        row()
                            .id("locate-project")
                            .h(px(28.))
                            .w(px(if compact_actions { 28. } else { 32. }))
                            .flex_none()
                            .justify_center()
                            .bg(rgb(p.raised))
                            .rounded(px(10.))
                            .when(active_terminal, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .active(move |style| style.bg(rgb(p.pressed)))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.locate_active_terminal(cx);
                                    }))
                            })
                            .when(!active_terminal, |el| el.opacity(0.45))
                            .when(editing.is_none(), |el| {
                                el.tooltip(p.tip(if active_terminal {
                                    self.t("定位当前终端目录", "Locate current terminal folder")
                                } else {
                                    self.t("当前没有活动终端", "No active terminal")
                                }))
                            })
                            .child(p.symbol(symbols::LOCATE, 16.)),
                    )
                })
                .when(projects_selected && width >= 236., |header| {
                    header.child(
                        row()
                            .id("new-folder")
                            .h(px(28.))
                            .w(px(if compact_actions { 28. } else { 37. }))
                            .flex_none()
                            .justify_center()
                            .bg(rgb(p.raised))
                            .rounded(px(10.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .active(move |style| style.bg(rgb(p.pressed)))
                            .when(editing.is_none(), |el| {
                                el.tooltip(p.tip(self.t("新增目录", "New folder")))
                            })
                            .child(p.symbol(symbols::ADD_FOLDER, 17.))
                            .on_click(cx.listener(|ui, _, _, cx| ui.new_folder(None, cx))),
                    )
                })
                .when(projects_selected, |header| {
                    let icon_only = width < 268.;
                    header.child(
                        p.primary("create-project")
                            .when(icon_only, |btn| btn.w(px(28.)).px_0())
                            .when(!icon_only, |btn| {
                                btn.px(px(10.))
                                    .gap(px(1.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(gpui::rems(12. / 16.))
                            })
                            .child(p.tree_icon(ADD, 11., p.on_primary))
                            .when(!icon_only, |btn| btn.child(self.t("新建", "New")))
                            .tooltip(p.tip(self.t("新建项目", "New project")))
                            .on_click(cx.listener(|ui, _, _, cx| ui.new_project(None, cx))),
                    )
                })
                .when(sessions_selected, |header| {
                    let icon_only = width < 240.;
                    header.child(
                        p.primary("session-launch")
                            .when(icon_only, |btn| btn.w(px(28.)).px_0())
                            .when(!icon_only, |btn| {
                                btn.px(px(10.))
                                    .gap(px(1.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(gpui::rems(12. / 16.))
                            })
                            .child(p.tree_icon(ADD, 11., p.on_primary))
                            .when(!icon_only, |btn| btn.child(self.t("启动", "Start")))
                            .tooltip(p.tip(self.t("新建终端", "New terminal")))
                            .on_click(cx.listener(|ui, e: &ClickEvent, _, cx| {
                                ui.launch_menu(e.position(), cx);
                            })),
                    )
                })
            })
            .when(dragging, |el| {
                el.justify_center()
                    .child(p.symbol(symbols::FILES, 15.))
                    .child(text(self.t("放到根目录", "Move to root"), 13., p.accent))
                    .drag_over::<DragNode>(move |s, _, _, _| s.bg(rgb(p.active)))
            })
            .on_drop(cx.listener(Self::drop_root));
        let tree = col()
            .id("projects")
            .track_scroll(&self.project_scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(metrics.inset))
            .pt(px(if dense {
                2.
            } else if starts_with_folder {
                8.
            } else {
                4.
            }))
            .pb(px(8.))
            .children(entries)
            .when(empty, |el| el.child(self.empty_projects(current, p, cx)))
            .when(dragging, |e| {
                e.child(
                    row()
                        .h(px(32.))
                        .flex_none()
                        .mt(px(6.))
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(p.line))
                        .when(destination.is_some_and(|d| d.target.is_none()), |d| {
                            d.bg(rgb(p.active))
                        })
                        .child(text(self.t("移至根目录", "Drop at root"), 12., p.muted)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                    ui.popup(0, e.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_drag_move(cx.listener(Self::tree_drag_move))
            .on_drop(cx.listener(Self::tree_drop));
        if mode == SidebarMode::Sessions && !dragging {
            return frame
                .child(heading)
                .child(self.sessions_panel(metrics.inset, dense, p, cx))
                .child(footer);
        }
        frame
            .child(heading)
            .when(filter && editing.is_none(), |el| {
                let opened = self
                    .tabs
                    .iter()
                    .map(|t| t.project)
                    .collect::<HashSet<_>>()
                    .len();
                let pinned = self.prefs.projects.iter().filter(|p| p.pinned).count();
                let filters = [
                    (
                        ProjectFilter::All,
                        self.t("全部", "All"),
                        self.prefs.projects.len(),
                    ),
                    (ProjectFilter::Open, self.t("已开启", "Open"), opened),
                    (ProjectFilter::Pinned, self.t("已置顶", "Pinned"), pinned),
                ];
                el.child(
                    row()
                        .flex_none()
                        .mx(px(if self.prefs.appearance.dense { 8. } else { 10. }))
                        .mb(px(7.))
                        .children(filters.into_iter().map(|(kind, label, count)| {
                            let selected = kind == current;
                            let caption = format!("{label} {count}");
                            row()
                                .id(("tree-filter", kind as usize))
                                .flex_1()
                                .min_w_0()
                                .h(px(28.))
                                .rounded_md()
                                .justify_center()
                                .cursor_pointer()
                                .when(selected, |e| e.bg(rgb(p.active)))
                                .when(!selected, |e| e.hover(move |s| s.bg(rgb(p.hover))))
                                .active(move |style| style.bg(rgb(p.pressed)))
                                .when(width < 245. && self.tree_hover_enabled(cx), |e| {
                                    e.tooltip(p.tree_tip(caption.clone()))
                                })
                                .child(
                                    text(caption, 11., if selected { p.accent } else { p.muted })
                                        .min_w_0()
                                        .truncate(),
                                )
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.set_tree_filter(kind, cx);
                                }))
                        })),
                )
            })
            .when(!self.selected.is_empty(), |el| {
                el.child(
                    row()
                        .h(px(35.))
                        .px(px(9.))
                        .gap(px(5.))
                        .flex_none()
                        .child(
                            p.button("batch", self.t("启动已选", "Start selected"))
                                .h(px(27.))
                                .flex_1()
                                .px(px(4.))
                                .child(self.selected.len().to_string())
                                .on_click(cx.listener(|ui, _, _, cx| ui.launch_selected(cx))),
                        )
                        .child(p.icon_button("deselect", CROSS).on_click(cx.listener(
                            |ui, _, _, cx| {
                                ui.selected.clear();
                                cx.notify();
                            },
                        ))),
                )
            })
            .child(
                col()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when_some(pinned, |el, pins| {
                        el.child(pins).child(
                            div()
                                .flex_none()
                                .h(px(1.))
                                .my(px(4.))
                                .mx(px(metrics.inset))
                                .bg(rgb(mix(base, p.line, 42))),
                        )
                    })
                    .child(tree)
                    .child(scroll_flash("project-scrollbar", &self.project_scroll, p)),
            )
            .child(footer)
    }

    fn sidebar_footer(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        use crate::settings::Section;
        let compact = width == crate::dock::COMPACT_SIDEBAR;
        let narrow = width < 210.;
        let hook_tip = self.sidebar_hook_tip();
        let action = |id: &'static str, tip: &'static str, tint: u32| {
            row()
                .id(id)
                .size(px(28.))
                .flex_none()
                .rounded(px(8.))
                .when(self.prefs.light, |el| {
                    el.border_1().border_color(gpui::rgba(tint << 8 | 0x2e))
                })
                .justify_center()
                .cursor_pointer()
                .active(move |style| style.bg(rgb(p.pressed)))
                .tooltip(p.tip(tip))
        };
        row()
            .flex_none()
            .py(px(if compact { 8. } else { 10. }))
            .gap(px(if narrow { 2. } else { 8. }))
            .px(px(if narrow { 6. } else { 10. }))
            .justify_end()
            .when(compact, |el| el.flex_col().gap(px(6.)))
            .child(
                action(
                    "sidebar-usage",
                    self.t("会话用量与费用", "Session usage and costs"),
                    mix(p.green, p.text, 18),
                )
                .hover(move |el| el.bg(gpui::rgba(p.green << 8 | 0x29)))
                .child(p.symbol(symbols::USAGE, 17.))
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.open_session_usage(None, cx);
                })),
            )
            .child(
                action("sidebar-hooks", hook_tip, p.green)
                    .hover(move |el| el.bg(gpui::rgba(p.green << 8 | 0x24)))
                    .child(hook_light::indicator(
                        p.green,
                        self.prefs.appearance.low_memory,
                    ))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.section = Section::Hooks;
                        ui.navigate(Page::Settings, cx)
                    })),
            )
            .child(
                action(
                    "settings-side",
                    self.t("设置  Ctrl+,", "Settings  Ctrl+,"),
                    mix(p.primary, p.text, 18),
                )
                .hover(move |el| el.bg(gpui::rgba(p.primary << 8 | 0x24)))
                .child(p.symbol(symbols::SETTINGS, 17.))
                .on_click(cx.listener(|ui, _, _, cx| ui.open_settings(cx))),
            )
    }
}

#[test]
fn open_filter_prunes_empty_folders_but_keeps_collapsed_parents() {
    let mut prefs = Settings::default();
    let a = prefs.create_folder("Open".into(), None).unwrap();
    prefs.create_folder("Empty".into(), None).unwrap();
    let first = prefs.select("A".into());
    let other = prefs.select("B".into());
    prefs.move_node(first, Some(a), None).unwrap();
    prefs.move_node(other, Some(a), None).unwrap();
    prefs.folder_mut(a).unwrap().collapsed = true;
    let visible = filtered_rows(&prefs, &HashSet::new(), Some(&HashSet::from([first])), None).main;
    assert_eq!(visible.len(), 1);
    assert_eq!((visible[0].node, visible[0].count), (a, 1));
    assert_eq!(rows(&prefs, &HashSet::new()).main.len(), 2);
}

#[test]
fn provider_badge_keeps_the_short_name_and_model_series() {
    assert_eq!(badge_label("  公司 / 研发 "), "公司");
    assert_eq!(badge_label("Amz_team"), "Amz");
    assert_eq!(badge_label("gpt-5.4-company"), "gpt-5.4");
    assert_eq!(badge_label("Claude-Sonnet 4"), "Claude-Son");
    assert_eq!(
        badge_label("非常长的供应商名称示例一"),
        "非常长的供应商名称示"
    );
}

#[test]
fn badge_matches_only_the_project_default_cli() {
    let mut prefs = Settings::default();
    let id = prefs.select("demo".into());
    let provider_id = prefs.allocate();
    prefs.providers.push(crate::model::Provider {
        id: provider_id,
        name: "Claude-A".into(),
        tool: Tool::Claude,
        target: r"C:\example\settings.json".into(),
        managed: None,
    });
    assert!(prefs.bind(id, Tool::Claude, Some(provider_id)));
    for tool in [Some(Tool::Codex), Some(Tool::Cmd), None, Some(Tool::Claude)] {
        prefs.project_mut(id).unwrap().tool = tool;
        assert_eq!(
            rows(&prefs, &HashSet::new()).main[0].profile,
            (tool == Some(Tool::Claude)).then_some("Claude-A")
        );
    }
    assert!(prefs.set_default_provider(Tool::Claude, Some(provider_id)));
    assert!(prefs.bind(id, Tool::Claude, None));
    assert_eq!(
        rows(&prefs, &HashSet::new()).main[0].profile,
        None,
        "workspace default is not a project-level provider binding"
    );
    assert!(prefs.bind(id, Tool::Claude, Some(provider_id)));
    assert_eq!(
        rows(&prefs, &HashSet::new()).main[0].profile,
        Some("Claude-A")
    );
    prefs.project_mut(id).unwrap().tool = Some(Tool::Codex);
    assert_eq!(rows(&prefs, &HashSet::new()).main[0].profile, None);
}

#[test]
fn collapsed_counts_nested_and_pinned_projects_once() {
    let mut settings = Settings::default();
    let root = settings.create_folder("Work".into(), None).unwrap();
    let dir = settings
        .create_folder("Frontend".into(), Some(root))
        .unwrap();
    let a = settings.select("one".into());
    let b = settings.select("two".into());
    settings.move_node(a, Some(dir), None).unwrap();
    settings.move_node(b, Some(dir), None).unwrap();
    settings.project_mut(a).unwrap().pinned = true;
    settings.folder_mut(dir).unwrap().collapsed = true;
    let list = rows(&settings, &HashSet::from([a, b]));
    assert_eq!(list.main.len(), 2);
    assert_eq!(list.pins.len(), 1);
    let view: Vec<_> = list.pins.into_iter().chain(list.main).collect();
    assert_eq!(
        view.iter().map(|r| r.node).collect::<Vec<_>>(),
        [a, root, dir]
    );
    assert_eq!((view[1].count, view[2].checked), (2, 2));
    settings.expand_ancestors(Some(dir));
    assert_eq!(
        rows(&settings, &HashSet::new())
            .main
            .iter()
            .filter_map(TreeRow::id)
            .collect::<Vec<_>>(),
        [a, b]
    );
}
