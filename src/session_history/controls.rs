use super::*;
use crate::tree::{
    node_icon,
    picker::{self, Node},
};
use crate::{editor::tool_icon, style::*};
use gpui::{
    ClipboardItem, Div, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    anchored, deferred, px, rgb,
};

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
                if !entry
                    .adapter
                    .is_none_or(|kind| kind == adapters::Kind::Antigravity)
                {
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
            if self.sessions.entry(id).is_none_or(|e| {
                !e.adapter
                    .is_none_or(|kind| kind == adapters::Kind::Antigravity)
            }) {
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
            .filter(|e| {
                e.adapter
                    .is_none_or(|kind| kind == adapters::Kind::Antigravity)
            })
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                    w.focus(&ui.focus, cx);
                    if !active {
                        ui.preedit.clear();
                        ui.sessions.field_mut(field).press(e.position);
                    }
                    ui.sessions.field = Some(field);
                    if field != Field::Project {
                        ui.sessions.picker = None
                    }
                    cx.notify();
                }),
            );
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
        self.sessions.field_mut(Field::Global).select_all();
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
                self.sessions.field_mut(field).select_all();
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
            // 输入框有选区时复制其中内容，否则以正文里可见的选区为准。
            "c" if ctrl
                && !key.modifiers.alt
                && !field.is_some_and(|f| {
                    let line = self.sessions.field_mut(f);
                    line.selected()
                })
                && self.copy_transcript_selection(cx) => {}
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
            "a" if ctrl => line.select_all(),
            "v" if ctrl => {
                if let Some(value) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.history_insert(&value, cx);
                }
            }
            "c" | "x" if ctrl => {
                if !line.query.is_empty() {
                    let copied = if line.selected() {
                        line.selected_text()
                    } else {
                        &line.query
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.to_owned()));
                    if name == "x" && line.selected() {
                        line.edit("delete");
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

    pub(super) fn pick_history(
        &mut self,
        picker: Picker,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.preedit.clear();
        self.sessions.picker = Some((picker, at));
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
                        || i >= 4
                            && i != 7
                            && e.adapter
                                .is_some_and(|kind| kind != adapters::Kind::Antigravity)
                        || i == 7 && (!e.resume_supported() || self.sessions.linking.is_some())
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
            }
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
