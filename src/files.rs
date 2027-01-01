mod batch;
mod clipboard;
mod mutations;
pub(crate) use batch::Replacements;
mod commands;
mod controls;
mod menu;
pub(crate) use commands::Selection;
pub(crate) use menu::FileMenu;
mod code_view;
mod drag;
pub(crate) use drag::FileDrag;
mod diff;
mod editing;
mod editor;
mod encoding;
mod layout;
pub(crate) use layout::fit as fit_code_row;
pub(crate) mod lexer;
mod markdown;
pub(crate) mod markdown_blocks;
mod overview;
mod pane;
use diff::DiffTab;
pub(crate) use diff::{DiffGroup, DiffKey};
mod picture;
mod remote;
mod residency;
mod search;
mod sync;
mod tab_menu;
mod watch;
pub(crate) use tab_menu::{CloseDocuments, DocumentMenu};
mod syntax;
mod terminal_link;
pub(crate) use syntax::code_text;
mod icons;
pub(crate) use icons::git_badge;
pub(crate) mod ignore;
mod operations;
mod paths;
pub(crate) mod text_buffer;
mod transfer;

use controls::FileEdit;
use operations::Action;
pub(crate) use operations::allowed_name;
#[cfg(windows)]
pub(crate) use operations::pin_parents;

use std::{
    fs,
    io::{self, Read},
    ops::Range,
    path::{Component, Path, PathBuf},
};

use gpui::{
    AppContext, ClipboardItem, Context, Div, FontWeight, UniformListScrollHandle, prelude::*, px,
    rgb, uniform_list,
};

use crate::{
    remote::place::{Place, is_remote},
    style::{CHEVRON, DOWN, FILE, FOLDER, REFRESH, Theme, col, icon, row, symbols, text},
    workspace::Workspace,
};

const MAX_CHILDREN: usize = 2_000;
const MAX_ROWS: usize = 10_000;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_LINES: usize = 20_000;
const MAX_LINE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Issue {
    Unavailable,
    Outside,
    Unsupported,
    Encoding,
    ImageLarge,
    Large,
    LongLine,
    TooMany,
    InvalidName,
    Conflict,
    Duplicate,
    SamePath,
    Clipboard,
    ReplaceFailed,
    WriteFailed,
    Changed,
    Unsaved,
    Offline,
    ReadOnly,
    Outdated,
    Unshared,
    NoTrash,
    RemoteFailed,
}

impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

impl Issue {
    pub(crate) fn message(self, ui: &Workspace) -> &'static str {
        match self {
            Self::Offline => ui.t("对方主机已离线", "The remote host is offline"),
            Self::ReadOnly => ui.t(
                "对方只允许查看，不能更改",
                "The remote host only allows viewing",
            ),
            Self::Outdated => ui.t(
                "对方版本不支持文件，请更新对方的局域网远程插件",
                "The remote version has no file support. Update its LAN Remote plugin.",
            ),
            Self::Unshared => ui.t(
                "对方未共享此项目，或已撤销授权",
                "This project is not shared, or access was revoked",
            ),
            Self::NoTrash => ui.t(
                "对方系统不支持移到回收站，未删除",
                "The remote system cannot use Trash. Nothing was deleted.",
            ),
            Self::RemoteFailed => ui.t(
                "远程操作未完成，请刷新后重试",
                "The remote operation did not finish. Refresh and retry.",
            ),
            Self::Changed => ui.t(
                "原文件已变化，未覆盖。请复制草稿后再重载。",
                "File changed. Copy your draft before reloading.",
            ),
            Self::Unsaved => ui.t(
                "请先处理此路径下未保存的编辑。",
                "Save or discard edits under this path first.",
            ),
            Self::InvalidName => ui.t(
                "名称无效、已保留或包含路径",
                "Invalid, reserved or non-local name",
            ),
            Self::Duplicate => ui.t(
                "本批有多个同名目标，已跳过",
                "Multiple items would use the same name",
            ),
            Self::SamePath => ui.t("不能将文件复制到自身", "Cannot copy an item onto itself"),
            Self::Clipboard => ui.t(
                "剪贴板已变化或正忙，请重新粘贴",
                "Clipboard changed or busy. Paste again.",
            ),
            Self::Conflict => ui.t(
                "同名项目已存在，不会覆盖",
                "Already exists. Nothing was overwritten.",
            ),
            Self::ReplaceFailed => ui.t(
                "替换失败，旧内容已移至回收站，可从中恢复",
                "Replacement failed. Restore the previous item from Trash.",
            ),
            Self::WriteFailed => ui.t(
                "无法更改，请检查权限及文件占用",
                "Cannot change this item. Check access and open files.",
            ),
            Self::Unavailable => ui.t(
                "无法读取，路径已变更或无权访问",
                "Missing path or access denied",
            ),
            Self::Outside => ui.t(
                "不访问链接或项目外路径",
                "Links and paths outside the project are excluded",
            ),
            Self::Unsupported => ui.t(
                "无法识别编码或预览此文件",
                "Unsupported encoding or file format",
            ),
            Self::Encoding => ui.t(
                "原编码无法无损保存这些字符，未覆盖文件",
                "The original encoding cannot represent this text. File unchanged.",
            ),
            Self::ImageLarge => ui.t(
                "图片上限为 5 MiB、1200 万像素",
                "Image limit: 5 MiB or 12 megapixels",
            ),
            Self::Large => ui.t(
                "编辑上限为 1 MiB、2 万行",
                "Editor limit: 1 MiB or 20,000 lines",
            ),
            Self::LongLine => ui.t(
                "单行超过 4 KiB，无法编辑",
                "Line exceeds the 4 KiB editor limit",
            ),
            Self::TooMany => ui.t(
                "已达文件树上限，请先折叠其他目录",
                "Collapse another folder to show more files",
            ),
        }
    }
}

pub(crate) fn external_open_label(path: &Path) -> Option<(&'static str, &'static str)> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "html" | "htm" => Some(("浏览器预览", "Preview in browser")),
        "pdf" | "doc" | "docx" | "xls" | "xlsx" => {
            Some(("用默认程序打开", "Open with default app"))
        }
        _ => None,
    }
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junction 等重解析点不一定被识别成符号链接。
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// Git 变更项也可直接请求预览，不能假定相对路径来自已经枚举的目录。
fn resolve(root: &Path, relative: &Path) -> Result<PathBuf, Issue> {
    resolve_existing(root, relative)?.ok_or(Issue::Unavailable)
}

// A missing component is not equivalent to a permission error or a rejected link.
// Only a confirmed deletion may close a clean tab during a background refresh.
fn resolve_existing(root: &Path, relative: &Path) -> Result<Option<PathBuf>, Issue> {
    let root = operations::checked_root(root)?;
    let mut target = root.clone();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(Issue::Outside);
        };
        if !allowed_name(name) {
            return Err(Issue::Outside);
        }
        target.push(name);
        match target.symlink_metadata() {
            Ok(meta) if is_link(&meta) => return Err(Issue::Outside),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let path = target.canonicalize()?;
    if !path.starts_with(&root)
        || path.strip_prefix(&root).is_ok_and(|p| {
            p.components()
                .any(|c| matches!(c,Component::Normal(name) if !allowed_name(name)))
        })
    {
        return Err(Issue::Outside);
    }
    Ok(Some(path))
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Entry {
    relative: PathBuf,
    name: String,
    depth: usize,
    folder: bool,
    expanded: bool,
}

struct Listing {
    entries: Vec<Entry>,
    limited: bool,
}

fn list_folder(root: &Path, relative: &Path) -> Result<Listing, Issue> {
    if let Some(place) = Place::parse(root) {
        return remote::list(&place, relative);
    }
    let dir = resolve(root, relative)?;
    // 发行版没有 GNU find 时退回 UNC 枚举。
    if crate::wsl::unc(&dir).is_some()
        && let Ok(found) = crate::wsl::children(&dir)
    {
        return Ok(wsl_listing(relative, found));
    }
    let mut entries = Vec::new();
    let mut limited = false;
    for (i, item) in fs::read_dir(dir)?.enumerate() {
        if i == MAX_CHILDREN {
            limited = true;
            break;
        }
        let item = item?;
        let name = item.file_name();
        if !allowed_name(&name) {
            continue;
        }
        let Ok(meta) = item.metadata() else {
            limited = true;
            continue;
        };
        if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            continue;
        }
        entries.push(Entry {
            relative: relative.join(&name),
            name: name.to_string_lossy().into_owned(),
            depth: relative.components().count(),
            folder: meta.is_dir(),
            expanded: false,
        });
    }
    entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    Ok(Listing { entries, limited })
}

fn wsl_listing(relative: &Path, (found, partial): (Vec<(bool, String)>, bool)) -> Listing {
    let limited = partial || found.len() > MAX_CHILDREN;
    let mut entries: Vec<_> = found
        .into_iter()
        .take(MAX_CHILDREN)
        .filter(|(_, name)| allowed_name(name.as_ref()))
        .map(|(folder, name)| Entry {
            relative: relative.join(&name),
            name,
            depth: relative.components().count(),
            folder,
            expanded: false,
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    Listing { entries, limited }
}

// Read a single-child chain as one expansion. Never fold the project root,
// a partial listing or a generated/vendor directory into its parent.
fn read_branch(root: &Path, parent: &Path) -> Result<(PathBuf, Listing), Issue> {
    let mut leaf = parent.to_owned();
    let mut listing = list_folder(root, &leaf)?;
    if !parent.as_os_str().is_empty() {
        for _ in 0..64 {
            let [child] = listing.entries.as_slice() else {
                break;
            };
            if listing.limited || !child.folder || ignore::collapsed(&child.name) {
                break;
            }
            let Ok(next) = list_folder(root, &child.relative) else {
                break;
            };
            leaf.clone_from(&child.relative);
            listing = next;
        }
    }
    Ok((leaf, listing))
}

fn read_text(root: &Path, relative: &Path) -> Result<text_buffer::Snapshot, Issue> {
    let snapshot = match Place::parse(root) {
        Some(place) => {
            let (stamp, bytes) = remote::read(&place, relative, MAX_BYTES)?;
            text_buffer::Snapshot::decode(stamp, bytes)?
        }
        None => text_buffer::Snapshot::read(&resolve(root, relative)?)?,
    };
    text_buffer::validate(&snapshot.raw)?;
    Ok(snapshot)
}

struct Request {
    serial: u64,
    project: u64,
    root: PathBuf,
    relative: PathBuf,
}

impl Request {
    fn matches(&self, serial: u64, scope: Option<(u64, PathBuf)>) -> bool {
        serial == self.serial
            && scope.is_some_and(|(project, root)| project == self.project && root == self.root)
    }
}

type ListingResult = Result<(PathBuf, Listing, Option<ignore::Rules>), Issue>;

#[derive(Default)]
pub(crate) struct Files {
    pub(crate) sidebar: bool,
    monitor: watch::Monitor,
    zoom: Option<u8>,
    drafts: std::collections::BTreeMap<editor::Key, pane::Document>,
    diff_tabs: std::collections::BTreeMap<DiffKey, DiffTab>,
    pub(crate) active_diff: Option<DiffKey>,
    next_diff_request: u64,
    preview: Option<markdown::Preview>,
    active_draft: Option<editor::Key>,
    focused: bool,
    editor: Option<FileEdit>,
    writing: bool,
    batch_owner: std::sync::Arc<()>,
    project: Option<u64>,
    /// 远程项目编号都是 0，要连同目录一起区分。
    root: Option<PathBuf>,
    gate: Option<Issue>,
    serial: u64,
    sender: Option<async_channel::Sender<Request>>,
    pending: Option<PathBuf>,
    error: Option<Issue>,
    tree: Vec<Entry>,
    rules: ignore::Rules,
    marked: std::collections::BTreeSet<PathBuf>,
    clipboard: Option<commands::FileClipboard>,
    selected: Option<PathBuf>,
    pub(crate) typing: bool,
    pub(crate) loading_document: bool,
    open_serial: u64,
    tab_scroll: gpui::ScrollHandle,
    tree_scroll: UniformListScrollHandle,
}

impl Files {
    pub(crate) fn shortcut_target(&self, project: u64) -> Option<(&Path, bool)> {
        if self.project != Some(project) || !self.focused || self.editor.is_some() || self.writing {
            return None;
        }
        let Some(path) = self.selected.as_deref() else {
            return Some((Path::new(""), true));
        };
        let entry = self.tree.iter().find(|entry| entry.relative == path)?;
        Some((path, entry.folder))
    }

    fn owns(&self, project: u64, root: &Path) -> bool {
        self.project == Some(project) && self.root.as_deref() == Some(root)
    }

    fn reset(&mut self, scope: Option<(u64, PathBuf)>) {
        let (project, root) = scope.unzip();
        let same = |id: u64, at: &Path| Some(id) == project && Some(at) == root.as_deref();
        let remote = root.as_deref().is_some_and(is_remote);
        *self = Self {
            sidebar: self.sidebar,
            monitor: std::mem::take(&mut self.monitor),
            zoom: self.zoom,
            preview: self.preview.take().filter(|_| {
                self.active_draft
                    .as_ref()
                    .is_some_and(|k| same(k.project, &k.root))
            }),
            typing: self.typing
                && (self
                    .active_draft
                    .as_ref()
                    .is_some_and(|k| same(k.project, &k.root))
                    || self
                        .active_diff
                        .as_ref()
                        .is_some_and(|k| same(k.project, &k.root))),
            active_draft: self
                .active_draft
                .take()
                .filter(|key| same(key.project, &key.root)),
            // 本机与远程标签来回切换不丢已打开的差异，只在换本机项目时清掉上一个项目的。
            diff_tabs: std::mem::take(&mut self.diff_tabs)
                .into_iter()
                .filter(|(key, _)| remote || is_remote(&key.root) || Some(key.project) == project)
                .collect(),
            active_diff: self
                .active_diff
                .take()
                .filter(|key| same(key.project, &key.root)),
            next_diff_request: self.next_diff_request,
            tab_scroll: self.tab_scroll.clone(),
            open_serial: self.open_serial + 1,
            clipboard: self
                .clipboard
                .take()
                .filter(|clip| Some(clip.source.project) == project),
            project,
            root: root.clone(),
            drafts: std::mem::take(&mut self.drafts),
            serial: self.serial + 1,
            sender: self.sender.take(),
            ..Self::default()
        };
        self.reclaim_documents();
    }

    fn collapse(&mut self, index: usize) {
        self.tree[index].expanded = false;
        let children = self.tree[index + 1..]
            .iter()
            .take_while(|e| e.relative.starts_with(&self.tree[index].relative))
            .count();
        for entry in self.tree.drain(index + 1..index + 1 + children) {
            self.marked.remove(&entry.relative);
        }
    }

    fn add_entries(
        &mut self,
        parent: &Path,
        leaf: &Path,
        mut entries: Vec<Entry>,
    ) -> Result<(), Issue> {
        if self.tree.len() + entries.len() > MAX_ROWS {
            return Err(Issue::TooMany);
        }
        if parent.as_os_str().is_empty() {
            self.tree = entries;
        } else if let Some(index) = self.tree.iter().position(|e| e.relative == parent) {
            let entry = &mut self.tree[index];
            if leaf != parent {
                let suffix = leaf.strip_prefix(parent).map_err(|_| Issue::Outside)?;
                for part in suffix {
                    entry.name.push('/');
                    entry.name.push_str(&part.to_string_lossy());
                }
                entry.relative = leaf.to_owned();
                if self.selected.as_deref() == Some(parent) {
                    self.selected = Some(leaf.to_owned());
                }
                if self.marked.remove(parent) {
                    self.marked.insert(leaf.to_owned());
                }
            }
            for child in &mut entries {
                child.depth = entry.depth + 1;
            }
            entry.expanded = !entries.is_empty();
            self.tree.splice(index + 1..index + 1, entries);
        }
        Ok(())
    }
}

impl Workspace {
    pub(crate) fn sidebar_files_visible(&self) -> bool {
        let layout = self.prefs.workspace_layout;
        self.files.sidebar
            && self.page == crate::workspace::Page::Desk
            && self.work_scope().is_some()
            && !self.immersive
            && !layout.sidebar_hidden
            && layout.sidebar_collapsed != Some(true)
    }

    pub(crate) fn open_sidebar_files(&mut self, id: u64, cx: &mut Context<Self>) {
        self.prefs.workspace_layout.sidebar_hidden = false;
        self.prefs.workspace_layout.sidebar_collapsed = Some(false);
        if self.prefs.panel == Some(crate::model::Panel::Files) {
            self.prefs.panel = None;
        }
        self.files.sidebar = true;
        self.choose(id, cx);
    }

    fn close_file_tree(&mut self, cx: &mut Context<Self>) {
        if self.files.sidebar {
            self.files.sidebar = false;
            self.reset_input();
            cx.notify();
        } else {
            self.toggle_panel(crate::model::Panel::Files, cx);
        }
        self.files.typing = self.file_pane_visible();
    }

    pub(crate) fn load_files(&mut self, cx: &mut Context<Self>) {
        self.files.reset(self.work_scope());
        self.files.gate = self.files_gate();
        self.read_files(PathBuf::new(), cx);
    }

    /// 标签、固定的远程项目或主机状态变化后让文件树跟上。本机项目之间的切换由 `reload_panel` 负责。
    fn sync_file_scope(&mut self, cx: &mut Context<Self>) {
        let scope = self.work_scope();
        let remote = [
            &self.files.root,
            &scope.as_ref().map(|(_, root)| root.clone()),
        ]
        .into_iter()
        .any(|root| root.as_deref().is_some_and(is_remote));
        let moved = match &scope {
            Some((project, root)) => !self.files.owns(*project, root),
            None => self.files.project.is_some(),
        };
        let gate = self.files_gate();
        if !remote || (!moved && gate == self.files.gate) {
            return;
        }
        if self.files.sidebar || self.prefs.panel == Some(crate::model::Panel::Files) {
            self.load_files(cx);
        } else {
            self.files.reset(scope);
            self.files.gate = gate;
            cx.notify();
        }
    }

    fn read_files(&mut self, relative: PathBuf, cx: &mut Context<Self>) {
        let Some((project, root)) = self.work_scope() else {
            cx.notify();
            return;
        };
        if let Some(issue) = self.files_gate() {
            self.files.error = Some(issue);
            cx.notify();
            return;
        }
        // 最多一个进行中的读取和一个最新请求，快速切换项目不积累后台任务。
        let sender = self.files.sender.get_or_insert_with(|| {
            let (sender, receiver) = async_channel::bounded::<Request>(1);
            cx.spawn(async move |this, cx| {
                while let Ok(job) = receiver.recv().await {
                    let result = cx
                        .background_spawn(async move {
                            let content =
                                read_branch(&job.root, &job.relative).map(|(leaf, listing)| {
                                    let rules = job
                                        .relative
                                        .as_os_str()
                                        .is_empty()
                                        .then(|| ignore::Rules::load(&job.root));
                                    (leaf, listing, rules)
                                });
                            (job, content)
                        })
                        .await;
                    if this
                        .update(cx, |ui, cx| ui.accept_files(result.0, result.1, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            sender
        });
        self.files.serial += 1;
        self.files.pending = Some(relative.clone());
        self.files.error = None;
        if sender
            .force_send(Request {
                serial: self.files.serial,
                project,
                root,
                relative,
            })
            .is_err()
        {
            self.files.pending = None;
            self.files.error = Some(Issue::Unavailable);
            self.files.sender = None;
        }
        cx.notify();
    }

    fn accept_files(&mut self, job: Request, result: ListingResult, cx: &mut Context<Self>) {
        if !job.matches(self.files.serial, self.work_scope()) {
            return;
        }
        self.files.pending = None;
        match result {
            Ok((leaf, listing, rules)) => {
                if let Some(rules) = rules {
                    self.files.rules = rules;
                }
                let empty = listing.entries.is_empty();
                if let Err(issue) = self
                    .files
                    .add_entries(&job.relative, &leaf, listing.entries)
                {
                    self.show(issue.message(self), cx);
                } else if listing.limited {
                    self.show(
                        self.t(
                            "仅显示部分条目，每层最多读取 2,000 项",
                            "Partial listing: up to 2,000 entries per folder",
                        ),
                        cx,
                    );
                } else if empty && !job.relative.as_os_str().is_empty() {
                    self.show(
                        self.t(
                            "文件夹中没有可显示的项目",
                            "No visible entries in this folder",
                        ),
                        cx,
                    );
                }
            }
            Err(e) if !job.relative.as_os_str().is_empty() => {
                self.show(e.message(self), cx);
            }
            Err(e) => self.files.error = Some(e),
        }
        cx.notify();
    }

    fn choose_entry(&mut self, relative: &Path, cx: &mut Context<Self>) {
        if self.files.writing {
            return;
        }
        let Some(index) = self.files.tree.iter().position(|e| e.relative == relative) else {
            return;
        };
        self.reset_input();
        self.files.marked.clear();
        self.files.selected = Some(relative.to_owned());
        self.files.focused = true;
        let entry = &self.files.tree[index];
        if !entry.folder {
            self.open_document(relative.to_owned(), cx);
        } else if entry.expanded {
            self.files.serial += 1;
            self.files.pending = None;
            self.files.collapse(index);
            cx.notify();
        } else {
            self.read_files(relative.to_owned(), cx);
        }
    }

    fn tree_row(
        &self,
        entry: &Entry,
        can_drag: bool,
        group: Option<&FileDrag>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let path = entry.relative.clone();
        let rename = self.inline_rename(&path, p, cx);
        let renaming = rename.is_some();
        let depth = entry.depth;
        let mark = if self.files.unsaved_below(&path) {
            Some("*")
        } else {
            self.files
                .root
                .as_deref()
                .and_then(|root| self.git.mark(root, &path))
        };
        let selected =
            self.files.selected.as_ref() == Some(&path) || self.files.marked.contains(&path);
        let context = path.clone();
        let pressed = path.clone();
        let folder = entry.folder;
        let dim = self.dim_entry(entry);
        let pending = self.files.pending.as_ref() == Some(&path);
        let item = row()
            .id(format!("tree:{:?}:{}", self.files.project, path.display()))
            .group("entry")
            .w_full()
            .h(px(crate::dock::TREE_ROW))
            .pl(px(
                crate::dock::tree_indent(depth) - if selected { 2. } else { 0. }
            ))
            .pr(px(5.))
            .gap(px(5.))
            .rounded_sm()
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(rgb(crate::settings::mix(p.bg, p.accent, 26)))
                    .border_l_2()
                    .border_color(rgb(p.accent))
            })
            .when(dim, |d| d.opacity(if selected { 0.75 } else { 0.45 }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // Preserve selected groups until release: a drag moves the
                    // group; a plain click alone eventually opens just this row.
                    let m = e.modifiers;
                    if can_drag && !selected && !m.control && !m.platform && !m.alt && !m.shift {
                        window.focus(&ui.focus, cx);
                        ui.reset_input();
                        ui.files.selected = Some(pressed.clone());
                        ui.files.marked.clear();
                        ui.files.focused = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    w.focus(&ui.focus, cx);
                    ui.open_file_menu(Some(context.clone()), folder, e.position, cx);
                }),
            )
            .when(!selected, |el| {
                el.hover(move |d| {
                    d.bg(rgb(crate::settings::mix(p.bg, p.accent, 13)))
                        .opacity(if dim { 0.75 } else { 1. })
                })
            })
            .child(row().w(px(12.)).flex_none().when(entry.folder, |d| {
                let arrow = if entry.expanded { DOWN } else { CHEVRON };
                d.child(icon(arrow, 12., p.muted))
            }))
            .child(icons::entry_icon(entry))
            .when(!renaming, |el| {
                el.child(
                    text(
                        &entry.name,
                        12.,
                        mark.map_or(p.text, |m| icons::git_color(m, p)),
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .id("entry-label")
                    .when(
                        self.menu.is_none() && !self.files.naming() && !cx.has_active_drag(),
                        |label| label.tooltip(p.tree_tip(path.display().to_string())),
                    ),
                )
            })
            .children(rename)
            .when(pending, |d| d.child(text("…", 13., p.accent)))
            .when_some(mark.filter(|_| !renaming), |d, m| {
                d.child(icons::git_badge(m, self, p))
            })
            .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, w, cx| {
                w.focus(&ui.focus, cx);
                if renaming {
                    return;
                }
                let m = e.modifiers();
                let toggle = m.control || (cfg!(target_os = "macos") && m.platform);
                if toggle || m.shift {
                    ui.mark_file(&path, toggle, m.shift, cx);
                } else {
                    ui.choose_entry(&path, cx);
                }
            }));
        let item = item.when(can_drag, |el| self.file_drag_source(el, entry, group, p));
        let line = row()
            .w_full()
            .h(px(crate::dock::TREE_ROW))
            .px(px(4.))
            .child(item);
        self.file_drop_zone(line, Some(entry), p, cx)
    }

    pub(crate) fn files_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let panel = col().flex_1().min_w_0().min_h_0().overflow_hidden();
        let Some((_, root)) = self.work_scope() else {
            return panel.child(p.panel_message(
                FOLDER,
                self.t("请先打开项目", "Open a project first"),
                p.muted,
            ));
        };
        // 虚拟路径不给用户看，对方目录两种分隔符都可能出现。
        let target = self.work_scope_path();
        let title = target
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or(&target)
            .to_owned();
        let name = self.work_scope_name().unwrap_or_else(|| title.clone());
        let selected = self
            .files
            .marked
            .len()
            .max(usize::from(self.files.selected.is_some()));
        let folder = (!is_remote(&root)).then_some(root);
        let busy = self.files.writing || self.files.loading_document;
        let subtitle = if busy {
            self.t("正在处理文件…", "Working…")
        } else {
            &title
        };
        let header = p
            .panel_header()
            .h(px(44.))
            .child(row().flex_none().child(p.symbol(symbols::FILES, 16.)))
            .child(
                col()
                    .id("file-target")
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(name, 12., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                        if event.click_count() == 2
                            && let Some(folder) = &folder
                        {
                            cx.open_with_system(folder);
                        }
                    }))
                    .child(
                        row()
                            .gap(px(5.))
                            .min_w_0()
                            .child(text(subtitle, 10., p.muted).min_w_0().truncate())
                            .when(!busy && selected > 0, |r| {
                                r.child(
                                    text(
                                        if matches!(self.lang(), crate::model::Language::Chinese) {
                                            format!("已选中 {selected} 项")
                                        } else {
                                            format!("{selected} selected")
                                        },
                                        10.,
                                        p.sub,
                                    )
                                    .flex_none(),
                                )
                            }),
                    )
                    .tooltip(p.tip(target)),
            )
            .child(self.file_search_button(p, cx))
            .child(
                p.icon_button("file-reload", REFRESH)
                    .size(px(24.))
                    .tooltip(p.tip(self.t("刷新", "Refresh")))
                    .when(!self.files.writing, |button| {
                        button.on_click(cx.listener(|ui, _, _, cx| {
                            ui.refresh_files_now(cx);
                        }))
                    }),
            )
            .child(
                p.icon_button("file-panel-close", crate::style::CROSS)
                    .size(px(24.))
                    .tooltip(p.tip(if self.files.sidebar {
                        self.t("返回项目树", "Back to projects")
                    } else {
                        self.t("关闭文件面板", "Close files panel")
                    }))
                    .on_click(cx.listener(|ui, _, _, cx| ui.close_file_tree(cx))),
            );
        let mut panel = panel.child(header);
        if let Some(edit) = &self.files.editor {
            if matches!(edit.action, Action::Search) {
                return panel
                    .child(self.file_search(edit, p, cx))
                    .child(self.file_results(edit, p, cx));
            }
            if matches!(edit.action, Action::Rename(_))
                && let Some(issue) = edit.error
            {
                panel = panel.child(text(issue.message(self), 12., p.red).px(px(8.)));
            }
        }
        if let Some(e) = self.files.error {
            return panel.child(p.panel_message(FILE, e.message(self), p.red));
        }
        let tree = col()
            .flex_1()
            .min_h_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|ui, _, window, cx| {
                    if !ui.files.writing && !ui.files.naming() {
                        window.focus(&ui.focus, cx);
                        ui.reset_input();
                        ui.files.selected = None;
                        ui.files.marked.clear();
                        ui.files.focused = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|ui, e: &gpui::MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    w.focus(&ui.focus, cx);
                    ui.open_file_menu(None, true, e.position, cx);
                }),
            );
        let tree = self.file_drop_zone(tree, None, p, cx);
        if self.files.tree.is_empty() {
            let msg = if self.files.pending.is_some() {
                self.t("正在读取…", "Loading…")
            } else {
                self.t("没有可显示的条目", "No visible entries")
            };
            let glyph = if self.files.pending.is_some() {
                REFRESH
            } else {
                FOLDER
            };
            return panel.child(tree.child(p.panel_message(glyph, msg, p.muted)));
        }
        panel.child(
            tree.child(
                uniform_list(
                    "file-tree",
                    self.files.tree.len(),
                    cx.processor(move |ui, range: Range<usize>, window, cx| {
                        let m = window.modifiers();
                        let can_drag = ui.files_draggable()
                            && !cx.has_active_drag()
                            && !m.control
                            && !m.platform
                            && !m.alt;
                        let group = can_drag.then(|| ui.file_drag_selection()).flatten();
                        range
                            .filter_map(|i| {
                                ui.files
                                    .tree
                                    .get(i)
                                    .map(|e| ui.tree_row(e, can_drag, group.as_ref(), p, cx))
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.files.tree_scroll)
                .flex_1()
                .min_h_0(),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_open_actions_are_limited_to_supported_document_extensions() {
        for path in ["page.html", "page.HTM"] {
            assert_eq!(
                external_open_label(Path::new(path)),
                Some(("浏览器预览", "Preview in browser"))
            );
        }
        for path in [
            "paper.pdf",
            "letter.doc",
            "letter.docx",
            "data.xls",
            "data.xlsx",
        ] {
            assert_eq!(
                external_open_label(Path::new(path)),
                Some(("用默认程序打开", "Open with default app"))
            );
        }
        for path in ["source.rs", "image.png", "no-extension"] {
            assert_eq!(external_open_label(Path::new(path)), None);
        }
    }

    #[test]
    fn compact_branch_uses_the_leaf_for_actions_and_retains_real_depth_on_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let root = Path::new("");
        let src = Path::new("src");
        let leaf = src.join("nested").join("deep");
        fs::create_dir_all(dir.join(&leaf).join("target")).unwrap();
        fs::create_dir_all(dir.join(&leaf).join("target/private")).unwrap();
        let mut tree = Files::default();
        let (parent, list) = read_branch(dir, root).unwrap();
        assert_eq!(parent, root);
        tree.add_entries(root, &parent, list.entries).unwrap();
        tree.selected = Some(src.to_owned());
        let (expanded, list) = read_branch(dir, src).unwrap();
        assert_eq!(expanded, leaf);
        tree.add_entries(src, &expanded, list.entries).unwrap();
        assert_eq!(tree.tree[0].name, "src/nested/deep");
        assert_eq!(tree.selected_paths(), vec![leaf.clone()]);
        assert_eq!(tree.tree[1].relative, leaf.join("target"));
        assert_eq!(tree.tree[1].depth, 1);
        tree.collapse(0);
        let (expanded, list) = read_branch(dir, &leaf).unwrap();
        tree.add_entries(&leaf, &expanded, list.entries).unwrap();
        assert_eq!(tree.tree[0].name, "src/nested/deep");
        assert_eq!(tree.tree[1].depth, 1);
    }

    #[test]
    fn folders_are_lazy_sorted_and_collapse_only_their_descendants() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(dir.join(".git"), "worktree link").unwrap();
        fs::write(dir.join("src.txt"), "").unwrap();
        fs::write(dir.join("README.md"), "").unwrap();
        let root = Path::new("");
        let src = Path::new("src");
        let mut tree = Files::default();
        tree.add_entries(root, root, list_folder(dir, root).unwrap().entries)
            .unwrap();
        let names = tree
            .tree
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["src", "README.md", "src.txt"]);
        tree.add_entries(src, src, list_folder(dir, src).unwrap().entries)
            .unwrap();
        assert!(tree.tree[0].expanded);
        assert_eq!(tree.tree[1].relative, src.join("main.rs"));
        tree.collapse(0);
        assert!(!tree.tree[0].expanded);
        assert_eq!(tree.tree.len(), 3);
        assert_eq!(tree.tree[2].name, "src.txt");
    }

    #[test]
    fn rejects_escape_metadata_and_alternate_stream_paths() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for bad in [
            "../other",
            ".git",
            ".GIT/config",
            #[cfg(not(target_os = "macos"))]
            "x:stream",
            #[cfg(not(target_os = "macos"))]
            "file.txt:stream",
        ] {
            assert_eq!(resolve(dir, Path::new(bad)), Err(Issue::Outside));
        }
        assert_eq!(resolve(dir, dir), Err(Issue::Outside));
        assert_eq!(resolve(dir, Path::new("deleted")), Err(Issue::Unavailable));
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_during_listing_and_direct_previews() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        std::os::unix::fs::symlink(dir, dir.join("cycle")).unwrap();
        assert!(list_folder(dir, Path::new("")).unwrap().entries.is_empty());
        assert_eq!(resolve(dir, Path::new("cycle/a")), Err(Issue::Outside));
    }

    #[test]
    fn handles_bom_utf8_crlf_and_empty_files_without_writing_back() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let file = Path::new("说明 文档.md");
        let input = "\u{feff}一\r\n\t二\r三";
        fs::write(dir.join(file), input).unwrap();
        let doc = read_text(dir, file).unwrap();
        assert_eq!(doc.raw, input);
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), input);
        fs::write(dir.join(file), "").unwrap();
        assert!(read_text(dir, file).unwrap().raw.is_empty());
    }

    #[test]
    fn refuses_binary_oversized_and_unbounded_preview_rows() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let file = Path::new("fixture");
        for (bytes, expected) in [
            (vec![0, 1], Issue::Unsupported),
            (vec![0xff], Issue::Unsupported),
            (vec![b'A'; MAX_BYTES + 1], Issue::Large),
            (vec![b'\n'; MAX_LINES + 1], Issue::Large),
            (vec![b'a'; MAX_LINE_BYTES + 1], Issue::LongLine),
        ] {
            fs::write(dir.join(file), bytes).unwrap();
            assert_eq!(read_text(dir, file).err(), Some(expected));
        }
    }

    #[test]
    fn refresh_navigation_and_project_switch_reject_late_reads() {
        let job = Request {
            serial: 3,
            project: 4,
            root: PathBuf::from("project"),
            relative: PathBuf::from("README.md"),
        };
        let root = job.root.as_path();
        assert!(job.matches(3, Some((4, root.into()))));
        assert!(!job.matches(4, Some((4, root.into()))));
        assert!(!job.matches(3, Some((5, root.into()))));
        assert!(!job.matches(3, Some((4, "different".into()))));
        assert!(!job.matches(3, None));
    }
}
