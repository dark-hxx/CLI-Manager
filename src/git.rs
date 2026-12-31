mod changes;
mod commit;
mod history;
mod reader;
mod staging;
mod tree;

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{
    AppContext, Context, Div, ListHorizontalSizingBehavior, UniformListScrollHandle, prelude::*,
    px, rgb, uniform_list,
};

use crate::{
    files::DiffGroup,
    style::{BACK, CODE, REFRESH, Theme, col, row, text},
    workspace::Workspace,
};
use reader::{Change, Fault, Group, Patch, Snapshot};

struct Detail {
    change: Change,
    data: Option<Result<Patch, Fault>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GitSummary {
    pub branch: Option<String>,
    pub dirty_files: usize,
    pub added: u64,
    pub removed: u64,
}

#[derive(Default)]
pub(crate) struct GitPanel {
    snapshot: Option<Result<Snapshot, Fault>>,
    owner: Option<(u64, PathBuf)>,
    folder_marks: HashMap<PathBuf, &'static str>,
    detail: Option<Detail>,
    // Status reads must not share cancellation with a diff, index edit or commit.
    scan: Option<Arc<AtomicBool>>,
    rescan: bool,
    cancel: Arc<AtomicBool>,
    changes: changes::ChangeList,
    edit: Option<reader::IndexEdit>,
    commit: Option<commit::Draft>,
    updating: bool,
    history: Option<history::Log>,
    diff_scroll: UniformListScrollHandle,
}

// FileExplorerSidebar's priority, using Git's porcelain symbols (U = conflict).
fn priority(mark: &str) -> u8 {
    match mark {
        "U" => 6,
        "D" => 5,
        "M" => 4,
        "T" => 3,
        "A" => 2,
        "?" => 1,
        _ => 0,
    }
}

// 与变更树一样限制聚合深度，避免极深路径生成无界的前缀副本。
fn folder_marks(snapshot: &Snapshot) -> HashMap<PathBuf, &'static str> {
    let mut folders = HashMap::new();
    for (path, &mark) in &snapshot.marks {
        let Some(parent) = path.parent() else {
            continue;
        };
        let mut prefix = PathBuf::new();
        for part in parent.components().take(24) {
            prefix.push(part);
            let current = folders.entry(prefix.clone()).or_insert(mark);
            if priority(mark) > priority(current) {
                *current = mark;
            }
        }
    }
    folders
}

impl Drop for GitPanel {
    fn drop(&mut self) {
        if let Some(scan) = &self.scan {
            scan.store(true, Ordering::Relaxed);
        }
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl GitPanel {
    fn file_change(&self, path: &Path) -> Option<&Change> {
        // The file tree reflects the working file when it also has staged changes.
        self.status()?
            .items
            .iter()
            .rev()
            .find_map(|item| match item {
                reader::Item::File(c) if c.path == path && c.group != Group::Untracked => Some(c),
                _ => None,
            })
    }
    pub(crate) fn can_diff(&self, path: &Path) -> bool {
        self.file_change(path).is_some()
    }
    pub(crate) fn reviewing(&self) -> bool {
        self.commit.is_some() || (self.edit.is_some() && !self.updating)
    }
    pub(crate) fn mark(&self, relative: &Path) -> Option<&'static str> {
        self.status()?
            .marks
            .get(relative)
            .or_else(|| self.folder_marks.get(relative))
            .copied()
    }

    fn status(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()?.as_ref().ok()
    }

    pub(crate) fn summary(&self) -> Option<GitSummary> {
        let status = self.status()?;
        let (mut added, mut removed) = (0u64, 0u64);
        for item in &status.items {
            if let reader::Item::File(change) = item
                && let reader::LineStats::Counts {
                    added: a,
                    removed: r,
                } = change.stats
            {
                added = added.saturating_add(a);
                removed = removed.saturating_add(r);
            }
        }
        Some(GitSummary {
            branch: status.branch_label().map(str::to_owned),
            dirty_files: status.marks.len(),
            added,
            removed,
        })
    }

    pub(crate) fn matches_project(&self, id: u64, root: &Path) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|(owner, path)| *owner == id && path == root)
    }

    fn start_scan(&mut self) -> Option<Arc<AtomicBool>> {
        if self.scan.is_some() {
            self.rescan = true;
            return None;
        }
        let token = Arc::default();
        self.scan = Some(Arc::clone(&token));
        Some(token)
    }

    fn finish_scan(&mut self, token: &Arc<AtomicBool>) -> Option<bool> {
        if !self
            .scan
            .as_ref()
            .is_some_and(|scan| Arc::ptr_eq(scan, token))
        {
            return None;
        }
        self.scan = None;
        Some(std::mem::take(&mut self.rescan))
    }

    fn accept_status(
        &mut self,
        result: Result<Snapshot, Fault>,
        folders: HashMap<PathBuf, &'static str>,
    ) -> bool {
        let changed = match (&self.snapshot, &result) {
            (Some(Ok(old)), Ok(new)) => {
                old.items != new.items
                    || old.branch != new.branch
                    || old.initial != new.initial
                    || old.clipped != new.clipped
            }
            (Some(Err(old)), Err(new)) => old != new,
            _ => true,
        };
        if changed {
            if let Ok(status) = &result {
                self.changes.rebuild(status);
            }
            self.folder_marks = folders;
        }
        // Even with identical badges, the index checks need fresh object IDs and time.
        self.snapshot = Some(result);
        changed
    }

    fn patch(&self) -> Option<&Patch> {
        self.detail.as_ref()?.data.as_ref()?.as_ref().ok()
    }

    fn next_request(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.cancel.clone()
    }
}

impl Workspace {
    pub(crate) fn open_file_diff(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(change) = self.git.file_change(path).cloned() else {
            self.show(
                self.t("变更已失效，请刷新", "Change unavailable. Refresh first."),
                cx,
            );
            return;
        };
        self.navigate(crate::workspace::Page::Desk, cx);
        self.prefs.workspace_layout.panel_hidden = false;
        self.preferences.stats_beside_git = false;
        self.save();
        self.open_change_tab(change, cx);
    }
    pub(crate) fn load_git(&mut self, cx: &mut Context<Self>) {
        self.git = GitPanel::default();
        cx.notify();
        self.refresh_file_git(cx);
    }

    /// Keep the current panel while refreshing its backing status. Coalesce bursts
    /// to one trailing read, without cancelling an existing user interaction.
    pub(crate) fn refresh_file_git(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(project) = self.project() else {
            return true;
        };
        if project.ssh.is_some() {
            if self.git.owner.is_some() || self.git.snapshot.is_none() {
                self.git = GitPanel::default();
                self.git.snapshot = Some(Err(Fault::InvalidPath));
                cx.notify();
            }
            return true;
        }
        let (owner, root) = (project.id, project.path.clone());
        if self
            .git
            .owner
            .as_ref()
            .is_none_or(|(id, path)| *id != owner || *path != root)
        {
            if self.git.owner.is_some() || self.git.snapshot.is_some() {
                self.git = GitPanel::default();
            }
            self.git.owner = Some((owner, root.clone()));
            cx.notify();
        }
        if self.git.updating {
            return false;
        }
        let Some(cancel) = self.git.start_scan() else {
            return true;
        };
        let task = cx.background_spawn(async move {
            let result = reader::scan(&root, &cancel);
            let folders = result.as_ref().map(folder_marks).unwrap_or_default();
            (root, cancel, result, folders)
        });
        cx.spawn(async move |this, cx| {
            let (root, cancel, result, folders) = task.await;
            let _ = this.update(cx, |ui, cx| {
                let Some(again) = ui.git.finish_scan(&cancel) else {
                    return;
                };
                if ui.project_id() != Some(owner)
                    || ui.project_dir() != Some(root.as_path())
                    || ui.git.updating
                {
                    return;
                }
                let branch = match &result {
                    Ok(status) => status.branch_label(),
                    Err(Fault::NoRepository) => None,
                    Err(_) => ui.branch.as_deref(),
                };
                let renamed = ui.branch.as_deref() != branch;
                if renamed {
                    ui.branch = branch.map(str::to_owned);
                }
                if ui.git.accept_status(result, folders) || renamed {
                    cx.notify();
                }
                if again {
                    ui.refresh_file_git(cx);
                }
            });
        })
        .detach();
        true
    }

    fn view_change(&mut self, change: Change, cx: &mut Context<Self>) {
        if change.group == Group::Untracked {
            self.open_document(change.path, cx);
            return;
        }
        self.open_change_tab(change, cx);
    }

    fn open_change_tab(&mut self, change: Change, cx: &mut Context<Self>) {
        let (Some(owner), Some(root)) = (self.project_id(), self.project_dir().map(Path::to_owned))
        else {
            return;
        };
        let group = match change.group {
            Group::Staged => DiffGroup::Staged,
            Group::Working => DiffGroup::Working,
            Group::Untracked => {
                self.open_document(change.path, cx);
                return;
            }
        };
        let Some((request, cancel)) =
            self.open_git_diff(change.path.clone(), group, change.mark, cx)
        else {
            return;
        };
        let key = crate::files::DiffKey {
            project: owner,
            root: root.clone(),
            path: change.path.clone(),
            group,
        };
        let task = cx.background_spawn(async move { reader::diff(&root, &change, &cancel) });
        cx.spawn(async move |this, cx| {
            let patch = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.accept_git_diff(
                    &key,
                    request,
                    patch
                        .map(|patch| {
                            (
                                patch.lines,
                                patch.added,
                                patch.removed,
                                patch.binary,
                                patch.clipped,
                            )
                        })
                        .map_err(|fault| ui.git_issue(fault)),
                    cx,
                );
            });
        })
        .detach();
    }

    pub(crate) fn refresh_diff_tab(
        &mut self,
        key: &crate::files::DiffKey,
        mark: &'static str,
        cx: &mut Context<Self>,
    ) {
        if Some(key.project) != self.project_id() || Some(key.root.as_path()) != self.project_dir()
        {
            return;
        }
        self.open_change_tab(
            Change {
                path: key.path.clone(),
                group: match key.group {
                    DiffGroup::Staged => Group::Staged,
                    DiffGroup::Working => Group::Working,
                },
                mark,
                stats: reader::LineStats::Unavailable,
            },
            cx,
        );
    }

    fn git_section(&self, group: Group) -> &'static str {
        match group {
            Group::Staged => self.t("已暂存", "Staged"),
            Group::Working => self.t("未暂存", "Unstaged"),
            Group::Untracked => self.t("未跟踪", "Untracked"),
        }
    }

    fn git_issue(&self, fault: Fault) -> &'static str {
        match fault {
            Fault::MissingGit => self.t("找不到 Git，请检查 PATH", "Git not found on PATH"),
            Fault::NoRepository => {
                self.t("项目不在可用的 Git 仓库中", "No accessible Git repository")
            }
            Fault::InvalidPath => self.t("无效路径或链接，已跳过", "Invalid path or link"),
            Fault::Filters => self.t(
                "仓库配置了外部文件过滤器，已停止扫描",
                "Scan skipped: repository uses external filters",
            ),
            Fault::Changed => self.t(
                "文件、暂存区或分支已变化，请刷新后重新确认",
                "File, index or branch changed. Refresh and confirm again.",
            ),
            Fault::IndexUpdate => self.t(
                "无法更新暂存区，请检查 Git 锁、文件状态和权限后重试",
                "Cannot update the index. Check Git locks, file state and permissions.",
            ),
            Fault::CommitScope => self.t(
                "请在仓库根目录提交，需完整显示已暂存的普通文件且无冲突。",
                "Open the repository root. Only complete, conflict-free regular file lists are supported.",
            ),
            Fault::CommitState => self.t(
                "仓库正在执行其他 Git 操作、要求签名或未处于本地分支。请在 Git 中处理。",
                "Git operation in progress, signing required or no local branch. Use Git directly.",
            ),
            Fault::Identity => self.t(
                "请先在本仓库配置 Git user.name 和 user.email。",
                "Set Git user.name and user.email locally in this repository first.",
            ),
            Fault::CommitFailed => self.t(
                "本地提交未完成，请检查 Git 权限、锁和日志后重试。",
                "Could not finish the local commit. Check permissions, locks and history before retrying.",
            ),
            Fault::Timeout => self.t("Git 操作超时，请重试", "Git timed out. Try again."),
            Fault::Failed => self.t(
                "无法读取 Git 数据，请刷新",
                "Cannot read Git data. Refresh to retry.",
            ),
        }
    }

    fn git_detail(&self, detail: &Detail, p: Theme, cx: &Context<Self>) -> Div {
        let change = &detail.change;
        let request = self.git.cancel.clone();
        let refresh_request = request.clone();
        let panel = col().flex_1().min_w_0().min_h_0().overflow_hidden().child(
            p.panel_header()
                .child(
                    p.icon_button("git-back", BACK)
                        .tooltip(p.tip(self.t("返回变更", "Back to changes")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.git.next_request();
                            ui.git.detail = None;
                            cx.notify();
                        })),
                )
                .child(
                    text(change.path.display().to_string(), 12., p.text)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .id("diff-target")
                        .tooltip(p.tip(change.path.display().to_string())),
                )
                .when(change.mark != "D", |d| {
                    d.child(
                        p.icon_button("git-preview", CODE)
                            .tooltip(p.tip(self.t("预览工作区文件", "Preview working file")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if Arc::ptr_eq(&ui.git.cancel, &request)
                                    && let Some(detail) = &ui.git.detail
                                {
                                    ui.open_document(detail.change.path.clone(), cx);
                                }
                            })),
                    )
                })
                .child(
                    p.icon_button("git-diff-refresh", REFRESH)
                        .tooltip(p.tip(self.t("刷新差异", "Refresh diff")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if Arc::ptr_eq(&ui.git.cancel, &refresh_request)
                                && let Some(detail) = &ui.git.detail
                            {
                                ui.view_change(detail.change.clone(), cx);
                            }
                        })),
                ),
        );
        let patch = match &detail.data {
            None => {
                return panel.child(p.panel_message(
                    REFRESH,
                    self.t("读取差异…", "Loading diff…"),
                    p.muted,
                ));
            }
            Some(Err(e)) => return panel.child(p.panel_message(CODE, self.git_issue(*e), p.red)),
            Some(Ok(patch)) => patch,
        };
        let panel = panel.child(
            row()
                .h(px(29.))
                .px(px(10.))
                .gap(px(8.))
                .bg(rgb(p.rail))
                .flex_none()
                .child(text(self.git_section(detail.change.group), 12., p.sub).flex_1())
                .when(patch.clipped, |d| {
                    d.child(text(
                        self.t("仅预览部分差异", "Partial diff preview"),
                        11.,
                        p.muted,
                    ))
                })
                .child(text(format!("+{}", patch.added), 12., p.green))
                .child(text(format!("−{}", patch.removed), 12., p.red)),
        );
        if patch.lines.is_empty() {
            let label = if patch.clipped {
                self.t(
                    "差异超出预览限制，请用 Git 查看完整内容",
                    "Diff exceeds preview limit. View it in Git.",
                )
            } else if patch.binary {
                self.t("二进制文件不显示差异", "Binary diff not shown")
            } else {
                self.t("没有可显示的文本差异", "No text changes to show")
            };
            return panel.child(p.panel_message(CODE, label, p.muted));
        }
        panel.child(
            uniform_list(
                "git-diff",
                patch.lines.len(),
                cx.processor(move |ui, range: Range<usize>, _, _| {
                    range
                        .filter_map(|i| {
                            let line = ui.git.patch()?.lines.get(i)?;
                            let (fg, bg) = match line.as_bytes().first() {
                                Some(b'+') => (
                                    p.green,
                                    if p.light_surface() {
                                        0xe3f6e8
                                    } else {
                                        0x203b2f
                                    },
                                ),
                                Some(b'-') => (
                                    p.red,
                                    if p.light_surface() {
                                        0xffeded
                                    } else {
                                        0x39212c
                                    },
                                ),
                                Some(b'@') => (p.blue, p.hover),
                                _ => (p.sub, p.bg),
                            };
                            Some(
                                row()
                                    .h(px(22.))
                                    .px(px(10.))
                                    .bg(rgb(bg))
                                    .font_family(crate::platform::CODE_FONT)
                                    .child(text(line, 12., fg).whitespace_nowrap().flex_none()),
                            )
                        })
                        .collect()
                }),
            )
            .with_width_from_item(Some(patch.widest))
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(&self.git.diff_scroll)
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_badges_prioritize_conflicts_then_deletions_edits_and_additions() {
        let mut data = Snapshot::default();
        for (name, mark) in [
            ("src/lib/a.rs", "?"),
            ("src/lib/b.rs", "?"),
            ("src/main.rs", "A"),
            ("docs/zh/README.md", "U"),
            ("docs/notes.md", "D"),
            ("docs/readme.md", "M"),
            ("app/bin/out", "D"),
            ("app/bin/new", "?"),
            ("app/bin/main", "M"),
            ("app/src/lib", "M"),
            ("app/src/extra", "A"),
        ] {
            data.marks.insert(name.into(), mark);
        }
        let folders = folder_marks(&data);
        assert_eq!(folders[Path::new("src/lib")], "?");
        assert_eq!(folders[Path::new("src")], "A");
        assert_eq!(folders[Path::new("docs")], "U");
        assert_eq!(folders[Path::new("docs/zh")], "U");
        assert_eq!(folders[Path::new("app")], "D");
        assert_eq!(folders[Path::new("app/bin")], "D");
        assert_eq!(folders[Path::new("app/src")], "M");
        assert_eq!(folders.len(), 7);
        assert_eq!(data.marks[Path::new("src/main.rs")], "A");
    }

    #[test]
    fn watcher_bursts_queue_one_reread_without_cancelling_user_requests() {
        let mut panel = GitPanel::default();
        let first = panel.start_scan().unwrap();
        let interaction = panel.next_request();
        assert!(!first.load(Ordering::Relaxed));
        for _ in 0..10 {
            assert!(panel.start_scan().is_none());
        }
        assert_eq!(panel.finish_scan(&first), Some(true));
        let second = panel.start_scan().unwrap();
        assert_eq!(panel.finish_scan(&first), None);
        assert_eq!(panel.finish_scan(&second), Some(false));
        assert!(!interaction.load(Ordering::Relaxed));

        let late = panel.start_scan().unwrap();
        panel = GitPanel::default();
        let fresh = panel.start_scan().unwrap();
        assert!(late.load(Ordering::Relaxed));
        assert_eq!(panel.finish_scan(&late), None);
        assert_eq!(panel.finish_scan(&fresh), Some(false));
    }

    #[test]
    fn status_refresh_keeps_the_open_diff_and_skips_rebuilding_unchanged_badges() {
        let mut panel = GitPanel::default();
        let path = Path::new("src/change");
        let change = Change {
            path: path.to_owned(),
            group: Group::Working,
            mark: "M",
            stats: reader::LineStats::Unavailable,
        };
        let status = || {
            let mut data = Snapshot::default();
            data.marks.insert(path.to_owned(), "M");
            for group in [Group::Staged, Group::Working] {
                data.items.push(reader::Item::Heading(group, 1));
                data.items.push(reader::Item::File(Change {
                    group,
                    ..change.clone()
                }));
            }
            data
        };
        let data = status();
        let folders = folder_marks(&data);
        assert!(panel.accept_status(Ok(data), folders));
        assert_eq!(panel.file_change(path), Some(&change));
        assert_eq!(panel.mark(Path::new("src")), Some("M"));
        panel.detail = Some(Detail {
            change: change.clone(),
            data: None,
        });
        assert!(!panel.accept_status(Ok(status()), HashMap::new()));
        assert_eq!(panel.mark(Path::new("src")), Some("M"));
        assert!(panel.accept_status(Ok(Snapshot::default()), HashMap::new()));
        assert_eq!(panel.mark(Path::new("src")), None);
        assert_eq!(panel.detail.as_ref().unwrap().change, change);
        assert!(panel.accept_status(Err(Fault::NoRepository), HashMap::new()));
        assert!(!panel.accept_status(Err(Fault::NoRepository), HashMap::new()));
    }
}
