use super::*;
use crate::{
    find::Line,
    model::Panel,
    style::{CHECK, CROSS, SEARCH},
    workspace::Page,
};
use gpui::{Keystroke, ScrollStrategy, div};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) const NEW_FILE: &str = "FilePlus";
pub(super) const NEW_FOLDER: &str = "FolderPlus";

pub(super) struct FileEdit {
    pub(super) action: Action,
    root: PathBuf,
    line: Line,
    error: Option<Issue>,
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
        self.focused
    }

    pub(crate) fn blur(&mut self) {
        self.focused = false;
        self.editor = None;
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
    pub(super) fn in_files(&self) -> bool {
        self.page == Page::Desk
            && !self.prefs.workspace_layout.panel_hidden
            && self.prefs.panel == Some(Panel::Files)
            && self.project_id().is_some()
            && self.project_id() == self.files.project
    }

    pub(super) fn file_job(&mut self, relative: PathBuf) -> Option<Request> {
        let project = self.project_id()?;
        let root = self.project_dir()?.to_owned();
        self.files.serial += 1;
        Some(Request {
            serial: self.files.serial,
            root,
            project,
            relative,
            preview: false,
        })
    }

    pub(super) fn begin_file_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.files.active_draft.is_some() {
            return;
        }
        if let Action::Rename(path) = &action
            && self.file_in_use(path)
        {
            self.show(Issue::Unsaved.message(self), cx);
            return;
        }
        if !self.in_files() || self.files.writing || self.files.pending.is_some() {
            return;
        }
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        let search = matches!(action, Action::Search);
        self.files.marked.clear();
        let line = match &action {
            Action::Rename(path) => {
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
        self.files.preview = None;
        self.files.document = None;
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
                    if !ui.in_files()
                        || !job.matches(ui.files.serial, ui.project_id(), ui.project_dir())
                    {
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
        if !self.in_files() || !self.files.focused {
            return false;
        }
        if self.files.writing {
            return true;
        }
        if self.files.active_draft.is_some() {
            self.insert_file_text(text);
            return true;
        }
        let Some(edit) = &mut self.files.editor else {
            return true;
        };
        let retained = if edit.line.all {
            0
        } else {
            edit.line.query.encode_utf16().count()
        };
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
        if self.project_dir() != Some(edit.root.as_path()) {
            return;
        }
        let action = edit.action.clone();
        let name = edit.line.query.clone();
        let selection = if matches!(action, Action::Search) {
            let Some(entry) = edit.result(edit.highlighted) else {
                return;
            };
            let relative = entry.relative.clone();
            if !entry.folder {
                self.open_preview(relative, cx);
                return;
            }
            Some(relative)
        } else {
            None
        };
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        self.files.writing = true;
        let task = cx.background_spawn(async move {
            let folder = selection.is_some();
            let result = match selection {
                Some(path) => Ok(path),
                None => operations::change(&job.root, &action, &name),
            }
            .map(|path| {
                let tree = operations::reveal(&job.root, &path);
                (path, tree)
            });
            (job, folder, result)
        });
        cx.spawn(async move |this, cx| {
            let (job, folder, result) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !job.matches(ui.files.serial, ui.project_id(), ui.project_dir()) {
                    return;
                }
                ui.files.writing = false;
                if !ui.in_files() || (folder && !ui.files.focused) {
                    return;
                }
                match result {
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
                            ui.load_git(cx);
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
                            if folder {
                                ui.choose_entry(&path, cx);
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
        if self.files.active_draft.is_some() {
            return self.file_text_key(key, cx);
        }
        if self.files.document.is_some() && name == "e" && m.control && !m.shift && !m.alt {
            self.edit_file_text(cx);
            return true;
        }
        if name == "escape" {
            if self.files.preview.is_some() {
                self.back_to_files(cx);
                return true;
            }
            self.preedit.clear();
            self.files.blur();
            cx.notify();
            return true;
        }
        if let Some(edit) = &mut self.files.editor {
            match name {
                "enter" => self.finish_file_edit(cx),
                "a" if m.control => edit.line.all = !edit.line.query.is_empty(),
                "c" if m.control && edit.line.all => {
                    cx.write_to_clipboard(ClipboardItem::new_string(edit.line.query.clone()))
                }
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
                _ if self.files.preview.is_some() => return !(m.control && m.shift),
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

    pub(super) fn file_toolbar(&self, p: Theme, cx: &Context<Self>) -> Div {
        let parent = self.files.parent_dir();
        let label = if parent.as_os_str().is_empty() {
            self.t("项目根目录", "Root").to_owned()
        } else {
            parent.display().to_string()
        };
        let mut actions = row()
            .h(px(33.))
            .px(px(8.))
            .gap(px(3.))
            .border_b_1()
            .border_color(rgb(p.line))
            .flex_none()
            .child(
                row()
                    .id("file-root")
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .gap(px(5.))
                    .child(icon(
                        FOLDER,
                        13.,
                        if self.files.focused {
                            p.accent
                        } else {
                            p.muted
                        },
                    ))
                    .child(text(&label, 12., p.sub).truncate())
                    .tooltip(p.tip(format!(
                        "{} · {label}",
                        self.t("点击选中项目根目录", "Select project root")
                    )))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        if ui.files.writing {
                            return;
                        }
                        window.focus(&ui.focus, cx);
                        ui.reset_input();
                        ui.files.selected = None;
                        ui.files.marked.clear();
                        ui.files.focused = true;
                        cx.notify();
                    })),
            );
        if self.files.writing {
            return actions.child(text(self.t("处理中…", "Working…"), 12., p.muted));
        }
        let modifier = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Alt"
        };
        for (id, glyph, label, key, action) in [
            (
                "file-create",
                NEW_FILE,
                self.t("新建文件", "New file"),
                "N",
                Action::File(parent.clone()),
            ),
            (
                "folder-create",
                NEW_FOLDER,
                self.t("新建文件夹", "New folder"),
                "Shift+N",
                Action::Folder(parent),
            ),
            (
                "file-search",
                SEARCH,
                self.t("搜索项目路径", "Search project paths"),
                "F",
                Action::Search,
            ),
        ] {
            actions = actions.child(
                p.icon_button(id, glyph)
                    .size(px(26.))
                    .tooltip(p.tip(format!("{label}  {modifier}+{key}")))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.begin_file_action(action.clone(), cx);
                    })),
            );
        }
        actions
    }

    pub(super) fn file_editor(&self, edit: &FileEdit, p: Theme, cx: &Context<Self>) -> Div {
        let (hint, target) = match &edit.action {
            Action::Search => (self.t("搜索文件或目录", "Find file or folder"), None),
            Action::File(parent) => (self.t("新建文件", "New file"), Some(parent)),
            Action::Folder(parent) => (self.t("新建文件夹", "New folder"), Some(parent)),
            Action::Rename(path) => (self.t("重命名", "Rename"), Some(path)),
        };
        let mut panel = col().flex_none().py(px(8.)).px(px(9.)).gap(px(6.));
        if let Some(target) = target {
            let label = if target.as_os_str().is_empty() {
                self.t("项目根目录", "Root").to_owned()
            } else {
                target.display().to_string()
            };
            panel = panel.child(text(format!("{hint} · {label}"), 12., p.sub).truncate());
        }
        let mut input = row()
            .gap(px(3.))
            .child(self.line_field(&edit.line, hint, p, cx));
        if !self.files.writing {
            input = input
                .child(
                    p.icon_button("file-apply", CHECK)
                        .tooltip(p.tip(self.t("确认  Enter", "Confirm  Enter")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.finish_file_edit(cx))),
                )
                .child(
                    p.icon_button("file-cancel", CROSS)
                        .tooltip(p.tip(self.t("取消  Esc", "Cancel  Esc")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preedit.clear();
                            ui.files.blur();
                            cx.notify();
                        })),
                );
        }
        panel
            .child(input)
            .when_some(edit.error, |el, e| {
                el.child(text(e.message(self), 12., p.red))
            })
            .when(target.is_some(), |el| {
                el.child(text(
                    self.t(
                        "只输入名称，不含路径。Enter 确认，Esc 取消。",
                        "Name only. Enter to confirm, Esc to cancel.",
                    ),
                    12.,
                    p.muted,
                ))
            })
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
