mod branch;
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
    remote::{
        RemoteHost, RemoteHostState,
        place::{Place, is_remote},
    },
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
    branch: Option<branch::Draft>,
    // 远程项目此刻不能读取的原因；变化时才重新读取，避免失败后反复重试。
    gate: Option<Fault>,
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

/// 不必发起调用就知道远程项目读不了的原因。
fn remote_gate(host: Option<&RemoteHost>, shared: bool) -> Option<Fault> {
    match host {
        Some(host) if host.state == RemoteHostState::Online => {
            if !host.supports("git.v1") {
                Some(Fault::Unsupported)
            } else {
                (!shared).then_some(Fault::Unshared)
            }
        }
        _ => Some(Fault::Offline),
    }
}

impl GitPanel {
    /// 状态只能标到它所属项目的文件树上。
    fn covers(&self, root: &Path) -> bool {
        self.owner.as_ref().is_some_and(|(_, at)| at == root)
    }
    fn remote(&self) -> bool {
        self.owner.as_ref().is_some_and(|(_, root)| is_remote(root))
    }
    pub(crate) fn scanning(&self) -> bool {
        self.scan.is_some()
    }
    fn file_change(&self, root: &Path, path: &Path) -> Option<&Change> {
        if !self.covers(root) {
            return None;
        }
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
    pub(crate) fn can_diff(&self, root: &Path, path: &Path) -> bool {
        self.file_change(root, path).is_some()
    }
    pub(crate) fn reviewing(&self) -> bool {
        self.commit.is_some() || ((self.edit.is_some() || self.branch.is_some()) && !self.updating)
    }
    pub(crate) fn mark(&self, root: &Path, relative: &Path) -> Option<&'static str> {
        if !self.covers(root) {
            return None;
        }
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
        let change = self
            .work_scope()
            .and_then(|(_, root)| self.git.file_change(&root, path).cloned());
        let Some(change) = change else {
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
    /// 文件变化后调用。远程项目的状态没有显示时不去打扰对方。
    pub(crate) fn refresh_local_git(&mut self, cx: &mut Context<Self>) {
        // 远程项目的状态没有显示在任何地方时不必读取。
        if self.remote_scope().is_none() || self.git_place().is_some() {
            self.refresh_file_git(cx);
        }
    }

    /// 只在 Git 面板或文件树要显示状态时读远程项目。
    fn git_place(&self) -> Option<Place> {
        use crate::model::Panel;
        (self.files.sidebar || matches!(self.prefs.panel, Some(Panel::Git | Panel::Files)))
            .then(|| self.remote_scope())
            .flatten()
    }

    fn git_scope(&self) -> Option<(u64, PathBuf)> {
        match self.git_place() {
            Some(place) => Some((0, place.path())),
            None => Some((self.project_id()?, self.project_dir()?.to_owned())),
        }
    }

    pub(crate) fn refresh_file_git(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((owner, root)) = self.git_scope() else {
            if self.git.owner.is_some() {
                self.git = GitPanel::default();
                cx.notify();
            }
            return true;
        };
        let remote = is_remote(&root);
        if !remote && self.project().is_some_and(|project| project.ssh.is_some()) {
            if self.git.owner.is_some() || self.git.snapshot.is_none() {
                self.git = GitPanel::default();
                self.git.snapshot = Some(Err(Fault::InvalidPath));
                cx.notify();
            }
            return true;
        }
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
        self.git.gate = self.git_gate();
        if let Some(fault) = self.git.gate {
            if let Some(scan) = self.git.scan.take() {
                scan.store(true, Ordering::Relaxed);
            }
            self.git.rescan = false;
            if self.git.accept_status(Err(fault), HashMap::new()) {
                cx.notify();
            }
            return true;
        }
        // 远程状态只给 Git 面板用，面板没打开时不去打扰对方。
        if remote && !self.git_panel_open() {
            return true;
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
                if ui
                    .git_scope()
                    .is_none_or(|(id, path)| id != owner || path != root)
                    || ui.git.updating
                {
                    return;
                }
                let branch = match &result {
                    Ok(status) => Some(status.branch_label()),
                    Err(Fault::NoRepository) => Some(None),
                    Err(_) => None,
                };
                let renamed = branch.is_some_and(|name| ui.set_scope_branch(&root, name));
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

    /// 分支名记到所属项目上：远程的记在它的标签里，不能写进本机项目的分支。
    pub(crate) fn set_scope_branch(&mut self, root: &Path, name: Option<&str>) -> bool {
        if !is_remote(root) {
            let renamed = self.branch.as_deref() != name;
            if renamed {
                self.branch = name.map(str::to_owned);
            }
            return renamed;
        }
        let mut renamed = false;
        for meta in self.tabs.iter_mut().filter_map(|tab| tab.remote.as_mut()) {
            if meta.git_branch.as_deref() != name && meta.place().path() == root {
                meta.git_branch = name.map(str::to_owned);
                renamed = true;
            }
        }
        renamed
    }

    fn git_panel_open(&self) -> bool {
        self.page == crate::workspace::Page::Desk
            && self.prefs.panel == Some(crate::model::Panel::Git)
            && !self.prefs.workspace_layout.panel_hidden
    }

    fn git_gate(&self) -> Option<Fault> {
        let place = self.git_place()?;
        remote_gate(
            self.remote.find_host(&place.plugin_id, &place.host_id),
            self.remote
                .find_project(&place.plugin_id, &place.host_id, &place.project_id)
                .is_some(),
        )
    }

    /// 对方只允许观看时不提供任何改动入口。
    fn git_writable(&self) -> bool {
        self.remote_scope().is_none_or(|place| {
            self.remote
                .find_host(&place.plugin_id, &place.host_id)
                .is_some_and(|host| !host.read_only)
        })
    }

    /// 标签、固定的远程项目或主机状态变化后让面板跟上。本机项目之间的切换由 `reload_panel` 负责。
    pub(crate) fn sync_git_scope(&mut self, cx: &mut Context<Self>) {
        let scope = self.git_scope();
        let remote = scope.as_ref().is_some_and(|(_, root)| is_remote(root));
        if (remote || self.git.remote())
            && (scope != self.git.owner || self.git_gate() != self.git.gate)
        {
            self.refresh_file_git(cx);
        }
    }

    /// 需要定时读取的远程项目：没有文件监听，只在能读且面板打开时轮询。
    pub(crate) fn polled_git_root(&self) -> Option<PathBuf> {
        if !self.git_panel_open() || self.git_gate().is_some() {
            return None;
        }
        Some(self.remote_scope()?.path())
    }

    /// 打开工作区文件。对方读不了时说明原因，不能落到本机的同名文件。
    fn open_working_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(issue) = self.files_gate() {
            self.show(issue.message(self), cx);
            return;
        }
        self.open_document(path, cx);
    }

    fn view_change(&mut self, change: Change, cx: &mut Context<Self>) {
        if change.group == Group::Untracked {
            self.open_working_file(change.path, cx);
            return;
        }
        self.open_change_tab(change, cx);
    }

    fn open_change_tab(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some((owner, root)) = self.work_scope() else {
            return;
        };
        let group = match change.group {
            Group::Staged => DiffGroup::Staged,
            Group::Working => DiffGroup::Working,
            Group::Untracked => {
                self.open_working_file(change.path, cx);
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
        if !self.in_work_scope(key.project, &key.root) {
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
        let remote = self.remote_scope().is_some();
        match fault {
            Fault::MissingGit if remote => self.t(
                "对方电脑上找不到 Git，请在那台电脑安装 Git 并加入 PATH",
                "Git was not found on the remote computer. Install it there and add it to PATH.",
            ),
            Fault::NoRepository if remote => self.t(
                "对方的这个项目不在 Git 仓库中",
                "This remote project is not in a Git repository",
            ),
            Fault::Identity if remote => self.t(
                "请先在对方电脑的这个仓库里配置 Git user.name 和 user.email。",
                "Set Git user.name and user.email locally in this repository on the remote computer first.",
            ),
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
            Fault::Offline => self.t(
                "远程主机未连接，连上后会自动重新读取",
                "The remote computer is not connected. Changes reload once it is back.",
            ),
            Fault::ReadOnly => self.t(
                "对方只允许这台电脑观看。要修改，请在对方的「局域网远程」里改为可控制。",
                "This computer is view-only. Allow control in LAN Remote on the remote computer to make changes.",
            ),
            Fault::Unsupported => self.t(
                "对方的「局域网远程」插件版本较旧，不支持 Git，请先在对方电脑上更新",
                "Update the LAN Remote plugin on the remote computer to use Git",
            ),
            Fault::Unshared => self.t(
                "对方已不再共享这个项目，或已取消这台电脑的授权",
                "The remote computer no longer shares this project with this computer",
            ),
            Fault::BranchScope => self.t(
                "共享的项目不是仓库根目录，切换分支会改动项目以外的文件，请在对方电脑上操作",
                "The shared project is not the repository root. Change branches on the remote computer.",
            ),
            Fault::BranchName => self.t("分支名无效", "Invalid branch name"),
            Fault::BranchExists => self.t(
                "已有同名分支（不区分大小写）",
                "A branch with this name already exists (case-insensitive)",
            ),
            Fault::SwitchFailed => self.t(
                "没有切换：会覆盖未提交或未跟踪的文件，或当前提交不属于任何分支。请先提交或移走这些文件。",
                "Not switched: files would be overwritten, or the current commit belongs to no branch. Commit or move them first.",
            ),
            Fault::Discard => self.t(
                "没能恢复文件，请检查对方电脑上的文件权限和占用",
                "Could not restore the file. Check its permissions and locks on the remote computer.",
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
                                    ui.open_working_file(detail.change.path.clone(), cx);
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
    fn status_only_marks_files_of_its_own_project() {
        let mut data = Snapshot::default();
        data.marks.insert("src/a.rs".into(), "M");
        data.items.push(reader::Item::File(Change {
            path: "src/a.rs".into(),
            group: Group::Working,
            mark: "M",
            stats: reader::LineStats::Unavailable,
        }));
        let folders = folder_marks(&data);
        let mut panel = GitPanel::default();
        panel.accept_status(Ok(data), folders);
        let local = Path::new("local");
        panel.owner = Some((1, local.into()));
        assert!(panel.can_diff(local, Path::new("src/a.rs")));
        assert_eq!(panel.mark(local, Path::new("src")), Some("M"));
        let place = crate::remote::place::Place {
            plugin_id: "p".into(),
            host_id: "h".into(),
            project_id: "x".into(),
            rel: String::new(),
        };
        let remote = place.path();
        panel.owner = Some((0, remote.clone()));
        assert!(!panel.can_diff(local, Path::new("src/a.rs")));
        assert_eq!(panel.mark(local, Path::new("src/a.rs")), None);
        assert_eq!(panel.mark(local, Path::new("src")), None);
        assert!(panel.can_diff(&remote, Path::new("src/a.rs")));
        assert_eq!(panel.mark(&remote, Path::new("src")), Some("M"));
        assert!(panel.status().is_some());
    }

    #[test]
    fn unavailable_remote_projects_are_explained_without_a_call() {
        let host = |state: &str, features: &[&str]| -> RemoteHost {
            serde_json::from_value(serde_json::json!({
                "hostId": "h", "label": "B", "endpointHint": "", "state": state,
                "os": "windows", "arch": "x64", "fingerprintShort": "",
                "features": features,
            }))
            .unwrap()
        };
        let online = host("online", &["git.v1"]);
        assert_eq!(remote_gate(Some(&online), true), None);
        assert_eq!(remote_gate(Some(&online), false), Some(Fault::Unshared));
        let old = host("online", &[]);
        assert_eq!(remote_gate(Some(&old), true), Some(Fault::Unsupported));
        let offline = host("offline", &["git.v1"]);
        assert_eq!(remote_gate(Some(&offline), true), Some(Fault::Offline));
        assert_eq!(remote_gate(None, false), Some(Fault::Offline));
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
        let root = Path::new("root");
        panel.owner = Some((1, root.into()));
        assert!(panel.accept_status(Ok(data), folders));
        assert_eq!(panel.file_change(root, path), Some(&change));
        assert_eq!(panel.mark(root, Path::new("src")), Some("M"));
        panel.detail = Some(Detail {
            change: change.clone(),
            data: None,
        });
        assert!(!panel.accept_status(Ok(status()), HashMap::new()));
        assert_eq!(panel.mark(root, Path::new("src")), Some("M"));
        assert!(panel.accept_status(Ok(Snapshot::default()), HashMap::new()));
        assert_eq!(panel.mark(root, Path::new("src")), None);
        assert_eq!(panel.detail.as_ref().unwrap().change, change);
        assert!(panel.accept_status(Err(Fault::NoRepository), HashMap::new()));
        assert!(!panel.accept_status(Err(Fault::NoRepository), HashMap::new()));
    }
}
