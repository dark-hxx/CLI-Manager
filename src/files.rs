mod commands;
mod controls;
mod menu;
pub(crate) use commands::Selection;
pub(crate) use menu::FileMenu;
mod editor;
mod syntax;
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
    AppContext, ClipboardItem, Context, Div, FontWeight, ListHorizontalSizingBehavior,
    UniformListScrollHandle, prelude::*, px, rgb, uniform_list,
};

use crate::{
    style::{
        BACK, CHEVRON, COPY, DOWN, FILE, FOLDER, PEN, REFRESH, Theme, col, icon, row, symbols, text,
    },
    workspace::Workspace,
};

const MAX_CHILDREN: usize = 2_000;
const MAX_ROWS: usize = 10_000;
const MAX_BYTES: usize = 512 * 1024;
const MAX_LINES: usize = 20_000;
const MAX_LINE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Issue {
    Unavailable,
    Outside,
    Unsupported,
    Large,
    LongLine,
    TooMany,
    InvalidName,
    Conflict,
    WriteFailed,
    Changed,
    Unsaved,
}

impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

impl Issue {
    fn message(self, ui: &Workspace) -> &'static str {
        match self {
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
            Self::Conflict => ui.t(
                "同名项目已存在，不会覆盖",
                "Already exists. Nothing was overwritten.",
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
            Self::Unsupported => ui.t("仅预览 UTF-8 文本文件", "Only UTF-8 text can be previewed"),
            Self::Large => ui.t(
                "预览上限为 512 KiB、2 万行",
                "Preview limit: 512 KiB or 20,000 lines",
            ),
            Self::LongLine => ui.t(
                "单行超过 4 KiB，无法预览",
                "Line exceeds the 4 KiB preview limit",
            ),
            Self::TooMany => ui.t(
                "已达文件树上限，请先折叠其他目录",
                "Collapse another folder to show more files",
            ),
        }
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
        if is_link(&target.symlink_metadata()?) {
            return Err(Issue::Outside);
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
    Ok(path)
}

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
    let mut entries = Vec::new();
    let mut limited = false;
    for (i, item) in fs::read_dir(resolve(root, relative)?)?.enumerate() {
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

struct Document {
    lines: Vec<String>,
    widest: Option<usize>,
    source: text_buffer::Snapshot,
}

fn read_text(root: &Path, relative: &Path) -> Result<Document, Issue> {
    let path = resolve(root, relative)?;
    let source = text_buffer::Snapshot::read(&path)?;
    let s = &source.raw;
    if s.chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err(Issue::Unsupported);
    }
    let mut lines = Vec::new();
    let mut widest = None;
    let mut columns = 0;
    let normalized = s
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    for line in normalized.lines() {
        if lines.len() == MAX_LINES {
            return Err(Issue::Large);
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(Issue::LongLine);
        }
        let line = line.replace('\t', "    ");
        let width = line
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum::<usize>();
        if width > columns {
            widest = Some(lines.len());
            columns = width;
        }
        lines.push(line);
    }
    Ok(Document {
        lines,
        widest,
        source,
    })
}

struct Request {
    serial: u64,
    project: u64,
    root: PathBuf,
    relative: PathBuf,
    preview: bool,
}

impl Request {
    fn matches(&self, serial: u64, project: Option<u64>, root: Option<&Path>) -> bool {
        serial == self.serial && project == Some(self.project) && root == Some(self.root.as_path())
    }
}

enum Content {
    Entries(PathBuf, Listing, Option<ignore::Rules>),
    Text(Document),
}

#[derive(Default)]
pub(crate) struct Files {
    pub(crate) sidebar: bool,
    drafts: std::collections::BTreeMap<editor::Key, editor::Draft>,
    active_draft: Option<editor::Key>,
    focused: bool,
    editor: Option<FileEdit>,
    writing: bool,
    project: Option<u64>,
    serial: u64,
    sender: Option<async_channel::Sender<Request>>,
    pending: Option<PathBuf>,
    error: Option<Issue>,
    tree: Vec<Entry>,
    rules: ignore::Rules,
    marked: std::collections::BTreeSet<PathBuf>,
    clipboard: Option<commands::FileClipboard>,
    selected: Option<PathBuf>,
    preview: Option<PathBuf>,
    document: Option<Document>,
    tree_scroll: UniformListScrollHandle,
    text_scroll: UniformListScrollHandle,
}

impl Files {
    pub(crate) fn shortcut_target(&self, project: u64) -> Option<(&Path, bool)> {
        if self.project != Some(project)
            || !self.focused
            || self.editor.is_some()
            || self.active_draft.is_some()
            || self.writing
        {
            return None;
        }
        if let Some(path) = self.preview.as_deref() {
            return Some((path, false));
        }
        let Some(path) = self.selected.as_deref() else {
            return Some((Path::new(""), true));
        };
        let entry = self.tree.iter().find(|entry| entry.relative == path)?;
        Some((path, entry.folder))
    }

    fn reset(&mut self, project: Option<u64>) {
        self.leave_draft();
        *self = Self {
            sidebar: self.sidebar,
            clipboard: self
                .clipboard
                .take()
                .filter(|clip| Some(clip.source.project) == project),
            project,
            drafts: std::mem::take(&mut self.drafts),
            serial: self.serial + 1,
            sender: self.sender.take(),
            ..Self::default()
        };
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
            && self.project_id().is_some()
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
    }

    pub(crate) fn load_files(&mut self, cx: &mut Context<Self>) {
        self.files.reset(self.project_id());
        self.read_files(PathBuf::new(), false, cx);
    }

    pub(crate) fn open_preview(&mut self, relative: PathBuf, cx: &mut Context<Self>) {
        self.files.leave_draft();
        self.files.blur();
        if self.files.project != self.project_id() || self.files.writing {
            self.files.reset(self.project_id());
        }
        self.files.focused = true;
        self.files.marked.clear();
        self.files.selected = Some(relative.clone());
        self.files.preview = Some(relative.clone());
        self.files.document = None;
        self.files.text_scroll = UniformListScrollHandle::new();
        if self.resume_draft(&relative, cx) {
            return;
        }
        self.read_files(relative, true, cx);
    }

    fn back_to_files(&mut self, cx: &mut Context<Self>) {
        self.files.leave_draft();
        self.files.blur();
        if self.files.tree.is_empty() {
            self.load_files(cx);
            return;
        }
        self.files.focused = true;
        self.files.serial += 1;
        self.files.preview = None;
        self.files.document = None;
        self.files.error = None;
        self.files.pending = None;
        cx.notify();
    }

    fn read_files(&mut self, relative: PathBuf, preview: bool, cx: &mut Context<Self>) {
        let (Some(project), Some(root)) =
            (self.project_id(), self.project_dir().map(Path::to_owned))
        else {
            cx.notify();
            return;
        };
        // 最多一个进行中的读取和一个最新请求，快速切换项目不积累后台任务。
        let sender = self.files.sender.get_or_insert_with(|| {
            let (sender, receiver) = async_channel::bounded::<Request>(1);
            cx.spawn(async move |this, cx| {
                while let Ok(job) = receiver.recv().await {
                    let result = cx
                        .background_spawn(async move {
                            let content = if job.preview {
                                read_text(&job.root, &job.relative).map(Content::Text)
                            } else {
                                read_branch(&job.root, &job.relative).map(|(leaf, listing)| {
                                    let rules = job
                                        .relative
                                        .as_os_str()
                                        .is_empty()
                                        .then(|| ignore::Rules::load(&job.root));
                                    Content::Entries(leaf, listing, rules)
                                })
                            };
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
                preview,
            })
            .is_err()
        {
            self.files.pending = None;
            self.files.error = Some(Issue::Unavailable);
            self.files.sender = None;
        }
        cx.notify();
    }

    fn accept_files(
        &mut self,
        job: Request,
        result: Result<Content, Issue>,
        cx: &mut Context<Self>,
    ) {
        if !job.matches(self.files.serial, self.project_id(), self.project_dir()) {
            return;
        }
        self.files.pending = None;
        match result {
            Ok(Content::Text(doc)) => self.files.document = Some(doc),
            Ok(Content::Entries(leaf, listing, rules)) => {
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
            Err(e) if !job.preview && !job.relative.as_os_str().is_empty() => {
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
            self.open_preview(relative.to_owned(), cx);
        } else if entry.expanded {
            self.files.serial += 1;
            self.files.pending = None;
            self.files.collapse(index);
            cx.notify();
        } else {
            self.read_files(relative.to_owned(), false, cx);
        }
    }

    fn copy_relative(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.copy_file_text(
            paths::relative(path),
            self.t("已复制相对路径", "Relative path copied"),
            cx,
        );
    }

    fn tree_row(&self, entry: &Entry, p: Theme, cx: &Context<Self>) -> Div {
        let path = entry.relative.clone();
        let rename = self.inline_rename(&path, p, cx);
        let renaming = rename.is_some();
        let depth = entry.depth;
        let mark = self.git.mark(&path);
        let selected =
            self.files.selected.as_ref() == Some(&path) || self.files.marked.contains(&path);
        let context = path.clone();
        let folder = entry.folder;
        let dim = self.dim_entry(entry);
        let unsaved = self.files.unsaved_below(&path);
        let pending = self.files.pending.as_ref() == Some(&path);
        let item = row()
            .id(format!("tree:{}", path.display()))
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
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
            .when(unsaved, |el| el.child(crate::style::dot(p.accent)))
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
                    .when(self.menu.is_none() && !self.files.naming(), |label| {
                        label.tooltip(p.tree_tip(path.display().to_string()))
                    }),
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
        row()
            .w_full()
            .h(px(crate::dock::TREE_ROW))
            .px(px(4.))
            .child(item)
    }

    fn preview_lines(&self, doc: &Document, p: Theme, cx: &Context<Self>) -> Div {
        if doc.lines.is_empty() {
            return text(self.t("空文件", "Empty file"), 13., p.muted).p(px(14.));
        }
        col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(rgb(p.bg))
            .child(
                uniform_list(
                    "file-preview",
                    doc.lines.len(),
                    cx.processor(move |ui, range: Range<usize>, _, _| {
                        range
                            .filter_map(|i| {
                                let line = ui.files.document.as_ref()?.lines.get(i)?;
                                Some(
                                    row()
                                        .h(px(22.))
                                        .font_family(crate::platform::CODE_FONT)
                                        .child(
                                            text((i + 1).to_string(), 11., p.muted)
                                                .text_right()
                                                .w(px(46.))
                                                .pr(px(10.))
                                                .flex_none(),
                                        )
                                        .child(
                                            text(line, 13., p.text)
                                                .whitespace_nowrap()
                                                .flex_none()
                                                .pr(px(16.)),
                                        ),
                                )
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(doc.widest)
                .track_scroll(&self.files.text_scroll)
                .size_full(),
            )
            .child(
                row()
                    .h(px(29.))
                    .px(px(12.))
                    .bg(rgb(p.rail))
                    .flex_none()
                    .justify_between()
                    .child(text(
                        self.t("只读 · UTF-8", "Read only · UTF-8"),
                        11.,
                        p.sub,
                    ))
                    .child(text(
                        format!("{} {}", doc.lines.len(), self.t("行", "lines")),
                        11.,
                        p.sub,
                    )),
            )
    }

    pub(crate) fn files_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let panel = col().flex_1().min_w_0().min_h_0().overflow_hidden();
        let Some(root) = self.project_dir() else {
            return panel.child(p.panel_message(
                FOLDER,
                self.t("请先打开项目", "Open a project first"),
                p.muted,
            ));
        };
        let preview = self.files.preview.clone();
        let title = preview
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| {
                root.file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        let target = preview
            .as_ref()
            .map(|file| root.join(file))
            .unwrap_or_else(|| root.to_owned());
        let selected = self
            .files
            .marked
            .len()
            .max(usize::from(self.files.selected.is_some()));
        let folder = root.to_owned();
        let header = p
            .panel_header()
            .when(preview.is_none(), |el| el.h(px(44.)))
            .when(preview.is_some(), |d| {
                d.child(
                    p.icon_button("file-back", BACK)
                        .tooltip(p.tip(self.t("返回文件树", "Back to files")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.back_to_files(cx))),
                )
            })
            .when(preview.is_none(), |d| {
                d.child(
                    row()
                        .w(px(25.))
                        .justify_center()
                        .flex_none()
                        .child(p.symbol(symbols::FILES, 16.)),
                )
            })
            .child(
                col()
                    .id("file-target")
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(
                            if preview.is_some() {
                                &title
                            } else {
                                self.project()
                                    .map_or(title.as_str(), |project| &project.name)
                            },
                            12.,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                    )
                    .when(preview.is_none(), |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                                if event.click_count() == 2 {
                                    cx.open_with_system(&folder);
                                }
                            }))
                            .child(
                                row()
                                    .gap(px(5.))
                                    .min_w_0()
                                    .child(text(&title, 10., p.muted).min_w_0().truncate())
                                    .when(selected > 0, |r| {
                                        r.child(
                                            text(
                                                if matches!(
                                                    self.lang(),
                                                    crate::model::Language::Chinese
                                                ) {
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
                    })
                    .tooltip(p.tip(target.display().to_string())),
            )
            .when(preview.is_none(), |d| {
                d.child(self.file_search_button(p, cx))
            })
            .when_some(preview, |d, path| {
                d.child(
                    p.icon_button("file-copy", COPY)
                        .tooltip(p.tip(self.t("复制相对路径", "Copy relative path")))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.copy_relative(&path, cx))),
                )
            })
            .when(
                self.files.document.is_some() && self.files.active_draft.is_none(),
                |el| {
                    el.child(
                        p.icon_button("edit-file-text", PEN)
                            .tooltip(p.tip(if cfg!(target_os = "macos") {
                                self.t("编辑文件  Cmd+E", "Edit file  Cmd+E")
                            } else {
                                self.t("编辑文件  Ctrl+E", "Edit file  Ctrl+E")
                            }))
                            .on_click(cx.listener(|ui, _, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.edit_file_text(cx);
                            })),
                    )
                },
            )
            .when(self.files.document.is_some(), |d| {
                d.child(
                    p.icon_button("file-reveal", FOLDER)
                        .tooltip(p.tip(if cfg!(target_os = "macos") {
                            self.t("在访达中显示", "Show in Finder")
                        } else {
                            self.t("在资源管理器中显示", "Show in Explorer")
                        }))
                        .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&target))),
                )
            })
            .when(
                !self.files.writing && self.files.active_draft.is_none(),
                |d| {
                    d.child(
                        p.icon_button("file-reload", REFRESH)
                            .size(px(24.))
                            .tooltip(p.tip(self.t("刷新", "Refresh")))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.load_git(cx);
                                if let Some(path) = ui.files.preview.clone() {
                                    ui.open_preview(path, cx);
                                } else {
                                    ui.load_files(cx);
                                }
                            })),
                    )
                },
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
        let panel = panel.child(header);
        if let Some(draft) = self.files.current_draft() {
            return panel.child(self.text_editor_panel(draft, p, cx));
        }
        let mut panel = panel;
        if self.files.preview.is_none() {
            if self.files.writing {
                panel =
                    panel.child(text(self.t("正在处理文件…", "Working…"), 11., p.sub).px(px(8.)));
            } else if let Some(clip) = self
                .files
                .clipboard
                .as_ref()
                .filter(|c| c.source.current(self))
            {
                let label = if clip.cut {
                    self.t("移动", "Move")
                } else {
                    self.t("复制", "Copy")
                };
                panel = panel.child(
                    text(format!("{label} · {}", clip.source.paths.len()), 11., p.sub).px(px(8.)),
                );
            }
            panel = panel.children(self.draft_link(p, cx));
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
        }
        if let Some(e) = self.files.error {
            return panel.child(p.panel_message(FILE, e.message(self), p.red));
        }
        if let Some(doc) = self.files.document.as_ref() {
            return panel.child(self.preview_lines(doc, p, cx));
        }
        let tree = col()
            .flex_1()
            .min_h_0()
            .when(self.files.preview.is_none(), |tree| {
                tree.on_mouse_down(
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
                )
            });
        if self.files.tree.is_empty() || self.files.preview.is_some() {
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
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|i| ui.files.tree.get(i).map(|e| ui.tree_row(e, p, cx)))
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
        assert_eq!(doc.lines, ["一", "    二", "三"]);
        assert_eq!(doc.widest, Some(1));
        assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), input);
        fs::write(dir.join(file), "").unwrap();
        assert!(read_text(dir, file).unwrap().lines.is_empty());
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
            preview: true,
        };
        let root = Some(job.root.as_path());
        assert!(job.matches(3, Some(4), root));
        assert!(!job.matches(4, Some(4), root));
        assert!(!job.matches(3, Some(5), root));
        assert!(!job.matches(3, Some(4), Some(Path::new("different"))));
        assert!(!job.matches(3, None, None));
    }
}
