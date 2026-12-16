mod drag;
use crate::{
    find::Line,
    model::{Settings, Tool},
    style::*,
    workspace::{Page, Workspace},
};
pub use drag::DropHint;
use drag::{DragNode, Zone, insertion_line};
use gpui::{
    ClickEvent, ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, div,
    prelude::*, px, rgb,
};
use std::collections::{HashMap, HashSet};

pub struct TreeEdit {
    pub line: Line,
    pub(crate) tab: Option<u64>,
    rename: Option<u64>,
    parent: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum ProjectFilter {
    #[default]
    All,
    Open,
    Pinned,
}

pub struct TreeRow<'a> {
    node: u64,
    parent: Option<u64>,
    folder: bool,
    pinned: bool,
    collapsed: bool,
    color: Option<u32>,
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

// Build the visible order and recursive counts together. Even a folded folder
// includes all descendants. Pinned projects appear once but still belong to a folder.
fn rows<'a>(prefs: &'a Settings, selected: &HashSet<u64>) -> Vec<TreeRow<'a>> {
    filtered_rows(prefs, selected, None)
}

fn filtered_rows<'a>(
    prefs: &'a Settings,
    selected: &HashSet<u64>,
    open: Option<&HashSet<u64>>,
) -> Vec<TreeRow<'a>> {
    let mut nodes = HashMap::new();
    for f in &prefs.folders {
        nodes.insert(
            f.id,
            TreeRow {
                node: f.id,
                parent: f.parent,
                folder: true,
                pinned: false,
                collapsed: f.collapsed,
                color: f.color,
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
                pinned: p.pinned,
                collapsed: false,
                color: p.color,
                name: &p.name,
                tool: p.default_app(),
                level: 0,
                count: 1,
                checked: usize::from(selected.contains(&p.id)),
                profile: p
                    .default_app()
                    .and_then(|t| p.provider(t).or_else(|| prefs.default_provider(t)))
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
        .remove(&None)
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
        node.level = if node.pinned { 0 } else { level };
        seen.push((id, visible));
        if let Some(items) = children.remove(&Some(id)) {
            stack.extend(
                items
                    .into_iter()
                    .rev()
                    .map(|child| (child, level + 1, visible && !node.collapsed)),
            );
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
    let mut ordered = vec![];
    for id in &prefs.order {
        if nodes.get(id).is_some_and(|n| n.pinned)
            && let Some(pin) = nodes.remove(id)
        {
            ordered.push(pin);
        }
    }
    ordered.extend(
        seen.into_iter()
            .filter(|(_, visible)| *visible)
            .filter_map(|(id, _)| nodes.remove(&id)),
    );
    if open.is_some() {
        ordered.retain(|item| item.count > 0);
    }
    ordered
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

fn node_icon(folder: bool, color: Option<u32>, p: Theme) -> Div {
    if folder {
        let base = color.unwrap_or(0x5798fa);
        div()
            .w(px(16.))
            .h(px(14.))
            .relative()
            .flex_none()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(7.))
                    .h(px(5.))
                    .rounded_t(px(2.))
                    .bg(rgb(base)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .rounded(px(2.))
                    .bg(rgb(base)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(1.))
                    .right(px(1.))
                    .h(px(2.))
                    .rounded_t(px(1.))
                    .bg(rgb(0xffffff))
                    .opacity(0.8),
            )
            .child(
                div()
                    .absolute()
                    .top(px(5.))
                    .left_0()
                    .right_0()
                    .h(px(4.))
                    .bg(rgb(0xffffff))
                    .opacity(0.2),
            )
    } else {
        row()
            .size(px(16.))
            .flex_none()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(p.muted))
            .bg(rgb(0x313132))
            .justify_center()
            .child(icon(TERMINAL, 12., color.unwrap_or(0x82e18e)))
    }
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

    pub fn project_rows(&self) -> Vec<TreeRow<'_>> {
        match self.project_filter() {
            ProjectFilter::Open => {
                let open = self.tabs.iter().map(|t| t.project).collect();
                filtered_rows(&self.prefs, &self.selected, Some(&open))
            }
            ProjectFilter::Pinned => rows(&self.prefs, &self.selected)
                .into_iter()
                .filter(|r| r.pinned)
                .collect(),
            ProjectFilter::All => rows(&self.prefs, &self.selected),
        }
    }

    pub fn new_folder(&mut self, parent: Option<u64>, cx: &mut Context<Self>) {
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
        self.tree_edit = Some(TreeEdit {
            line: Line::from_text(name),
            tab: None,
            parent,
            rename: Some(id),
        });
        cx.notify();
    }
    pub(crate) fn rename_tab(&mut self, id: u64, name: String, cx: &mut Context<Self>) {
        self.reset_input();
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.tab_scroll.scroll_to_item(index);
        }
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
            if !name.is_empty()
                && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id)
            {
                tab.title = Some(name);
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
            "a" if key.modifiers.control => draft.line.all = true,
            "c" if key.modifiers.control && draft.line.all => {
                cx.write_to_clipboard(ClipboardItem::new_string(draft.line.query.clone()))
            }
            name => draft.line.edit(name),
        }
        cx.notify();
    }
    fn inline_name(
        &self,
        draft: &TreeEdit,
        indent: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        row()
            .id("inline-name")
            .flex_none()
            .h(px(44.))
            .gap(px(11.))
            .pl(px(indent + 7.))
            .pr(px(16.))
            .child(node_icon(
                draft
                    .rename
                    .is_none_or(|id| self.prefs.folder(id).is_some()),
                None,
                p,
            ))
            .child(
                self.line_field(&draft.line, "", p, cx)
                    .h(px(34.))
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
        width: f32,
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
        let hover_actions = self.menu.is_none()
            && self.confirm.is_none()
            && self.editor.is_none()
            && !cx.has_active_drag();
        let unread = !folder && self.tabs.iter().any(|t| t.project == id && t.unread);
        let live = self
            .tabs
            .iter()
            .filter(|t| t.project == id && t.live())
            .count();
        // 同层图标对齐；窄栏收紧缩进和标签，而不是把供应商挤掉。
        let step = if self.prefs.appearance.dense {
            16.
        } else {
            23.
        };
        let indent =
            (item.level as f32 * step + if folder { 8. } else { 15. }).min((width - 171.).max(0.));
        let badge_width = (width - indent - 125.).clamp(38., 64.);
        let drag = DragNode {
            id,
            folder,
            name: item.name.to_string(),
            theme: p,
        };
        let mark = self
            .tree_drop
            .filter(|hint| cx.has_active_drag() && hint.target == Some(id))
            .map(|h| h.zone);
        let count = if folder { item.count } else { live };
        row()
            .id(("tree-node", id))
            .relative()
            .group("node")
            .flex_none()
            .w_full()
            .h(px(if self.prefs.appearance.dense {
                30.
            } else {
                36.
            }))
            .pl(px(indent))
            .pr(px(9.))
            .gap(px(9.))
            .rounded_md()
            .cursor_pointer()
            .when(folder, |e| e.bg(gpui::rgba(p.panel << 8 | 0x62)))
            .when(target || selected || checked, |e| e.bg(rgb(p.hover)))
            .when(selected, |e| {
                e.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.))
                        .bottom(px(6.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(rgb(p.accent)),
                )
            })
            .hover(move |s| s.bg(rgb(p.hover)))
            .when_some(mark, |e, zone| match zone {
                Zone::Inside => e.bg(rgb(p.active)).border_1().border_color(rgb(p.accent)),
                other => e.child(insertion_line(p, other == Zone::After)),
            })
            .when(folder, |e| {
                e.child(icon(
                    if item.collapsed { CHEVRON } else { DOWN },
                    11.,
                    p.muted,
                ))
            })
            .child(if let Some(tool) = item.tool {
                crate::editor::tool_icon(tool, p)
            } else {
                node_icon(folder, color, p)
            })
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        text(item.name, 13., if selected { p.text } else { p.sub })
                            .id(("tree-label", id))
                            .when(folder, |s| s.font_weight(FontWeight::SEMIBOLD))
                            .min_w_0()
                            .truncate()
                            .when_some(item.path.filter(|_| hover_actions), |label, path| {
                                label.tooltip(p.tip(format!("{}    {}", item.name, path.display())))
                            }),
                    )
                    .when_some(item.profile, |e, name| {
                        e.child(
                            row()
                                .id(("provider-badge", id))
                                .flex_none()
                                .h(px(15.))
                                .max_w(px(badge_width))
                                .px(px(4.))
                                .gap(px(2.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(if self.prefs.light { p.line } else { p.active }))
                                .bg(rgb(p.bg))
                                .child(if item.tool == Some(Tool::Claude) {
                                    icon(STAR, 10., p.sub)
                                } else {
                                    codex_mark(10., p.sub)
                                })
                                .child(text(badge_label(name), 10., p.sub).min_w_0().truncate())
                                .when(hover_actions, |chip| {
                                    chip.tooltip(
                                        p.tip(format!("{}: {name}", self.t("供应商", "Provider"))),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap(px(5.))
                    .when(!folder, |e| e.min_w(px(45.)))
                    .when(item.pinned, |e| e.child(icon(PIN, 11., p.accent)))
                    .when(unread, |e| e.child(dot(p.accent)))
                    .when(item.checked > 0, |e| {
                        e.child(icon(if checked { CHECK } else { MINUS }, 13., p.accent))
                    })
                    .when(count > 0 && self.prefs.appearance.counts, |e| {
                        e.child(
                            row()
                                .flex_none()
                                .h(px(15.))
                                .px(px(5.))
                                .border_1()
                                .border_color(rgb(p.active))
                                .rounded_full()
                                .child(text(
                                    count.to_string(),
                                    10.5,
                                    if !folder && live > 0 {
                                        p.green
                                    } else {
                                        p.muted
                                    },
                                )),
                        )
                    }),
            )
            .when(hover_actions, |e| {
                e.child(
                    row()
                        .absolute()
                        .right(px(4.))
                        .px(px(2.))
                        .gap(px(1.))
                        .rounded_md()
                        .bg(rgb(p.hover))
                        .invisible()
                        .group_hover("node", |s| s.visible())
                        .when(!folder, |el| {
                            el.child(
                                row()
                                    .id(("quick-pin", id))
                                    .size(px(24.))
                                    .rounded_md()
                                    .justify_center()
                                    .hover(move |s| s.bg(rgb(p.panel)))
                                    .tooltip(p.tip(if item.pinned {
                                        self.t("取消置顶", "Unpin")
                                    } else {
                                        self.t("置顶项目", "Pin project")
                                    }))
                                    .child(filled_icon(
                                        PIN,
                                        13.,
                                        if item.pinned { p.accent } else { 0xbf892e },
                                    ))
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
                                    .size(px(24.))
                                    .rounded_md()
                                    .justify_center()
                                    .hover(move |s| s.bg(rgb(p.panel)))
                                    .tooltip(p.tip(if folder {
                                        self.t("启动本目录", "Start folder")
                                    } else {
                                        self.t("打开终端", "Open terminal")
                                    }))
                                    .child(filled_icon(PLAY, 14., p.green))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        cx.stop_propagation();
                                        if folder {
                                            ui.start_folder(id, cx);
                                        } else {
                                            ui.open_terminal(id, cx);
                                        }
                                    })),
                            )
                        })
                        .when(folder, |el| {
                            el.child(
                                p.icon_button(("more", id), MORE)
                                    .size(px(24.))
                                    .tooltip(p.tip(self.t("更多操作", "More actions")))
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
            .on_drag(drag, |node, _, _, cx| cx.new(|_| node.clone()))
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
                    ui.open_terminal(id, cx);
                } else {
                    ui.choose(id, cx);
                }
            }))
    }

    pub fn sidebar(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let filter = self.prefs.appearance.sidebar.filter;
        let current = self.project_filter();
        let editing = self.tree_edit.as_ref().filter(|e| e.tab.is_none());
        let mut entries = vec![];
        if let Some(edit) = editing
            && edit.rename.is_none()
            && edit.parent.is_none()
        {
            entries.push(self.inline_name(edit, 4., p, cx).into_any_element());
        }
        for item in self.project_rows() {
            let step = if self.prefs.appearance.dense {
                16.
            } else {
                23.
            };
            let indent = (item.level as f32 * step + 6.).min(width - 164.);
            if let Some(edit) = editing
                && edit.rename == Some(item.node)
            {
                entries.push(self.inline_name(edit, indent, p, cx).into_any_element());
                continue;
            }
            entries.push(self.tree_entry(&item, width, p, cx).into_any_element());
            if let Some(edit) = editing
                && edit.rename.is_none()
                && edit.parent == Some(item.node)
            {
                entries.push(
                    self.inline_name(edit, indent + 15., p, cx)
                        .into_any_element(),
                );
            }
        }
        let empty = entries.is_empty();
        let dragging = cx.has_active_drag();
        let heading = row()
            .id("tree-heading")
            .h(px(49.))
            .flex_none()
            .px(px(10.))
            .gap(px(5.))
            .when(!dragging, |el| {
                el.child(
                    text(self.t("项目", "Projects"), 13., p.accent)
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    p.icon_button(
                        "collapse-tree",
                        if self.prefs.workspace_layout.sidebar_right {
                            CHEVRON
                        } else {
                            "M15 6l-6 6 6 6"
                        },
                    )
                    .size(px(28.))
                    .bg(rgb(p.panel))
                    .tooltip(p.tip(self.t("收起侧栏", "Hide sidebar")))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        ui.toggle_sidebar(window.viewport_size().width.into(), cx);
                    })),
                )
                .child(
                    row()
                        .id("new-folder")
                        .h(px(28.))
                        .w(px(34.))
                        .justify_center()
                        .bg(rgb(p.panel))
                        .rounded_lg()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .tooltip(p.tip(self.t("新增目录", "New folder")))
                        .child(
                            node_icon(true, None, p).child(
                                div()
                                    .absolute()
                                    .left(px(3.))
                                    .top(px(4.))
                                    .child(icon(ADD, 10., 0xffffff)),
                            ),
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.new_folder(None, cx))),
                )
                .child(
                    p.primary("create-folder")
                        .h(px(29.))
                        .px(px(9.))
                        .gap(px(3.))
                        .rounded_lg()
                        .text_size(px(12.))
                        .child(icon(ADD, 14., p.on_primary))
                        .child(self.t("新建", "New"))
                        .tooltip(p.tip(self.t("在项目树中新建目录", "Create folder in tree")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.new_folder(None, cx))),
                )
            })
            .when(dragging, |el| {
                el.justify_center()
                    .child(icon(FOLDER, 15., p.accent))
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
            .px(px(5.))
            .pb(px(8.))
            .children(entries)
            .when(empty, |e| {
                e.child(
                    col()
                        .px(px(9.))
                        .mt(px(22.))
                        .gap(px(8.))
                        .child(
                            text(
                                match current {
                                    ProjectFilter::Open => {
                                        self.t("没有已开启的项目", "No open projects")
                                    }
                                    ProjectFilter::Pinned => {
                                        self.t("没有已置顶的项目", "No pinned projects")
                                    }
                                    ProjectFilter::All => self.t("还没有项目", "No projects yet"),
                                },
                                13.,
                                p.sub,
                            )
                            .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            text(
                                if current == ProjectFilter::Pinned {
                                    self.t(
                                        "切换到“全部”，右击项目置顶。",
                                        "Switch to All and right-click a project to pin it.",
                                    )
                                } else if current == ProjectFilter::Open {
                                    self.t(
                                        "切换到“全部”以打开终端。",
                                        "Switch to All to open a terminal.",
                                    )
                                } else {
                                    self.t(
                                        "新建目录后，右击目录新增终端。",
                                        "Create a folder, then right-click it to add a terminal.",
                                    )
                                },
                                12.,
                                p.muted,
                            )
                            .line_height(px(20.)),
                        ),
                )
            })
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
                        .when(self.tree_drop.is_some_and(|d| d.target.is_none()), |d| {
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
        col()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(p.rail))
            .when(self.prefs.workspace_layout.sidebar_right, |el| {
                el.border_l_1()
            })
            .when(!self.prefs.workspace_layout.sidebar_right, |el| {
                el.border_r_1()
            })
            .border_color(rgb(p.line))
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
                                .when(selected, |e| e.bg(rgb(p.panel)))
                                .when(!selected, |e| e.hover(move |s| s.bg(rgb(p.hover))))
                                .when(width < 245. && !dragging, |e| {
                                    e.tooltip(p.tip(caption.clone()))
                                })
                                .child(
                                    text(caption, 11., if selected { p.accent } else { p.muted })
                                        .min_w_0()
                                        .truncate(),
                                )
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if ui.preferences.project_filter != kind {
                                        ui.preferences.project_filter = kind;
                                        ui.selected.clear();
                                        ui.project_scroll.scroll_to_item(0);
                                    }
                                    cx.notify();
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
            .child(tree)
            .child(self.sidebar_footer(p, cx))
    }

    fn sidebar_footer(&self, p: Theme, cx: &Context<Self>) -> Div {
        use crate::settings::Section;
        let configured = self.backups.directory_selected();
        let label = if configured {
            self.t("本地备份", "Local backup")
        } else {
            self.t("未配置", "Not set")
        };
        let hooks = self.prefs.appearance.local_hooks_enabled();
        let hook_tip = if hooks {
            self.t(
                "Hook · 已开启终端或任务事件通知",
                "Hooks · Terminal or task notifications on",
            )
        } else {
            self.t(
                "Hook · 未开启终端或任务事件通知",
                "Hooks · Terminal or task notifications off",
            )
        };
        let action = |id: &'static str, tip: &'static str| {
            row()
                .id(id)
                .size(px(30.))
                .flex_none()
                .rounded_md()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .tooltip(p.tip(tip))
        };
        row()
            .flex_none()
            .h(px(42.))
            .gap(px(5.))
            .px(px(9.))
            .child(
                row().id("sidebar-backup")
                    .flex_1().min_w_0().h(px(30.)).gap(px(5.)).cursor_pointer()
                    .tooltip(p.tip(self.t("同步与备份 · 本地备份目录", "Sync & backup · Local backup folder")))
                    .child(icon("M6 17a5 5 0 0 1-.4-10A7 7 0 0 1 19 9a4 4 0 0 1-1 8 M9 14l3-3 3 3 M12 11v10",15.,p.muted))
                    .child(text(label,12.,p.muted).truncate())
                    .on_click(cx.listener(|ui,_,_,cx|{
                        ui.section=Section::Backup;
                        ui.navigate(Page::Settings,cx)
                    }))
            )
            .child(
                action("sidebar-usage",self.t("会话用量与费用","Session usage and costs"))
                    .child(row().items_end().gap(px(2.)).children([10.,16.,7.].map(|h|{
                        div().w(px(3.)).h(px(h)).rounded_full().bg(rgb(p.green))
                    })))
                    .on_click(cx.listener(|ui,_,_,cx|{
                        ui.open_sessions(None,cx);
                        ui.show_session_usage(true,cx);
                    }))
            )
            .child(
                action("sidebar-hooks",hook_tip)
                    .child(dot(if hooks {p.green} else {p.muted}).size(px(11.)))
                    .on_click(cx.listener(|ui,_,_,cx|{
                        ui.section=Section::Hooks;
                        ui.navigate(Page::Settings,cx)
                    }))
            )
            .child(
                action("settings-side",self.t("设置  Ctrl+,", "Settings  Ctrl+,"))
                    .child(icon(SLIDERS,16.,p.muted))
                    .on_click(cx.listener(|ui,_,_,cx|ui.open_settings(cx)))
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
    let visible = filtered_rows(&prefs, &HashSet::new(), Some(&HashSet::from([first])));
    assert_eq!(visible.len(), 1);
    assert_eq!((visible[0].node, visible[0].count), (a, 1));
    assert_eq!(rows(&prefs, &HashSet::new()).len(), 2);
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
            rows(&prefs, &HashSet::new())[0].profile,
            (tool == Some(Tool::Claude)).then_some("Claude-A")
        );
    }
    assert!(prefs.set_default_provider(Tool::Claude, Some(provider_id)));
    assert!(prefs.bind(id, Tool::Claude, None));
    assert_eq!(rows(&prefs, &HashSet::new())[0].profile, Some("Claude-A"));
    prefs.project_mut(id).unwrap().tool = Some(Tool::Codex);
    assert_eq!(rows(&prefs, &HashSet::new())[0].profile, None);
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
    let view = rows(&settings, &HashSet::from([a, b]));
    assert_eq!(
        view.iter().map(|r| r.node).collect::<Vec<_>>(),
        [a, root, dir]
    );
    assert_eq!((view[1].count, view[2].checked), (2, 2));
    settings.expand_ancestors(Some(dir));
    assert_eq!(
        rows(&settings, &HashSet::new())
            .iter()
            .filter_map(TreeRow::id)
            .collect::<Vec<_>>(),
        [a, b]
    );
}
