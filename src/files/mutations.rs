use super::{
    batch::{Item, Mode, Replacements, Report},
    *,
};
use crate::workspace::Confirm;
use std::{collections::HashSet, sync::Arc};

impl Replacements {
    pub(super) fn paths(source: Selection, dest: PathBuf, mode: Mode, cut: Option<u64>) -> Self {
        let items = source
            .paths
            .into_iter()
            .map(|from| {
                let to = dest.join(from.file_name().unwrap_or_default());
                Item::new(from, to)
            })
            .collect();
        let mut batch = Self::new(source.project, source.root, mode, items);
        batch.cut_revision = cut;
        batch
    }
}

impl Workspace {
    pub(crate) fn trash_files(&mut self, source: Selection, cx: &mut Context<Self>) {
        let items = source
            .paths
            .into_iter()
            .map(|from| Item::new(from.clone(), from))
            .collect();
        self.start_batch(
            Replacements::new(source.project, source.root, Mode::Trash, items),
            cx,
        );
    }

    pub(super) fn change_conflict(&mut self, action: Action, name: String, cx: &mut Context<Self>) {
        let (Some(project), Some(root)) = (self.project_id(), self.project_dir()) else {
            return;
        };
        let (mode, from, parent) = match action {
            Action::File(p) => (Mode::Create(false), PathBuf::new(), p),
            Action::Folder(p) => (Mode::Create(true), PathBuf::new(), p),
            Action::Rename(p) => {
                let Some(parent) = p.parent() else {
                    return;
                };
                (Mode::Rename, p.clone(), parent.to_owned())
            }
            Action::Search => return,
        };
        self.start_batch(
            Replacements::new(
                project,
                root.into(),
                mode,
                vec![Item::new(from, parent.join(name))],
            ),
            cx,
        );
    }

    pub(crate) fn start_batch(&mut self, batch: Replacements, cx: &mut Context<Self>) {
        if !self.in_files()
            || self.files.writing
            || self.files.pending.is_some()
            || self.confirm.is_some()
            || self.project_id() != Some(batch.project)
            || self.project_dir() != Some(&batch.root)
            || batch.items.is_empty()
        {
            return;
        }
        if self.project().is_some_and(|p| p.ssh.is_some()) {
            self.show(
                self.t("仅支持本地文件操作", "Local file operations only"),
                cx,
            );
            return;
        }
        let Some(job) = self.file_job(PathBuf::new()) else {
            return;
        };
        let locked: Vec<_> = self
            .files
            .drafts
            .iter()
            .filter(|(_, d)| d.dirty() || d.saving())
            .filter_map(|(k, _)| {
                k.root
                    .join(&k.path)
                    .strip_prefix(&job.root)
                    .ok()
                    .map(Path::to_owned)
            })
            .collect();
        let owner = Arc::downgrade(&self.files.batch_owner);
        self.reset_input();
        self.files.focused = true;
        self.files.writing = true;
        let expanded = self.files.expanded_rows();
        let task = cx.background_spawn(async move {
            let report = batch.run(&locked, owner);
            let listing = report
                .done
                .first()
                .map(|item| sync::reveal(&job.root, &item.to, expanded));
            (job, report, listing)
        });
        cx.spawn(async move |this, cx| {
            let (job, report, listing) = task.await;
            let _ = this.update(cx, |ui, cx| {
                let current = job.matches(ui.files.serial, ui.project_id(), ui.project_dir());
                if current {
                    ui.files.writing = false;
                }
                ui.finish_batch(report, listing, current, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_batch(
        &mut self,
        report: Report,
        listing: Option<Result<Listing, Issue>>,
        current: bool,
        cx: &mut Context<Self>,
    ) {
        let Report {
            done,
            skipped,
            failed,
            retry,
        } = report;
        let mut changed = Vec::new();
        for item in &done {
            changed.push(item.to.clone());
            if matches!(retry.mode, Mode::Move) {
                changed.push(item.from.clone());
            }
        }
        if !changed.is_empty() {
            self.files.remove_clean_paths(&retry.root, &changed);
            if matches!(retry.mode, Mode::Rename) {
                for item in &done {
                    self.files.follow_rename(&retry.root, &item.from, &item.to);
                }
            }
        }
        if let Some(revision) = retry.cut_revision
            && let Some(clip) = self.files.clipboard.as_mut()
            && clip.cut
            && clip.revision == revision
            && clip.source.root == retry.root
            && clip.source.project == retry.project
        {
            let completed: HashSet<_> = done.iter().map(|it| &it.from).chain(&skipped).collect();
            clip.source.paths.retain(|path| !completed.contains(path));
            if clip.source.paths.is_empty() {
                if clip.published {
                    crate::platform::file_clipboard::clear_cut(revision);
                }
                self.files.clipboard = None;
            }
        }
        cx.notify();
        if !current || !self.in_files() {
            return;
        }
        if let Some(listing) = listing {
            self.refresh_local_git(cx);
            if let Ok(listing) = listing {
                self.files.tree = listing.entries;
                self.files.marked.clear();
                self.files.selected = None;
                let focus = &done[0].to;
                if let Some(index) = self
                    .files
                    .tree
                    .iter()
                    .position(|e| e.relative == *focus)
                    .or_else(|| {
                        self.files
                            .tree
                            .iter()
                            .position(|e| Some(e.relative.as_path()) == focus.parent())
                    })
                {
                    self.files.selected = Some(self.files.tree[index].relative.clone());
                    self.files
                        .tree_scroll
                        .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                }
            } else {
                self.load_files(cx);
            }
        }
        if done.is_empty()
            && failed
                .iter()
                .any(|(_, issue)| *issue == Issue::ReplaceFailed)
        {
            self.refresh_local_git(cx);
            self.load_files(cx);
        }
        if !done.is_empty() || !skipped.is_empty() || !failed.is_empty() {
            let mut msg = format!(
                "{} {} · {} {} · {} {}",
                self.t("完成", "Done"),
                done.len(),
                self.t("跳过", "Skipped"),
                skipped.len(),
                self.t("失败", "Failed"),
                failed.len()
            );
            if let Some((name, issue)) = failed
                .iter()
                .find(|(_, issue)| *issue == Issue::ReplaceFailed)
                .or_else(|| failed.first())
            {
                let reason = match issue {
                    Issue::Changed => self.t("文件已变化，请重新操作", "Item changed. Try again."),
                    Issue::TooMany => self.t(
                        "操作超出 1 万项或 128 层限制",
                        "Limit: 10,000 items or 128 levels",
                    ),
                    Issue::Outside => self.t(
                        "不允许链接、受保护路径或嵌套复制",
                        "Links, protected paths and nested copies are not allowed",
                    ),
                    _ => issue.message(self),
                };
                msg.push_str(&format!(
                    " · {}: {reason}",
                    name.to_string_lossy().chars().take(50).collect::<String>()
                ));
            }
            self.show(msg, cx);
        }
        if !retry.items.is_empty() {
            if self.confirm.is_none() && self.files.focused {
                self.ask(Confirm::ReplaceFiles(Box::new(retry)), cx);
            } else {
                self.show(
                    self.t("同名项未替换，请重新操作", "Conflicts skipped. Try again."),
                    cx,
                );
            }
        } else if matches!(retry.mode, Mode::Create(false))
            && let Some(item) = done.first()
        {
            self.open_document(item.to.clone(), cx);
        }
    }
}
