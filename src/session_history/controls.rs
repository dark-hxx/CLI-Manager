use super::*;
use crate::tree::{
    node_icon,
    picker::{self, Node},
};
use crate::{editor::tool_icon, style::*};
use gpui::{
    ClipboardItem, Div, Keystroke, MouseButton, MouseMoveEvent, anchored, deferred, px, rgb,
};
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseMoveEvent, anchored, deferred,
    div, px, rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ProjectRow {
    pub id: u64,
    pub folder: bool,
    pub level: usize,
    pub count: usize,
    pub collapsed: bool,
}

pub(super) fn expand_project_ancestors(
    prefs: &Settings,
    project: Option<u64>,
    collapsed: &mut HashSet<u64>,
) {
    collapsed.retain(|id| prefs.folder(*id).is_some());
    let mut parent = project
        .and_then(|id| prefs.project(id))
        .and_then(|p| p.parent);
    for _ in 0..prefs.folders.len() {
        let Some(id) = parent else {
            break;
        };
        collapsed.remove(&id);
        parent = prefs.folder(id).and_then(|f| f.parent);
    }
}

pub(super) fn project_tree_rows(
    prefs: &Settings,
    collapsed: &HashSet<u64>,
    query: &str,
) -> Vec<ProjectRow> {
    let query = query.trim().to_lowercase();
    let searching = !query.is_empty();
    let folders: HashMap<u64, &crate::model::Folder> =
        prefs.folders.iter().map(|f| (f.id, f)).collect();
    let projects: HashMap<u64, &crate::model::Project> =
        prefs.projects.iter().map(|p| (p.id, p)).collect();
    let normalize_parent = |parent: Option<u64>| parent.filter(|id| folders.contains_key(id));

    let mut children: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
    let mut placed = HashSet::new();
    for &id in &prefs.order {
        if let Some(f) = folders.get(&id) {
            if placed.insert(id) {
                children
                    .entry(normalize_parent(f.parent))
                    .or_default()
                    .push(id);
            }
        } else if let Some(pr) = projects.get(&id)
            && placed.insert(id)
        {
            children
                .entry(normalize_parent(pr.parent))
                .or_default()
                .push(id);
        }
    }
    for f in &prefs.folders {
        if placed.insert(f.id) {
            children
                .entry(normalize_parent(f.parent))
                .or_default()
                .push(f.id);
        }
    }
    for pr in &prefs.projects {
        if placed.insert(pr.id) {
            children
                .entry(normalize_parent(pr.parent))
                .or_default()
                .push(pr.id);
        }
    }

    struct Node {
        id: u64,
        parent: Option<u64>,
        folder: bool,
        level: usize,
        visible: bool,
        matched: bool,
        collapsed: bool,
        count: usize,
    }

    let mut stack: Vec<(u64, Option<u64>, usize, bool, bool)> = children
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|id| (id, None, 0, true, false))
        .collect();
    let mut visited = HashSet::new();
    let mut nodes = Vec::new();
    let mut index_by_id = HashMap::new();

    while let Some((id, parent, level, visible, inherited_match)) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        if let Some(f) = folders.get(&id) {
            let folder_matches =
                inherited_match || (searching && f.name.to_lowercase().contains(&query));
            let is_collapsed = !searching && collapsed.contains(&id);
            let idx = nodes.len();
            index_by_id.insert(id, idx);
            nodes.push(Node {
                id,
                parent,
                folder: true,
                level,
                visible,
                matched: folder_matches,
                collapsed: is_collapsed,
                count: 0,
            });
            if let Some(items) = children.remove(&Some(id)) {
                stack.extend(items.into_iter().rev().map(|child| {
                    (
                        child,
                        Some(id),
                        level + 1,
                        visible && !is_collapsed,
                        folder_matches,
                    )
                }));
            }
        } else if let Some(pr) = projects.get(&id) {
            let tool_label = pr.default_app().map(|t| t.label()).unwrap_or("");
            let tool_cmd = pr.default_app().map(|t| t.command()).unwrap_or("");
            let matched = !searching
                || inherited_match
                || pr.name.to_lowercase().contains(&query)
                || pr.path.display().to_string().to_lowercase().contains(&query)
                || tool_label.to_lowercase().contains(&query)
                || tool_cmd.to_lowercase().contains(&query);
            let idx = nodes.len();
            index_by_id.insert(id, idx);
            nodes.push(Node {
                id,
                parent,
                folder: false,
                level,
                visible,
                matched,
                collapsed: false,
                count: usize::from(matched),
            });
        }
    }

    for i in (0..nodes.len()).rev() {
        let count = nodes[i].count;
        if let Some(parent_id) = nodes[i].parent
            && let Some(&parent_idx) = index_by_id.get(&parent_id)
        {
            nodes[parent_idx].count += count;
        }
    }

    nodes
        .into_iter()
        .filter(|node| {
            if searching {
                if node.folder {
                    node.count > 0
                } else {
                    node.matched
                }
            } else {
                node.visible
            }
        })
        .map(|node| ProjectRow {
            id: node.id,
            folder: node.folder,
            level: node.level,
            count: node.count,
            collapsed: node.collapsed,
        })
        .collect()
}

impl Sessions {
    // 只沿已校验的同根父链向下走，不从子项回溯到父项或兄弟项。
    pub(super) fn archive_order(&self, selected: &[u64]) -> Option<Vec<u64>> {
        let entries: HashMap<_, _> = self.all().map(|e| (e.id, e)).collect();
        let mut children = HashMap::<_, Vec<_>>::new();
        for e in &self.index.related {
            children
                .entry((e.root_id?, e.parent_id.as_deref()?))
                .or_default()
                .push(e.id);
        }
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for &id in selected {
            let mut stack = vec![(id, false)];
            while let Some((id, visited)) = stack.pop() {
                if visited {
                    result.push(id);
                    continue;
                }
                if !seen.insert(id) {
                    continue;
                }
                let entry = entries.get(&id)?;
                if !entry.deletable() {
                    return None;
                }
                stack.push((id, true));
                if entry.tool == Tool::Codex
                    && let Some(native) = entry.native_id.as_deref()
                    && let Some(list) = children.get(&(entry.root_id.unwrap_or(id), native))
                {
                    stack.extend(list.iter().map(|&child| (child, false)));
                }
            }
        }
        Some(result)
    }
}

impl Workspace {
    pub(super) fn history_tool_name(&self, tool: Option<Tool>) -> &'static str {
        match tool {
            Some(Tool::Codex) => "Codex CLI",
            Some(Tool::Claude) => "Claude Code",
            _ => self.t("全部来源", "All sources"),
        }
    }

    pub(super) fn select_history(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.sessions.batch {
            if self.sessions.entry(id).is_none_or(|e| !e.deletable()) {
                return;
            }
            if !self.sessions.checked.remove(&id) {
                self.sessions.checked.insert(id);
            }
            cx.notify();
            return;
        }
        self.sessions.blur_controls();
        self.preedit.clear();
        self.sessions.narrow_detail = true;
        if self.sessions.selected != Some(id) || self.sessions.hits.contains_key(&id) {
            self.preview_session(id, cx);
        }
        cx.notify();
    }

    pub(super) fn select_history_all(&mut self, cx: &mut Context<Self>) {
        let writable: HashSet<_> = self
            .sessions
            .all()
            .filter(|e| e.deletable())
            .map(|e| e.id)
            .collect();
        let all: HashSet<_> = self
            .sessions
            .rows
            .iter()
            .filter_map(sidebar::Row::id)
            .filter(|id| writable.contains(id))
            .collect();
        if all == self.sessions.checked {
            self.sessions.checked.clear()
        } else {
            self.sessions.checked = all;
        }
        cx.notify();
    }

    pub(super) fn end_history_batch(&mut self, cx: &mut Context<Self>) {
        self.sessions.batch = false;
        self.sessions.checked.clear();
        cx.notify();
    }

    pub(super) fn request_archive(&mut self, ids: HashSet<u64>, cx: &mut Context<Self>) {
        if !super::ARCHIVE_AVAILABLE {
            return;
        }
        if self.sessions.progress.is_some() {
            self.show(
                self.t(
                    "请等索引完成后再删除会话",
                    "Wait for indexing before deleting sessions",
                ),
                cx,
            );
            return;
        }
        if ids.is_empty() || self.history_writing() || !self.provider_writable(cx) {
            return;
        }
        let ordered: Vec<_> = self
            .sessions
            .rows
            .iter()
            .filter_map(sidebar::Row::id)
            .filter(|id| ids.contains(id))
            .collect();
        if ordered.len() != ids.len() {
            return;
        }
        if let Some(targets) = self.sessions.archive_order(&ordered) {
            let count = if self.sessions.batch || ordered.len() > 1 {
                ordered.len()
            } else {
                0
            };
            let id = ordered[0];
            let Some(e) = self.sessions.entry(id) else {
                return;
            };
            let name = self.history_title(e).chars().take(100).collect::<String>();
            let body = if count > 0 {
                format!(
                    "{} {count} {}",
                    self.t("将删除所选的", "Delete"),
                    self.t(
                        "条历史会话记录及其明确关联的子代理记录。",
                        "selected sessions and their explicitly linked subagents."
                    )
                )
            } else if e.tool == Tool::Codex {
                format!("{}{name}{}",self.t("将删除原始 Codex 历史会话记录：","Delete the original Codex session: "),
                    self.t("，及其明确关联的子代理记录（如有）。不会删除父会话、兄弟会话或普通分叉。"," and its linked subagents, if any. Parents, siblings and ordinary forks will not be deleted."))
            } else {
                format!(
                    "{}{name}{}",
                    self.t("将删除原始历史会话记录：", "Delete the original session: "),
                    self.t("。", ".")
                )
            };
            #[cfg(target_os = "macos")]
            let body = format!(
                "{body} {}",
                self.t(
                    "原件将移入同卷备份目录，可在历史会话设置中还原。",
                    "Originals move to same-volume backups. Restore them in Session History settings."
                )
            );
            self.ask(
                crate::workspace::Confirm::ArchiveSessions {
                    targets,
                    count,
                    body,
                },
                cx,
            );
        }
    }

    pub(crate) fn confirm_session_archive(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        if !super::ARCHIVE_AVAILABLE {
            return;
        }
        if self.page != Page::Sessions || self.history_writing() || !self.provider_writable(cx) {
            return;
        }
        let by_id: HashMap<_, _> = self.sessions.all().map(|e| (e.id, e)).collect();
        let entries = ids
            .iter()
            .filter_map(|id| by_id.get(id).copied().cloned())
            .collect::<Vec<_>>();
        if !entries.is_empty() && ids.len() == entries.len() {
            self.archive_history(entries, cx);
        }
    }

    pub(super) fn update_note(
        &mut self,
        id: u64,
        update: impl FnOnce(&mut Note),
        cx: &mut Context<Self>,
    ) {
        let note = self.prefs.history_notes.entry(id).or_default();
        update(note);
        if *note == Note::default() {
            self.prefs.history_notes.remove(&id);
        }
        self.save();
        self.rebuild_history_rows();
        self.reveal_history_row(id);
        cx.notify();
    }

    pub(super) fn favorite_session(&mut self, id: u64, cx: &mut Context<Self>) {
        self.update_note(id, |n| n.favorite = !n.favorite, cx);
        if self.sessions.favorites
            && self.sessions.selected == Some(id)
            && !self
                .prefs
                .history_notes
                .get(&id)
                .is_some_and(|n| n.favorite)
        {
            self.sessions.reset_detail();
        }
    }

    pub(super) fn save_history_note(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.sessions.selected else {
            return;
        };
        let alias = self.sessions.alias.query.trim().to_owned();
        let mut tags = Vec::new();
        for word in self
            .sessions
            .tags
            .query
            .split([',', '，'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            if !tags.iter().any(|t| t == word) {
                tags.push(word.to_owned());
            }
        }
        self.sessions.tags = Line::from_text(tags.join(", "));
        self.sessions.alias = Line::from_text(alias.clone());
        self.sessions.field = None;
        self.update_note(
            id,
            |n| {
                n.alias = alias;
                n.tags = tags;
            },
            cx,
        );
        self.show(self.t("已更新会话别名与标签", "Alias and tags updated"), cx);
    }

    pub(super) fn copy_history_id(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(sid) = self.sessions.entry(id).and_then(|e| e.native_id.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_string(sid.clone()));
            self.show(self.t("已复制会话 ID", "Session ID copied"), cx);
        }
    }

    pub(super) fn reveal_history_file(&self, id: u64, cx: &mut Context<Self>) {
        if let Some(item) = self.sessions.entry(id) {
            cx.reveal_path(item.path());
        }
    }

    pub(super) fn history_field(
        &self,
        field: Field,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let s = &self.sessions;
        let line = match field {
            Field::Global => &s.global,
            Field::Local => &s.local,
            Field::Alias => &s.alias,
            Field::Tags => &s.tags,
            Field::Project => &s.filter,
            Field::Resume => &s.resume_query,
        };
        let active = s.field == Some(field);
        let search = matches!(
            field,
            Field::Global | Field::Project | Field::Local | Field::Resume
        );
        let surface = crate::settings::mix(p.panel, p.text, 7);
        let frame = row()
            .flex_1()
            .min_w_0()
            .h(px(31.))
            .id(("history-input", field as usize))
            .rounded(px(10.))
            .bg(rgb(surface))
            .border_1()
            .border_color(rgb(if active { p.accent } else { surface }))
            .cursor_text()
            .when(search, |r| r.child(icon(SEARCH, 13., p.sub).ml(px(10.))))
            .on_click(cx.listener(move |ui, _, w, cx| {
                w.focus(&ui.focus, cx);
                ui.preedit.clear();
                ui.sessions.field = Some(field);
                if field != Field::Project {
                    ui.sessions.picker = None
                }
                cx.notify();
            }));
        let frame = if active {
            frame.child(
                self.line_field(line, hint, p, cx)
                    .border_0()
                    .h(px(28.))
                    .bg(rgb(surface))
                    .rounded(px(10.)),
            )
        } else {
            let empty = line.query.is_empty();
            frame.child(
                text(
                    if empty { hint } else { &line.query },
                    12.,
                    if empty { p.muted } else { p.text },
                )
                .min_w_0()
                .flex_1()
                .px(px(9.))
                .truncate(),
            )
        };
        let frame = frame.when(search && !line.query.is_empty(), |r| {
            r.child(
                p.icon_button(("clear-history-input", field as usize), CROSS)
                    .size(px(22.))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.sessions.field = Some(field);
                        *ui.sessions.field_mut(field) = Line::default();
                        ui.history_edited(field, cx);
                    })),
            )
        });
        row().min_w_0().w_full().h(px(31.)).child(frame)
    }

    fn history_edited(&mut self, field: Field, cx: &mut Context<Self>) {
        match field {
            Field::Global => self.refresh_history_results(cx),
            Field::Local => self.transcript_query(&self.sessions.local.query.clone(), cx),
            Field::Resume => self.sessions.expand_resume_groups(),
            Field::Project => self.sessions.project_scroll.scroll_to_item(0),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn history_insert(&mut self, value: &str, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Sessions {
            return false;
        }
        if self.sessions.reporting {
            return self.usage_report_insert(value, cx);
        }
        if let Some(field) = self.sessions.field
            && !self.agents.history_open()
        {
            self.sessions
                .field_mut(field)
                .insert(value, if field == Field::Alias { 160 } else { 512 });
            self.history_edited(field, cx);
        }
        true
    }

    pub(crate) fn focus_global_history(&mut self, cx: &mut Context<Self>) {
        if self.sessions.resume_choice.is_some() || self.agents.history_open() {
            return;
        }
        self.sessions.usage.return_page = None;
        self.show_session_usage(false, cx);
        self.sessions.narrow_detail = false;
        self.sessions.picker = None;
        self.sessions.field = Some(Field::Global);
        self.sessions.field_mut(Field::Global).all = true;
        cx.notify();
    }

    pub fn sessions_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Sessions {
            return false;
        }
        let name = key.key.as_str();
        let ctrl = key.modifiers.control;
        if self.agents.history_open() {
            return self.agent_history_key(name, cx);
        }
        if self.sessions.resume_choice.is_some() {
            if name == "escape" {
                self.close_resume_choice(cx);
                return true;
            }
            let edited = self
                .sessions
                .field
                .is_some_and(|field| self.history_field_key(field, name, ctrl, cx));
            // 弹窗打开时不触发背后页面的导航和刷新，普通字符仍交给输入法。
            return edited || ctrl || matches!(name, "enter" | "tab" | "up" | "down" | "f5");
        }
        if self.sessions.reporting {
            return self.usage_report_key(key, cx);
        }
        let field = self.sessions.field;
        match name {
            "escape" if self.sessions.picker.is_some() => self.sessions.blur_controls(),
            "escape" if self.sessions.batch => self.end_history_batch(cx),
            "escape"
                if field.is_some_and(|f| matches!(f, Field::Local | Field::Global))
                    && field.is_some_and(|f| !self.sessions.field_mut(f).query.is_empty()) =>
            {
                let field = field.unwrap();
                *self.sessions.field_mut(field) = Line::default();
                self.history_edited(field, cx);
            }
            "escape" if matches!(field, Some(Field::Alias | Field::Tags)) => {
                self.sessions.field = None
            }
            "c" if ctrl && field.is_none() && self.sessions.transcript.has_selection() => {
                self.copy_transcript_selection(cx);
            }
            "escape" if field.is_none() && self.sessions.transcript.has_selection() => {
                self.sessions.transcript.clear_selection();
            }
            "escape" => self.navigate(Page::Desk, cx),
            "f5" => self.refresh_sessions(cx),
            "f" if ctrl => {
                let field = if self.sessions.selected.is_some() && !key.modifiers.shift {
                    Field::Local
                } else {
                    Field::Global
                };
                self.sessions.narrow_detail = field == Field::Local;
                self.sessions.picker = None;
                self.sessions.field = Some(field);
                self.sessions.field_mut(field).all = true;
            }
            "enter" if field == Some(Field::Project) => {
                if let Some(id) = self
                    .history_projects()
                    .iter()
                    .find_map(|row| match row.node {
                        Node::Project(pr) => Some(pr.id),
                        _ => None,
                    })
                {
                    self.sessions.project = Some(id);
                    self.sessions.scoped = true;
                    self.change_history_scope(cx);
                }
            }
            "enter" if field == Some(Field::Local) => {
                self.transcript_jump(!key.modifiers.shift, cx)
            }
            "enter" if matches!(field, Some(Field::Alias | Field::Tags)) => {
                self.save_history_note(cx)
            }
            "enter" if field == Some(Field::Global) => {
                if let Some(id) = self.first_history_row() {
                    self.select_history(id, cx);
                }
            }
            "enter" if self.sessions.linking.is_some() => {
                if let Some(id) = self.sessions.linking
                    && let Some(source) = self.sessions.selected().and_then(Entry::agent_source)
                {
                    self.link_agent_history(id, source, cx);
                }
            }
            "enter" => self.resume_selected(cx),
            "tab" if field.is_some() => {
                self.sessions.field = Some(match field {
                    Some(Field::Alias) => Field::Tags,
                    Some(Field::Tags) => Field::Local,
                    _ => Field::Global,
                });
            }
            "up" | "down" if self.sessions.picker.is_none() => {
                let ids: Vec<_> = self
                    .sessions
                    .rows
                    .iter()
                    .filter_map(sidebar::Row::id)
                    .collect();
                let pos = ids
                    .iter()
                    .position(|id| Some(*id) == self.sessions.selected);
                let next = pos.map_or(0, |i| {
                    if name == "down" {
                        i + 1
                    } else {
                        i.saturating_sub(1)
                    }
                });
                if let Some(&id) = ids.get(next) {
                    self.select_history(id, cx);
                }
            }
            _ => {
                return field.is_some_and(|field| self.history_field_key(field, name, ctrl, cx));
            }
        }
        cx.notify();
        true
    }

    fn history_field_key(
        &mut self,
        field: Field,
        name: &str,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let line = self.sessions.field_mut(field);
        match name {
            "a" if ctrl => line.all = true,
            "v" if ctrl => {
                if let Some(value) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.history_insert(&value, cx);
                }
            }
            "c" | "x" if ctrl => {
                if !line.query.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()));
                    if name == "x" && line.all {
                        *line = Line::default();
                        self.history_edited(field, cx);
                    }
                }
            }
            "backspace" | "delete" | "home" | "end" | "left" | "right" => {
                line.edit(name);
                if matches!(name, "backspace" | "delete") {
                    self.history_edited(field, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn sync_history_project_tree(&mut self) {
        let mut collapsed = self
            .prefs
            .folders
            .iter()
            .filter(|f| f.collapsed)
            .map(|f| f.id)
            .collect();
        expand_project_ancestors(
            &self.prefs,
            self.sessions.project.filter(|_| self.sessions.scoped),
            &mut collapsed,
        );
        self.sessions.project_collapsed = collapsed;
    }

    pub(super) fn pick_history(&mut self, picker: Picker, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.sessions.picker = Some(picker);
        self.sessions.field = (picker == Picker::Project).then_some(Field::Project);
        self.sessions.filter = Default::default();
        if picker == Picker::Project {
            self.sessions.expanded_projects.clear();
            self.sessions.project_scroll = Default::default();
            if let Some(id) = self.sessions.project
                && let Some(pr) = self.prefs.project(id)
            {
                let mut parent = pr.parent;
                while let Some(group) = parent {
                    self.sessions.expanded_projects.insert(group);
                    parent = self.prefs.folder(group).and_then(|f| f.parent);
                }
                if let Some(index) = self
                    .history_projects()
                    .iter()
                    .position(|it| matches!(it.node,Node::Project(p) if p.id==id))
                {
                    self.sessions.project_scroll.scroll_to_item(index + 1);
                }
            }
        }
        cx.notify();
    }

    fn history_projects(&self) -> Vec<picker::Item<'_>> {
        picker::history(
            &self.prefs,
            &self.sessions.filter.query,
            &self.sessions.expanded_projects,
        )
    }

    pub(super) fn history_project_menu(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        use gpui::{Anchor, AnchoredPositionMode, Bounds, div, point, size};
        let option = |id: u64, active: bool| {
            row()
                .id(("history-choice", id))
                .h(px(28.))
                .flex_none()
                .px(px(8.))
                .gap(px(6.))
                .rounded_md()
                .cursor_pointer()
                .when(active, |el| el.bg(rgb(p.active)))
                .hover(move |r| r.bg(rgb(p.hover)))
        };
        let badge = |count: usize| {
            text(count.to_string(), 10., p.sub)
                .px(px(6.))
                .rounded_full()
                .bg(rgb(p.bg))
        };
        let mut list = col()
            .id("history-project-tree")
            .min_h_0()
            .max_h(px(208.))
            .gap(px(2.))
            .overflow_y_scroll()
            .track_scroll(&self.sessions.project_scroll)
            .child(
                option(0, !self.sessions.scoped)
                    .child(node_icon(true, None, None, None, p))
                    .child(
                        text(self.t("全部项目", "All projects"), 12., p.text)
                            .flex_1()
                            .truncate(),
                    )
                    .child(badge(self.prefs.projects.len()))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.sessions.project = None;
                        ui.sessions.scoped = false;
                        ui.change_history_scope(cx);
                    })),
            );
        let rows = self.history_projects();
        let matches = rows
            .iter()
            .filter(|item| item.depth == 0)
            .map(|item| item.count)
            .sum::<usize>();
        let searching = !self.sessions.filter.query.trim().is_empty();
        if rows.is_empty() || searching && matches == 0 {
            let hint = if searching {
                self.t("未找到匹配项目", "No matching projects")
            } else {
                self.t("暂无项目", "No projects")
            };
            list = list.child(text(hint, 12., p.muted).px(px(10.)).py(px(8.)));
        }
        for item in rows {
            let indent = crate::dock::tree_indent(item.depth);
            match item.node {
                Node::Folder(f) => {
                    let id = f.id;
                    let open = searching || self.sessions.expanded_projects.contains(&id);
                    list = list.child(
                        option(id, false)
                            .pl(px(indent))
                            .child(icon(if open { DOWN } else { CHEVRON }, 12., p.sub))
                            .child(node_icon(true, f.color, f.icon.as_deref(), None, p))
                            .child(
                                text(&f.name, 12., p.text)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .min_w_0()
                                    .flex_1()
                                    .truncate(),
                            )
                            .child(badge(item.count))
                            .when(!searching, |el| {
                                el.on_click(cx.listener(move |ui, _, _, cx| {
                                    if !ui.sessions.expanded_projects.insert(id) {
                                        ui.sessions.expanded_projects.remove(&id);
                                    }
                                    cx.notify();
                                }))
                            }),
                    );
                }
                Node::Project(pr) => {
                    let id = pr.id;
                    let active = self.sessions.project == Some(id);
                    list = list.child(
                        option(id, active)
                            .pl(px(indent))
                            .child(node_icon(
                                false,
                                pr.color,
                                pr.icon.as_deref(),
                                pr.default_app(),
                                p,
                            ))
                            .child(text(&pr.name, 12., p.text).min_w_0().flex_1().truncate())
                            .when(active, |r| r.child(icon(CHECK, 14., p.accent)))
                            .tooltip(p.tip(pr.path.display().to_string()))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.sessions.project = (!active).then_some(id);
                                ui.sessions.scoped = !active;
                                ui.change_history_scope(cx);
                            })),
                    );
                }
            }
        }

        if searching && matches > 0 {
            list = list.child(
                text(
                    format!("{} {matches}", self.t("匹配项目", "Matches")),
                    10.,
                    p.muted,
                )
                .px(px(8.))
                .flex_none(),
            );
        }
        let menu = col()
            .id("history-project-menu")
            .occlude()
            .w(px(width))
            .p(px(4.))
            .gap(px(4.))
            .rounded_lg()
            .shadow_lg()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.sessions.blur_controls();
                cx.notify();
            }))
            .child(
                self.history_field(
                    Field::Project,
                    self.t("输入项目名、路径或 CLI", "Project, path or CLI"),
                    p,
                    cx,
                )
                .flex_none(),
            )
            .child(list);
        div().absolute().left_0().top_0().child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .attach(
                        Bounds::new(Default::default(), size(px(width), px(36.))),
                        Anchor::BottomLeft,
                    )
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(1),
        )
    }

    pub(super) fn history_popup(
        &self,
        p: Theme,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (picker, at) = self.sessions.picker?;
        let mut menu = col()
            .id("history-popup")
            .occlude()
            .w(px(204.))
            .max_h((height - px(70.)).min(px(if picker == Picker::Tool { 476. } else { 380. })))
            .overflow_y_scroll()
            .p(px(6.))
            .gap(px(3.))
            .rounded_lg()
            .shadow_lg()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.sessions.blur_controls();
                cx.notify();
            }));
        let option = |id: u64, active: bool| {
            row()
                .id(("history-choice", id))
                .h(px(32.))
                .flex_none()
                .px(px(10.))
                .gap(px(8.))
                .rounded_md()
                .cursor_pointer()
                .when(active, |el| el.bg(rgb(p.active)))
                .hover(move |d| d.bg(rgb(p.hover)))
        };
        match picker {
            Picker::Tool => {
                for (i, tool) in [None, Some(Tool::Codex), Some(Tool::Claude)]
                    .into_iter()
                    .enumerate()
                {
                    menu = menu.child(
                        option(
                            i as u64,
                            tool == self.sessions.tool && self.sessions.adapter.is_none(),
                        )
                        .when_some(tool, |el, t| el.child(tool_icon(t, p)))
                        .child(text(self.history_tool_name(tool), 13., p.text))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.tool = tool;
                            ui.sessions.adapter = None;
                            ui.change_history_scope(cx);
                        })),
                    );
                }
                if self.sessions.linking.is_none() {
                    for (i, kind) in adapters::Kind::ALL.into_iter().enumerate() {
                        menu = menu.child(
                            option(i as u64 + 3, self.sessions.adapter == Some(kind))
                                .child(kind.icon(p))
                                .child(text(kind.label(), 13., p.text))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.sessions.tool = None;
                                    ui.sessions.adapter = Some(kind);
                                    ui.change_history_scope(cx);
                                })),
                        );
                    }
                }
            }
            Picker::Project => return None,
            Picker::Menu(id) => {
                let e = self.sessions.entry(id)?;
                let star = self
                    .prefs
                    .history_notes
                    .get(&id)
                    .is_some_and(|n| n.favorite);
                for (i, label, glyph) in [
                    (0, self.t("查看会话", "Open session"), HISTORY),
                    (7, self.t("继续对话", "Resume"), TERMINAL),
                    (
                        1,
                        if star {
                            self.t("取消收藏", "Unfavorite")
                        } else {
                            self.t("收藏", "Favorite")
                        },
                        FAVORITE,
                    ),
                    (2, self.t("复制会话 ID", "Copy session ID"), COPY),
                    (
                        3,
                        self.t(
                            "打开所在文件夹",
                            if cfg!(target_os = "macos") {
                                "Show in Finder"
                            } else {
                                "Show in Explorer"
                            },
                        ),
                        FOLDER,
                    ),
                    (5, self.t("生成智能标题", "Generate title"), REFRESH),
                    (6, self.t("清除智能标题", "Clear generated title"), CROSS),
                    (4, self.t("删除会话", "Delete session"), TRASH),
                ] {
                    if i == 4 && !super::ARCHIVE_AVAILABLE
                        || i == 2 && e.native_id.is_none()
                        || i >= 4 && e.adapter.is_some()
                        || i == 7 && (!e.can_resume() || self.sessions.linking.is_some())
                        || i == 6
                            && !self
                                .prefs
                                .history_notes
                                .get(&id)
                                .is_some_and(|n| !n.generated.title.is_empty())
                    {
                        continue;
                    }
                    menu = menu.child(
                        option(i, false)
                            .child(icon(glyph, 14., p.sub))
                            .child(text(label, 13., p.text))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.sessions.picker = None;
                                match i {
                                    0 => ui.select_history(id, cx),
                                    1 => ui.favorite_session(id, cx),
                                    2 => ui.copy_history_id(id, cx),
                                    3 => ui.reveal_history_file(id, cx),
                                    5 => ui.generate_title(id, false, cx),
                                    6 => ui.clear_title(id, cx),
                                    7 => ui.resume_history(id, cx),
                                    _ => ui.request_archive(HashSet::from([id]), cx),
                                }
                                cx.notify();
                            })),
                    );
                }
            }));
        let star = self
            .prefs
            .history_notes
            .get(&id)
            .is_some_and(|n| n.favorite);
        for (i, label, glyph) in [
            (0, self.t("查看会话", "Open session"), HISTORY),
            (
                1,
                if star {
                    self.t("取消收藏", "Unfavorite")
                } else {
                    self.t("收藏", "Favorite")
                },
                FAVORITE,
            ),
            (2, self.t("复制会话 ID", "Copy session ID"), COPY),
            (
                3,
                self.t(
                    "打开所在文件夹",
                    if cfg!(target_os = "macos") {
                        "Show in Finder"
                    } else {
                        "Show in Explorer"
                    },
                ),
                FOLDER,
            ),
            (5, self.t("生成智能标题", "Generate title"), REFRESH),
            (6, self.t("清除智能标题", "Clear generated title"), CROSS),
            (4, self.t("删除会话", "Delete session"), TRASH),
        ] {
            if i == 4 && !super::ARCHIVE_AVAILABLE
                || i == 2 && e.native_id.is_none()
                || i >= 4 && !e.deletable()
                || i == 6
                    && !self
                        .prefs
                        .history_notes
                        .get(&id)
                        .is_some_and(|n| !n.generated.title.is_empty())
            {
                continue;
            }
            menu = menu.child(
                Self::history_menu_row(i, false, p)
                    .child(icon(glyph, 14., p.sub))
                    .child(text(label, 13., p.text))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.sessions.picker = None;
                        match i {
                            0 => ui.select_history(id, cx),
                            1 => ui.favorite_session(id, cx),
                            2 => ui.copy_history_id(id, cx),
                            3 => ui.reveal_history_file(id, cx),
                            5 => ui.generate_title(id, false, cx),
                            6 => ui.clear_title(id, cx),
                            _ => ui.request_archive(HashSet::from([id]), cx),
                        }
                        cx.notify();
                    })),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(9.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(crate) fn resize_sessions(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((x, width)) = self.sessions.resize else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_sessions_resize(cx);
            return;
        }
        self.prefs.history_width = (width + f32::from(e.position.x) - x)
            .round()
            .clamp(240., 540.) as u16;
        cx.notify();
    }
    pub(crate) fn finish_sessions_resize(&mut self, cx: &mut Context<Self>) {
        if self.sessions.resize.take().is_some() {
            self.save();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Folder, Project};
    use std::path::PathBuf;

    #[test]
    fn project_tree_preserves_order_nesting_and_counts() {
        let mut prefs = Settings::default();
        let root_a = prefs.create_folder("前端".into(), None).unwrap();
        let sub_a = prefs.create_folder("管理端".into(), Some(root_a)).unwrap();
        let empty = prefs.create_folder("空目录".into(), None).unwrap();
        let root_b = prefs.create_folder("后端".into(), None).unwrap();
        let p_root = prefs.select(PathBuf::from(r"F:\work\root-app"));
        let p_sub = prefs.select(PathBuf::from(r"F:\work\fe\admin"));
        let p_a = prefs.select(PathBuf::from(r"F:\work\fe\portal"));
        let p_b = prefs.select(PathBuf::from(r"F:\work\be\api"));
        prefs.move_node(p_sub, Some(sub_a), None).unwrap();
        prefs.move_node(p_a, Some(root_a), Some(sub_a)).unwrap();
        prefs.move_node(p_b, Some(root_b), None).unwrap();

        let rows = project_tree_rows(&prefs, &HashSet::new(), "");
        assert_eq!(
            rows,
            vec![
                ProjectRow {
                    id: root_a,
                    folder: true,
                    level: 0,
                    count: 2,
                    collapsed: false,
                },
                ProjectRow {
                    id: p_a,
                    folder: false,
                    level: 1,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: sub_a,
                    folder: true,
                    level: 1,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: p_sub,
                    folder: false,
                    level: 2,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: empty,
                    folder: true,
                    level: 0,
                    count: 0,
                    collapsed: false,
                },
                ProjectRow {
                    id: root_b,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: p_b,
                    folder: false,
                    level: 1,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: p_root,
                    folder: false,
                    level: 0,
                    count: 1,
                    collapsed: false,
                },
            ]
        );
    }

    #[test]
    fn collapse_and_expand_ancestors_handle_nested_selection_and_stale_ids() {
        let mut prefs = Settings::default();
        let root = prefs.create_folder("工作区".into(), None).unwrap();
        let nested = prefs.create_folder("子目录".into(), Some(root)).unwrap();
        let sibling = prefs.create_folder("其他".into(), None).unwrap();
        let project = prefs.select(PathBuf::from(r"F:\work\nested"));
        let other = prefs.select(PathBuf::from(r"F:\work\other"));
        prefs.move_node(project, Some(nested), None).unwrap();
        prefs.move_node(other, Some(sibling), None).unwrap();

        let mut collapsed = HashSet::from([root, nested, sibling, 99999]);
        let hidden = project_tree_rows(&prefs, &collapsed, "");
        assert_eq!(
            hidden,
            vec![
                ProjectRow {
                    id: root,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: true,
                },
                ProjectRow {
                    id: sibling,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: true,
                },
            ]
        );

        expand_project_ancestors(&prefs, Some(project), &mut collapsed);
        assert!(!collapsed.contains(&root));
        assert!(!collapsed.contains(&nested));
        assert!(collapsed.contains(&sibling));
        assert!(!collapsed.contains(&99999));

        let revealed = project_tree_rows(&prefs, &collapsed, "");
        assert_eq!(
            revealed,
            vec![
                ProjectRow {
                    id: root,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: nested,
                    folder: true,
                    level: 1,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: project,
                    folder: false,
                    level: 2,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: sibling,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: true,
                },
            ]
        );
    }

    #[test]
    fn search_filters_by_name_path_cli_and_folder_while_auto_expanding() {
        let mut prefs = Settings::default();
        let fe = prefs.create_folder("前端".into(), None).unwrap();
        let sub = prefs.create_folder("子包".into(), Some(fe)).unwrap();
        let be = prefs.create_folder("后端".into(), None).unwrap();
        let empty = prefs.create_folder("空前端".into(), None).unwrap();
        let p_fe = prefs.select(PathBuf::from(r"F:\code\web-app"));
        let p_sub = prefs.select(PathBuf::from(r"F:\code\sub-ui"));
        let p_be = prefs.select(PathBuf::from(r"F:\code\rust-api"));
        prefs.move_node(p_fe, Some(fe), Some(sub)).unwrap();
        prefs.move_node(p_sub, Some(sub), None).unwrap();
        prefs.move_node(p_be, Some(be), None).unwrap();
        prefs.project_mut(p_fe).unwrap().tool = Some(Tool::Claude);
        prefs.project_mut(p_sub).unwrap().tool = Some(Tool::Codex);
        prefs.project_mut(p_be).unwrap().tool = Some(Tool::Codex);

        let collapsed = HashSet::from([fe, sub, be, empty]);

        // 按项目名搜索，命中Collapsed祖先自动展开且只计命中项数量
        let by_name = project_tree_rows(&prefs, &collapsed, "sub-ui");
        assert_eq!(
            by_name,
            vec![
                ProjectRow {
                    id: fe,
                    folder: true,
                    level: 0,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: sub,
                    folder: true,
                    level: 1,
                    count: 1,
                    collapsed: false,
                },
                ProjectRow {
                    id: p_sub,
                    folder: false,
                    level: 2,
                    count: 1,
                    collapsed: false,
                },
            ]
        );

        // 按路径搜索
        let by_path = project_tree_rows(&prefs, &collapsed, "rust-api");
        assert_eq!(
            by_path.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![be, p_be]
        );

        // 按 CLI 搜索
        let by_cli = project_tree_rows(&prefs, &collapsed, "codex");
        assert_eq!(
            by_cli.iter().map(|r| (r.id, r.count)).collect::<Vec<_>>(),
            vec![(fe, 1), (sub, 1), (p_sub, 1), (be, 1), (p_be, 1)]
        );

        // 按祖先目录名搜索，自动展开整棵子树，不含空目录
        let by_folder = project_tree_rows(&prefs, &collapsed, "前端");
        assert_eq!(
            by_folder.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![fe, p_fe, sub, p_sub]
        );

        // 无匹配
        assert!(project_tree_rows(&prefs, &collapsed, "nonexistent-xyz").is_empty());
    }

    #[test]
    fn corrupt_cycles_and_dangling_parents_do_not_hang() {
        let mut prefs = Settings::default();
        prefs.folders = vec![
            Folder {
                id: 1,
                name: "A".into(),
                parent: Some(2),
                collapsed: false,
                icon: None,
                color: None,
            },
            Folder {
                id: 2,
                name: "B".into(),
                parent: Some(1),
                collapsed: false,
                icon: None,
                color: None,
            },
        ];
        prefs.projects = vec![
            Project {
                id: 3,
                name: "InCycle".into(),
                path: PathBuf::from(r"F:\cycle"),
                parent: Some(1),
                icon: None,
                color: None,
                pinned: false,
                tool: Some(Tool::Claude),
                shell: None,
                ssh: None,
                proxy: Default::default(),
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                codex: None,
                claude: None,
            },
            Project {
                id: 4,
                name: "Dangling".into(),
                path: PathBuf::from(r"F:\dangling"),
                parent: Some(999),
                icon: None,
                color: None,
                pinned: false,
                tool: Some(Tool::Codex),
                shell: None,
                ssh: None,
                proxy: Default::default(),
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                codex: None,
                claude: None,
            },
        ];
        prefs.order = vec![1, 2, 3, 4];

        let mut collapsed = HashSet::from([1, 2]);
        expand_project_ancestors(&prefs, Some(3), &mut collapsed);
        assert!(collapsed.is_empty());

        let rows = project_tree_rows(&prefs, &collapsed, "");
        assert_eq!(
            rows,
            vec![ProjectRow {
                id: 4,
                folder: false,
                level: 0,
                count: 1,
                collapsed: false,
            }]
        );
    }
}
