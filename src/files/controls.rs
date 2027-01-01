use super::*;
use crate::{
    find::Line,
    model::Panel,
    style::{CROSS, SEARCH},
    workspace::Page,
};
use gpui::{Keystroke, ScrollStrategy, div};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) const NEW_FOLDER: &str = "FolderPlus";

pub(super) struct FileEdit {
    pub(super) action: Action,
    root: PathBuf,
    line: Line,
    pub(super) error: Option<Issue>,
    cancel: Arc<AtomicBool>,
    index: Option<Listing>,
    matches: Vec<usize>,
    highlighted: usize,
    scroll: UniformListScrollHandle,
}

impl Drop for FileEdit {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FileEdit {
    pub(super) fn indexing(&self) -> bool {
        matches!(self.action, Action::Search) && self.index.is_none() && self.error.is_none()
    }

    pub(super) fn search_cancel(&self) -> Option<Arc<AtomicBool>> {
        (matches!(self.action, Action::Search) && self.index.is_some()).then(|| self.cancel.clone())
    }

    pub(super) fn update_search(&mut self, index: Listing) {
        if self
            .index
            .as_ref()
            .is_some_and(|old| old.entries == index.entries && old.limited == index.limited)
        {
            return;
        }
        let path = self.result(self.highlighted).map(|e| e.relative.clone());
        self.index = Some(index);
        self.refresh();
        if let Some(path) = path
            && let Some(i) = (0..self.matches.len())
                .find(|&i| self.result(i).is_some_and(|e| e.relative == path))
        {
            self.highlighted = i;
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    fn refresh(&mut self) {
        if self.index.is_none()
            && matches!(self.action, Action::Search)
            && self.error != Some(Issue::InvalidName)
        {
            return;
        }
        self.error = None;
        if let Some(index) = &self.index {
            let query = self.line.query.trim().replace('\\', "/").to_lowercase();
            self.matches = index
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| operations::matches(e, &query).then_some(i))
                .collect();
            self.highlighted = 0;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn result(&self, at: usize) -> Option<&Entry> {
        self.index.as_ref()?.entries.get(*self.matches.get(at)?)
    }
}

impl Files {
    pub(crate) fn editing(&self) -> bool {
        self.focused || self.typing
    }

    pub(crate) fn blur(&mut self) {
        self.focused = false;
        self.typing = false;
        self.loading_document = false;
        self.open_serial += 1;
        self.editor = None;
    }

    pub(crate) fn naming(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| !matches!(e.action, Action::Search))
    }

    fn parent_dir(&self) -> PathBuf {
        let Some(path) = &self.selected else {
            return PathBuf::new();
        };
        if self.tree.iter().any(|e| e.folder && &e.relative == path) {
            path.clone()
        } else {
            path.parent().unwrap_or(Path::new("")).to_owned()
        }
    }
}

impl Workspace {
    pub(crate) fn in_files(&self) -> bool {
        self.page == Page::Desk
            && (self.sidebar_files_visible()
                || (!self.prefs.workspace_layout.panel_hidden
                    && self.prefs.panel == Some(Panel::Files)))
            && self
                .work_scope()
                .is_some_and(|(project, root)| self.files.owns(project, &root))
    }

    pub(super) fn file_job(&mut self, relative: PathBuf) -> Option<Request> {
        let (project, root) = self.work_scope()?;
        self.files.serial += 1;
        Some(Request {
            serial: self.files.serial,
            root,
            project,
            relative,
        })
    }

    pub(super) fn begin_file_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Action::Rename(path) = &action
            && self.file_in_use(path)
        {
            self.show(Issue::Unsaved.message(self), cx);
            return;
        }
        if !self.in_files() || self.files.writing || self.files.pending.is_some() {
            return;
        }
        if !matches!(action, Action::Search) && !self.files_writable() {
            let issue = self.files_gate().unwrap_or(Issue::ReadOnly);
            self.show(issue.message(self), cx);
            return;
        }
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        let search = matches!(action, Action::Search);
        self.files.marked.clear();
        let line = match &action {
            Action::Rename(path) => {
                let Some(index) = self.files.tree.iter().position(|e| e.relative == *path) else {
                    return;
                };
                self.files
                    .tree_scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
                self.files.selected = Some(path.clone());
                Line::from_text(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                )
            }
            _ => Line::default(),
        };
        let cancel = Arc::<AtomicBool>::default();
        self.reset_input();
        self.files.error = None;
        self.files.focused = true;
        self.files.editor = Some(FileEdit {
            root: job.root.clone(),
            action,
            line,
            cancel: cancel.clone(),
            error: None,
            index: None,
            matches: Vec::new(),
            highlighted: 0,
            scroll: Default::default(),
        });
        if search {
            let task = cx.background_spawn(async move {
                let listing = operations::search_index(&job.root, &cancel);
                (job, listing)
            });
            cx.spawn(async move |this, cx| {
                let (job, result) = task.await;
                let _ = this.update(cx, |ui, cx| {
                    if !ui.in_files() || !job.matches(ui.files.serial, ui.work_scope()) {
                        return;
                    }
                    let Some(edit) = &mut ui.files.editor else {
                        return;
                    };
                    match result {
                        Ok(index) => {
                            edit.index = Some(index);
                            edit.refresh();
                        }
                        Err(issue) => edit.error = Some(issue),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn files_insert(&mut self, text: &str) -> bool {
        if self.files.loading_document {
            return true;
        }
        if self.file_pane_visible() && self.files.typing {
            self.insert_file_text(text);
            return true;
        }
        if !self.in_files() || !self.files.focused {
            return false;
        }
        if self.files.writing {
            return true;
        }
        let Some(edit) = &mut self.files.editor else {
            return true;
        };
        let retained = edit.line.retained(|text| text.encode_utf16().count());
        if text.chars().any(char::is_control) || retained + text.encode_utf16().count() > 255 {
            edit.error = Some(Issue::InvalidName);
        } else {
            edit.line.insert(text, 255);
            edit.refresh();
        }
        true
    }

    fn finish_file_edit(&mut self, cx: &mut Context<Self>) {
        if !self.in_files() || self.files.writing || !self.preedit.is_empty() {
            return;
        }
        let Some(edit) = &self.files.editor else {
            return;
        };
        if self.work_scope().is_none_or(|(_, root)| root != edit.root) {
            return;
        }
        let action = edit.action.clone();
        let name = edit.line.query.trim().to_owned();
        if name.is_empty() && matches!(action, Action::File(_) | Action::Folder(_)) {
            return;
        }
        if let Action::Rename(path) = &action
            && (name.is_empty() || path.file_name().is_some_and(|old| old == name.as_str()))
        {
            self.cancel_file_input(cx);
            return;
        }
        let selection = if matches!(action, Action::Search) {
            let Some(entry) = edit.result(edit.highlighted) else {
                return;
            };
            let relative = entry.relative.clone();
            if !entry.folder {
                self.open_document(relative, cx);
                return;
            }
            Some(relative)
        } else {
            None
        };
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        let created_file = matches!(action, Action::File(_));
        let renamed = match &action {
            Action::Rename(old) => Some(old.clone()),
            _ => None,
        };
        self.files.writing = true;
        let expanded = self.files.expanded_rows();
        let task = cx.background_spawn(async move {
            let folder = selection.is_some();
            let result = match selection {
                Some(path) => Ok(path),
                None => operations::change(&job.root, &action, &name),
            }
            .map(|path| {
                let tree = sync::reveal(&job.root, &path, expanded);
                (path, tree)
            });
            (job, folder, result, action, name)
        });
        cx.spawn(async move |this, cx| {
            let (job, folder, result, action, name) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !job.matches(ui.files.serial, ui.work_scope()) {
                    return;
                }
                ui.files.writing = false;
                if let (Some(from), Ok((to, _))) = (renamed, &result) {
                    ui.files.follow_rename(&job.root, &from, to);
                }
                if !ui.in_files() || (folder && !ui.files.focused) {
                    return;
                }
                match result {
                    // 远程不提供替换，同名时直接提示。
                    Err(Issue::Conflict) if ui.files.editor.is_some() && !is_remote(&job.root) => {
                        ui.change_conflict(action, name, cx)
                    }
                    Err(issue) => {
                        if let Some(edit) = &mut ui.files.editor {
                            edit.error = Some(issue);
                        } else {
                            ui.show(issue.message(ui), cx);
                        }
                    }
                    Ok((path, tree)) => {
                        ui.files.editor = None;
                        if !folder {
                            ui.refresh_local_git(cx);
                        }
                        if let Ok(listing) = tree
                            && let Some(index) =
                                listing.entries.iter().position(|e| e.relative == path)
                        {
                            ui.files.tree = listing.entries;
                            ui.files.selected = Some(path.clone());
                            ui.files
                                .tree_scroll
                                .scroll_to_item(index, ScrollStrategy::Nearest);
                            if folder && !ui.files.tree[index].expanded {
                                ui.choose_entry(&path, cx);
                            } else if created_file {
                                ui.open_document(path, cx);
                            } else {
                                ui.show(ui.t("已更新项目文件", "Project files updated"), cx);
                            }
                        } else {
                            ui.load_files(cx);
                            ui.show(
                                if folder {
                                    ui.t("路径已变更，请刷新", "Path changed. Refresh the tree.")
                                } else {
                                    ui.t(
                                        "更改已完成，正在重新加载文件树",
                                        "Change saved. Reloading files.",
                                    )
                                },
                                cx,
                            );
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn files_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.files.loading_document {
            return true;
        }
        if self.file_pane_visible() && self.files.typing {
            return self.file_text_key(key, cx);
        }
        if !self.in_files() {
            return false;
        }
        let name = key.key.as_str();
        let m = key.modifiers;
        if !self.files.focused {
            if m.alt && !m.control && !m.shift && name == "f" {
                self.begin_file_action(Action::Search, cx);
                return true;
            }
            return false;
        }
        if self.files.writing {
            return true;
        }
        if name == "escape" {
            self.preedit.clear();
            if self.files.editor.is_none() {
                self.files.marked.clear();
                self.files.selected = None;
            }
            self.cancel_file_input(cx);
            return true;
        }
        if let Some(edit) = &mut self.files.editor {
            match name {
                "enter" => self.finish_file_edit(cx),
                "a" if m.control => edit.line.select_all(),
                "c" if m.control && edit.line.selected() => cx.write_to_clipboard(
                    ClipboardItem::new_string(edit.line.selected_text().to_owned()),
                ),
                "v" if m.control => self.paste(cx),
                "up" | "down" if matches!(edit.action, Action::Search) => {
                    let index = if name == "up" {
                        edit.highlighted.saturating_sub(1)
                    } else {
                        (edit.highlighted + 1).min(edit.matches.len().saturating_sub(1))
                    };
                    edit.highlighted = index;
                    edit.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                }
                "home" | "end" | "left" | "right" | "backspace" | "delete" => {
                    edit.line.edit(name);
                    if matches!(name, "backspace" | "delete") {
                        edit.refresh();
                    }
                }
                _ => return m.control || m.alt || name == "tab",
            }
        } else {
            match name {
                // Option+N can begin composition on Mac. Cmd+N is available
                // while the file tree owns focus and no input is active.
                "n" if m.alt || (cfg!(target_os = "macos") && m.control) => {
                    let path = self.files.parent_dir();
                    self.begin_file_action(
                        if m.shift {
                            Action::Folder(path)
                        } else {
                            Action::File(path)
                        },
                        cx,
                    );
                }
                "f" if m.alt || (m.control && !m.shift) => {
                    self.begin_file_action(Action::Search, cx)
                }
                "f2" if self.files.marked.len() <= 1
                    && let Some(path) = self.files.selected.clone() =>
                {
                    self.begin_file_action(Action::Rename(path), cx)
                }
                _ if self.tree_command_key(key, cx) => {}
                "enter" if let Some(path) = self.files.selected.clone() => {
                    self.choose_entry(&path, cx)
                }
                "up" | "down" | "home" | "end" if !self.files.tree.is_empty() => {
                    let old =
                        self.files.tree.iter().position(|entry| {
                            self.files.selected.as_ref() == Some(&entry.relative)
                        });
                    let last = self.files.tree.len() - 1;
                    let index = match name {
                        "home" => 0,
                        "end" => last,
                        "up" => old.unwrap_or_default().saturating_sub(1),
                        _ => old.map_or(0, |i| (i + 1).min(last)),
                    };
                    self.files.marked.clear();
                    self.files.selected = Some(self.files.tree[index].relative.clone());
                    self.files
                        .tree_scroll
                        .scroll_to_item(index, ScrollStrategy::Nearest);
                }
                _ => return !(m.control && m.shift),
            }
        }
        cx.notify();
        true
    }

    fn cancel_file_input(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.files.editor = None;
        self.files.focused = true;
        cx.notify();
    }

    pub(super) fn file_search_button(&self, p: Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let open = self
            .files
            .editor
            .as_ref()
            .is_some_and(|e| matches!(e.action, Action::Search));
        p.icon_button("file-search", if open { "EyeOff" } else { SEARCH })
            .size(px(24.))
            .tooltip(p.tip(if open {
                self.t("隐藏搜索", "Hide search")
            } else {
                self.t("搜索文件", "Search files")
            }))
            .on_click(cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                if open {
                    ui.cancel_file_input(cx);
                } else {
                    ui.begin_file_action(Action::Search, cx);
                }
            }))
    }

    pub(super) fn file_search(&self, edit: &FileEdit, p: Theme, cx: &Context<Self>) -> Div {
        col()
            .px(px(8.))
            .py(px(6.))
            .flex_none()
            .child(row().child(self.line_field(
                &edit.line,
                self.t("搜索文件", "Search files"),
                p,
                cx,
            )))
            .when_some(edit.error, |el, e| {
                el.child(text(e.message(self), 12., p.red))
            })
    }

    pub(super) fn inline_rename(&self, path: &Path, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let edit = self.files.editor.as_ref()?;
        if !matches!(&edit.action, Action::Rename(target) if target == path) {
            return None;
        }
        Some(
            row().flex_1().min_w_0().child(
                self.line_field(&edit.line, "", p, cx)
                    .h(px(24.))
                    .px(px(5.))
                    .rounded_sm()
                    .border_1()
                    .when(edit.error.is_some(), |el| el.border_color(rgb(p.red)))
                    .id("file-inline-rename")
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        if ui
                            .files
                            .editor
                            .as_ref()
                            .is_some_and(|e| matches!(e.action, Action::Rename(_)))
                        {
                            ui.finish_file_edit(cx);
                        }
                    })),
            ),
        )
    }

    pub(crate) fn file_creation_dialog(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if !self.in_files() {
            return None;
        }
        let edit = self.files.editor.as_ref()?;
        let (title, parent) = match &edit.action {
            Action::File(dir) => (self.t("新建文件", "New file"), dir),
            Action::Folder(dir) => (self.t("新建文件夹", "New folder"), dir),
            _ => return None,
        };
        let label = if parent.as_os_str().is_empty() {
            self.t("项目根目录", "Project root").to_owned()
        } else {
            parent.display().to_string()
        };
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000088))
                .child(
                    col()
                        .w(px(400.))
                        .rounded_xl()
                        .shadow_lg()
                        .p(px(16.))
                        .gap(px(12.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .child(
                            row()
                                .child(
                                    text(title, 14., p.text)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex_1(),
                                )
                                .child(p.icon_button("file-input-close", CROSS).on_click(
                                    cx.listener(|ui, _, _, cx| {
                                        if !ui.files.writing {
                                            ui.cancel_file_input(cx);
                                        }
                                    }),
                                )),
                        )
                        .child(text(label, 12., p.sub).truncate())
                        .child(row().child(self.line_field(&edit.line, title, p, cx)))
                        .when_some(edit.error, |el, e| {
                            el.child(text(e.message(self), 12., p.red))
                        })
                        .child(
                            row()
                                .justify_end()
                                .gap(px(8.))
                                .child(p.button("file-cancel", self.t("取消", "Cancel")).when(
                                    !self.files.writing,
                                    |b| {
                                        b.on_click(
                                            cx.listener(|ui, _, _, cx| ui.cancel_file_input(cx)),
                                        )
                                    },
                                ))
                                .child(
                                    p.primary("file-apply")
                                        .child(self.t("确认", "Confirm"))
                                        .when(
                                            self.files.writing || edit.line.query.trim().is_empty(),
                                            |b| b.opacity(0.45).cursor_default(),
                                        )
                                        .when(
                                            !self.files.writing
                                                && !edit.line.query.trim().is_empty(),
                                            |b| {
                                                b.on_click(cx.listener(|ui, _, _, cx| {
                                                    ui.finish_file_edit(cx)
                                                }))
                                            },
                                        ),
                                ),
                        ),
                ),
        )
    }

    pub(super) fn file_results(&self, edit: &FileEdit, p: Theme, cx: &Context<Self>) -> Div {
        let Some(index) = &edit.index else {
            return if edit.error.is_some() {
                div()
            } else {
                text(self.t("正在索引…", "Indexing…"), 12., p.muted).p(px(12.))
            };
        };
        let count = edit.matches.len();
        let summary = if count == 0 {
            self.t("没有匹配项", "No results").to_owned()
        } else {
            format!("{} {}", count, self.t("个匹配项", "matches"))
        };
        let label = if index.limited {
            self.t("部分结果 · ", "Partial · ")
        } else {
            ""
        };
        col()
            .flex_1()
            .min_h_0()
            .child(
                text(format!("{label}{summary}"), 12., p.muted)
                    .px(px(12.))
                    .pb(px(6.))
                    .flex_none(),
            )
            .when(count > 0, |el| {
                el.child(
                    uniform_list(
                        "file-search-results",
                        count,
                        cx.processor(move |ui, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    let edit = ui.files.editor.as_ref()?;
                                    let entry = edit.result(i)?;
                                    let path = entry.relative.clone();
                                    let context = path.clone();
                                    let folder = entry.folder;
                                    let dim = ui.dim_entry(entry);
                                    let label = path.display().to_string();
                                    let item = row()
                                        .id(format!("result:{label}"))
                                        .h(px(42.))
                                        .gap(px(8.))
                                        .px(px(11.))
                                        .cursor_pointer()
                                        .when(edit.highlighted == i, |el| el.bg(rgb(p.active)))
                                        .when(dim, |el| {
                                            el.opacity(if edit.highlighted == i {
                                                0.75
                                            } else {
                                                0.45
                                            })
                                        })
                                        .on_mouse_down(
                                            gpui::MouseButton::Right,
                                            cx.listener(
                                                move |ui, e: &gpui::MouseDownEvent, w, cx| {
                                                    cx.stop_propagation();
                                                    w.focus(&ui.focus, cx);
                                                    ui.open_file_menu(
                                                        Some(context.clone()),
                                                        folder,
                                                        e.position,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        )
                                        .hover(move |s| {
                                            s.bg(rgb(p.hover)).opacity(if dim { 0.75 } else { 1. })
                                        })
                                        .child(icons::entry_icon(entry))
                                        .child(
                                            col()
                                                .flex_1()
                                                .min_w_0()
                                                .child(text(&entry.name, 13., p.text).truncate())
                                                .child(text(&label, 11., p.muted).truncate()),
                                        )
                                        .tooltip(p.tip(label))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if let Some(editor) = &mut ui.files.editor
                                                && editor
                                                    .result(i)
                                                    .is_some_and(|row| row.relative == path)
                                            {
                                                editor.highlighted = i;
                                                ui.finish_file_edit(cx);
                                            }
                                        }));
                                    Some(row().w_full().h(px(42.)).child(item.w_full()))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&edit.scroll)
                    .flex_1()
                    .min_h_0(),
                )
            })
    }
}
