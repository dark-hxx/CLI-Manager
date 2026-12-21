use super::*;
use crate::workspace::Confirm;
use menu::Command;

#[derive(Clone)]
pub(crate) struct Selection {
    pub(super) project: u64,
    pub(super) root: PathBuf,
    pub(super) paths: Vec<PathBuf>,
}

impl Selection {
    pub(super) fn current(&self, ui: &Workspace) -> bool {
        ui.in_files()
            && ui.project_id() == Some(self.project)
            && ui.project_dir() == Some(&self.root)
    }

    pub(crate) fn description(&self, ui: &Workspace) -> String {
        let names = self
            .paths
            .iter()
            .take(3)
            .map(|p| p.to_string_lossy().chars().take(55).collect::<String>())
            .collect::<Vec<_>>()
            .join("、");
        let more = if self.paths.len() > 3 { "…" } else { "" };
        format!(
            "{} {}\n{names}{more}\n{}",
            ui.t("选中项：", "Selected items:"),
            self.paths.len(),
            ui.t(
                "包含目录下的所有内容。无法回收时不会永久删除。",
                "Includes folder contents. Permanent deletion is not allowed."
            )
        )
    }
}

#[derive(Clone)]
pub(super) struct FileClipboard {
    pub(super) source: Selection,
    pub(super) cut: bool,
}

impl Files {
    pub(crate) fn restore_tree_focus(&mut self) {
        self.focused = true;
    }

    fn mark(&mut self, path: &Path, ctrl: bool, shift: bool) {
        let Some(index) = self.tree.iter().position(|e| e.relative == path) else {
            return;
        };
        let anchor = self
            .selected
            .as_ref()
            .and_then(|p| self.tree.iter().position(|e| e.relative == *p));
        if shift {
            if !ctrl {
                self.marked.clear();
            }
            let start = anchor.unwrap_or(index);
            self.marked.extend(
                self.tree[start.min(index)..=start.max(index)]
                    .iter()
                    .map(|e| e.relative.clone()),
            );
            self.selected = Some(path.to_owned());
        } else {
            if self.marked.is_empty()
                && let Some(i) = anchor
            {
                self.marked.insert(self.tree[i].relative.clone());
            }
            if self.marked.remove(path) {
                self.selected = self.marked.last().cloned();
            } else {
                self.marked.insert(path.to_owned());
                self.selected = Some(path.to_owned());
            }
        }
    }

    pub(super) fn selected_paths(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self.selected.iter().cloned().collect();
        }
        // A selected directory already includes its children; never move or recycle them twice.
        self.marked
            .iter()
            .filter(|p| !p.ancestors().skip(1).any(|a| self.marked.contains(a)))
            .cloned()
            .collect()
    }
}

impl Workspace {
    pub(super) fn mark_file(
        &mut self,
        path: &Path,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        if self.files.writing {
            return;
        }
        self.reset_input();
        self.files.focused = true;
        self.files.mark(path, ctrl, shift);
        cx.notify();
    }

    pub(super) fn dim_entry(&self, e: &Entry) -> bool {
        self.files.rules.contains(&e.relative, e.folder)
            || self
                .files
                .project
                .is_some_and(|id| self.prefs.file_ignored.contains(id, &e.relative))
            || self.files.clipboard.as_ref().is_some_and(|c| {
                c.cut
                    && c.source.current(self)
                    && c.source.paths.iter().any(|p| e.relative.starts_with(p))
            })
    }

    pub(super) fn run_file_command(
        &mut self,
        menu: FileMenu,
        cmd: Command,
        cx: &mut Context<Self>,
    ) {
        if !menu.target.current(self) || self.files.writing {
            return;
        }
        let FileMenu {
            target,
            path,
            folder,
            ..
        } = menu;
        match cmd {
            Command::File => self.begin_file_action(Action::File(path), cx),
            Command::Folder => self.begin_file_action(Action::Folder(path), cx),
            Command::Rename => self.begin_file_action(Action::Rename(path), cx),
            Command::Ignore => {
                let ignored = &mut self.prefs.file_ignored;
                let new = !ignored.is_manual(target.project, &path);
                if let Err(issue) = ignored.set(target.project, &path, new) {
                    self.show(issue.message(self), cx);
                    return;
                }
                self.files.marked.clear();
                if new
                    && let Some(i) = self
                        .files
                        .tree
                        .iter()
                        .position(|e| e.relative == path && e.expanded)
                {
                    self.files.collapse(i);
                }
                self.save();
            }
            Command::Diff => self.open_file_diff(&path, cx),
            Command::Copy | Command::Cut => {
                let cut = cmd == Command::Cut;
                let count = target.paths.len();
                self.files.clipboard = Some(FileClipboard {
                    source: target,
                    cut,
                });
                self.show(
                    format!(
                        "{} ({count})",
                        if cut {
                            self.t("已剪切，在本项目中粘贴", "Cut · Paste in this project")
                        } else {
                            self.t("已复制，在本项目中粘贴", "Copied · Paste in this project")
                        }
                    ),
                    cx,
                );
            }
            Command::Paste => {
                let Some(clip) = self
                    .files
                    .clipboard
                    .clone()
                    .filter(|c| c.source.current(self))
                else {
                    self.show(
                        self.t(
                            "请先复制或剪切本项目的文件",
                            "Copy or cut files in this project first",
                        ),
                        cx,
                    );
                    return;
                };
                let dest = if folder {
                    path
                } else {
                    path.parent().unwrap_or(Path::new("")).to_owned()
                };
                self.apply_transfer(clip.source, Some((dest, clip.cut)), cx);
            }
            Command::Trash => {
                if !transfer::CAN_TRASH || self.files.pending.is_some() {
                    return;
                }
                if target.paths.iter().any(|p| self.file_in_use(p)) {
                    self.show(Issue::Unsaved.message(self), cx);
                } else {
                    self.ask(Confirm::Trash(target), cx);
                }
            }
            Command::Reveal => {
                if path.as_os_str().is_empty() {
                    cx.open_with_system(&target.root);
                } else {
                    cx.reveal_path(&target.root.join(path));
                }
            }
            Command::Absolute => self.copy_file_text(
                paths::absolute(&target.root, &path),
                self.t("已复制路径", "Path copied"),
                cx,
            ),
            Command::Relative => self.copy_file_text(
                paths::relative(&path),
                self.t("已复制相对路径", "Relative path copied"),
                cx,
            ),
            Command::Ai => self.copy_file_text(
                crate::input::ai_path(&path, folder).ok_or(Issue::Outside),
                self.t("AI 路径已复制", "AI path copied"),
                cx,
            ),
            Command::Tree => {
                let Some(project) = self.project().map(|p| p.name.clone()) else {
                    return;
                };
                let serial = self.files.serial;
                let task = cx.background_spawn(async move {
                    let result = paths::read_tree(&target.root, &project, &path);
                    (target, result)
                });
                cx.spawn(async move |this, cx| {
                    let (target, result) = task.await;
                    let _ = this.update(cx, |ui, cx| {
                        if target.current(ui) && serial == ui.files.serial && ui.files.focused {
                            ui.copy_file_text(result, ui.t("已复制 AI 树", "AI tree copied"), cx);
                        }
                    });
                })
                .detach();
            }
            Command::Formats => return,
        }
        cx.notify();
    }

    pub(super) fn copy_file_text(
        &mut self,
        value: Result<String, Issue>,
        msg: &'static str,
        cx: &mut Context<Self>,
    ) {
        match value {
            Ok(value) => {
                self.files.clipboard = None;
                cx.write_to_clipboard(ClipboardItem::new_string(value));
                self.show(msg, cx);
            }
            Err(issue) => self.show(issue.message(self), cx),
        }
    }

    pub(crate) fn trash_files(&mut self, source: Selection, cx: &mut Context<Self>) {
        self.apply_transfer(source, None, cx);
    }

    fn apply_transfer(
        &mut self,
        source: Selection,
        paste: Option<(PathBuf, bool)>,
        cx: &mut Context<Self>,
    ) {
        if !source.current(self)
            || source.paths.is_empty()
            || self.files.writing
            || self.files.pending.is_some()
        {
            return;
        }
        if paste.as_ref().is_none_or(|(_, cut)| *cut)
            && source.paths.iter().any(|p| self.file_in_use(p))
        {
            self.show(Issue::Unsaved.message(self), cx);
            return;
        }
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        self.files.writing = true;
        let task = cx.background_spawn(async move {
            let result = match &paste {
                Some((dest, cut)) => transfer::transfer(&source.root, &source.paths, dest, *cut),
                None => transfer::trash(&source.root, &source.paths),
            };
            let focus = paste.as_ref().map_or_else(
                || source.paths[0].clone(),
                |(dest, _)| dest.join(source.paths[0].file_name().unwrap_or_default()),
            );
            let listing = operations::reveal(&job.root, &focus);
            (job, paste, focus, listing, result, source.paths)
        });
        cx.spawn(async move |this, cx| {
            let (job, paste, focus, listing, result, sources) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !job.matches(ui.files.serial, ui.project_id(), ui.project_dir()) {
                    return;
                }
                ui.files.writing = false;
                if result.is_ok() && paste.as_ref().is_none_or(|(_, cut)| *cut) {
                    ui.files.remove_clean_paths(&job.root, &sources);
                }
                if paste.is_none() || (result.is_ok() && matches!(paste, Some((_, true)))) {
                    ui.files.clipboard = None;
                }
                if !ui.in_files() {
                    return;
                }
                ui.load_git(cx);
                if let Ok(listing) = listing {
                    ui.files.tree = listing.entries;
                    ui.files.marked.clear();
                    ui.files.selected = None;
                    if let Some(index) = ui
                        .files
                        .tree
                        .iter()
                        .position(|e| e.relative == focus)
                        .or_else(|| {
                            ui.files
                                .tree
                                .iter()
                                .position(|e| Some(e.relative.as_path()) == focus.parent())
                        })
                    {
                        ui.files.selected = Some(ui.files.tree[index].relative.clone());
                        ui.files
                            .tree_scroll
                            .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                    }
                } else {
                    ui.load_files(cx);
                }
                let msg = match result {
                    Ok(()) if paste.is_none() && cfg!(target_os = "macos") => {
                        ui.t("已移到废纸篓", "Moved to Trash")
                    }
                    Ok(()) if paste.is_none() => ui.t("已移到回收站", "Moved to Recycle Bin"),
                    Ok(()) => ui.t("已粘贴", "Pasted"),
                    Err(Issue::TooMany) => ui.t(
                        "操作超出 1 万项或 128 层限制",
                        "Limit: 10,000 items or 128 levels",
                    ),
                    Err(Issue::Outside) => ui.t(
                        "不允许链接、受保护路径或嵌套复制",
                        "Links, protected paths and nested copies are not allowed",
                    ),
                    Err(Issue::WriteFailed) => ui.t(
                        "操作未完全成功，请检查文件树、权限和占用",
                        "Operation incomplete. Check files, permissions and locks.",
                    ),
                    Err(issue) => issue.message(ui),
                };
                ui.show(msg, cx);
            });
        })
        .detach();
        cx.notify();
    }
}

#[test]
fn range_and_toggle_select_visible_paths_and_batch_excludes_descendants() {
    let mut files = Files::default();
    for name in ["src", "src/main.rs", "file", "last"] {
        files.tree.push(Entry {
            relative: name.into(),
            depth: 0,
            name: name.into(),
            folder: name == "src",
            expanded: name == "src",
        });
    }
    files.mark(Path::new("src"), true, false);
    files.mark(Path::new("file"), false, true);
    assert_eq!(files.marked.len(), 3);
    assert_eq!(
        files.selected_paths(),
        [PathBuf::from("file"), PathBuf::from("src")]
    );
    files.mark(Path::new("file"), true, false);
    files.collapse(0);
    assert_eq!(files.selected_paths(), [PathBuf::from("src")]);
    files.mark(Path::new("src"), true, false);
    assert!(files.selected_paths().is_empty());
}
