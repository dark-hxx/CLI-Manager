//! Read-only Git snapshots live beside documents, never inside a Draft/Buffer.
use super::*;
use crate::style::{CODE, CROSS};
use gpui::ListHorizontalSizingBehavior;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum DiffGroup {
    Staged,
    Working,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct DiffKey {
    pub project: u64,
    pub root: PathBuf,
    pub path: PathBuf,
    pub group: DiffGroup,
}

pub(super) struct DiffTab {
    pub key: DiffKey,
    pub request: u64,
    pub status: &'static str,
    pub loading: bool,
    pub error: Option<&'static str>,
    pub lines: Vec<String>,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    pub clipped: bool,
    pub scroll: UniformListScrollHandle,
    pub visited: u64,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for DiffTab {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl DiffTab {
    fn accepts(&self, request: u64) -> bool {
        self.loading && self.request == request && !self.cancel.load(Ordering::Relaxed)
    }
}

impl Workspace {
    pub(crate) fn open_git_diff(
        &mut self,
        path: PathBuf,
        group: DiffGroup,
        mark: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Arc<AtomicBool>)> {
        let (project, root) = self.work_scope()?;
        let key = DiffKey {
            project,
            root,
            path,
            group,
        };
        self.reset_input();
        // Each patch is bounded by the reader; cap the number of resident snapshots too.
        if !self.files.diff_tabs.contains_key(&key) && self.files.diff_tabs.len() >= 16 {
            let oldest = self
                .files
                .diff_tabs
                .values()
                .min_by_key(|tab| tab.visited)
                .map(|tab| tab.key.clone());
            if let Some(oldest) = oldest {
                self.files.diff_tabs.remove(&oldest);
            }
        }
        self.files.open_serial = self.files.open_serial.wrapping_add(1);
        self.files.loading_document = false;
        self.files.preview = None;
        self.files.active_draft = None;
        self.files.active_diff = Some(key.clone());
        self.files.typing = true;
        self.files.next_diff_request = self.files.next_diff_request.wrapping_add(1);
        let request = self.files.next_diff_request;
        let visited = self.files.open_serial;
        let cancel = Arc::new(AtomicBool::default());
        let tab = self
            .files
            .diff_tabs
            .entry(key.clone())
            .or_insert_with(|| DiffTab {
                key,
                request,
                status: mark,
                loading: true,
                error: None,
                lines: Vec::new(),
                added: 0,
                removed: 0,
                binary: false,
                clipped: false,
                scroll: UniformListScrollHandle::new(),
                visited,
                cancel: cancel.clone(),
            });
        if !Arc::ptr_eq(&tab.cancel, &cancel) {
            tab.cancel.store(true, Ordering::Relaxed);
            tab.cancel = cancel.clone();
        }
        tab.request = request;
        tab.status = mark;
        tab.loading = true;
        tab.error = None;
        tab.visited = visited;
        self.reveal_focused_tab();
        cx.notify();
        Some((request, cancel))
    }

    pub(crate) fn accept_git_diff(
        &mut self,
        key: &DiffKey,
        request: u64,
        result: Result<(Vec<String>, usize, usize, bool, bool), &'static str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.in_work_scope(key.project, &key.root) {
            return false;
        }
        let Some(tab) = self.files.diff_tabs.get_mut(key) else {
            return false;
        };
        if !tab.accepts(request) {
            return false;
        }
        tab.loading = false;
        match result {
            Ok((lines, added, removed, binary, clipped)) => {
                tab.lines = lines;
                tab.added = added;
                tab.removed = removed;
                tab.binary = binary;
                tab.clipped = clipped;
                tab.error = None;
            }
            Err(error) => tab.error = Some(error),
        }
        cx.notify();
        true
    }

    pub(super) fn activate_diff(&mut self, key: DiffKey, cx: &mut Context<Self>) {
        if !self.in_work_scope(key.project, &key.root) || !self.files.diff_tabs.contains_key(&key) {
            return;
        }
        self.reset_input();
        self.files.open_serial = self.files.open_serial.wrapping_add(1);
        self.files.loading_document = false;
        self.files.active_draft = None;
        self.files.preview = None;
        self.files.typing = true;
        if let Some(tab) = self.files.diff_tabs.get_mut(&key) {
            tab.visited = self.files.open_serial;
        }
        self.files.active_diff = Some(key);
        self.reveal_focused_tab();
        cx.notify();
    }

    pub(crate) fn close_git_diff(&mut self, key: &DiffKey, cx: &mut Context<Self>) {
        let was_active = self.files.active_diff.as_ref() == Some(key);
        self.files.diff_tabs.remove(key);
        if was_active {
            self.files.active_diff = None;
            let next = self
                .files
                .diff_tabs
                .values()
                .filter(|tab| self.in_work_scope(tab.key.project, &tab.key.root))
                .max_by_key(|tab| tab.visited)
                .map(|tab| tab.key.clone());
            if let Some(next) = next {
                self.activate_diff(next, cx);
            } else {
                self.files.typing = false;
                self.resume_file_pane(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn diff_tab_pane(&self, tab: &DiffTab, p: Theme, cx: &Context<Self>) -> Div {
        let key = tab.key.clone();
        let active_key = key.clone();
        let path = key.path.display().to_string();
        let refresh_key = key.clone();
        let source_key = key.clone();
        let close_key = key.clone();
        let status = tab.status;
        let mut header = p
            .panel_header()
            .h(px(40.))
            .child(icon(CODE, 15., p.sub))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(text(path.clone(), 12., p.text).truncate())
                    .child(text(
                        match key.group {
                            DiffGroup::Staged => self.t("已暂存差异", "Staged diff"),
                            DiffGroup::Working => self.t("未暂存差异", "Unstaged diff"),
                        },
                        10.,
                        p.muted,
                    )),
            );
        let remote = crate::remote::place::is_remote(&key.root);
        if tab.status != "D" && !remote {
            header = header.child(
                p.icon_button("git-diff-source", CODE)
                    .tooltip(p.tip(self.t("打开工作区文件", "Open working file")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.open_document(source_key.path.clone(), cx);
                    })),
            );
        }
        header = header
            .child(
                p.icon_button("git-diff-refresh-tab", REFRESH)
                    .tooltip(p.tip(self.t("刷新差异", "Refresh diff")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.refresh_diff_tab(&refresh_key, status, cx);
                    })),
            )
            .child(
                p.icon_button("git-diff-close-tab", CROSS)
                    .tooltip(p.tip(self.t("关闭差异", "Close diff")))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.close_git_diff(&close_key, cx))),
            );
        let mut body = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(header)
            .child(self.document_tabs(p, cx))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.files.typing = ui.files.active_diff.as_ref() == Some(&active_key);
                }),
            );
        if tab.loading {
            return body.child(p.panel_message(
                REFRESH,
                self.t("读取差异…", "Loading diff…"),
                p.muted,
            ));
        }
        if let Some(error) = tab.error {
            return body.child(p.panel_message(CODE, error, p.red));
        }
        body = body.child(
            row()
                .h(px(27.))
                .px(px(10.))
                .gap(px(8.))
                .bg(rgb(p.rail))
                .flex_none()
                .child(
                    text(
                        match key.group {
                            DiffGroup::Staged => self.t("已暂存", "Staged"),
                            DiffGroup::Working => self.t("未暂存", "Unstaged"),
                        },
                        11.,
                        p.sub,
                    )
                    .flex_1(),
                )
                .when(tab.clipped, |el| {
                    el.child(text(self.t("已截断", "Truncated"), 11., p.muted))
                })
                .when(!tab.binary, |el| {
                    el.child(text(format!("+{}", tab.added), 11., p.green))
                        .child(text(format!("−{}", tab.removed), 11., p.red))
                }),
        );
        if tab.binary || tab.status == "U" || tab.lines.is_empty() {
            return body.child(p.panel_message(
                CODE,
                if tab.binary {
                    self.t("二进制文件不显示差异", "Binary diff not shown")
                } else if tab.status == "U" && remote {
                    self.t(
                        "存在合并冲突，请在对方电脑上处理",
                        "Merge conflict. Resolve it on the remote computer.",
                    )
                } else if tab.status == "U" {
                    self.t(
                        "存在合并冲突，请打开工作区文件处理",
                        "Merge conflict. Open the working file to resolve it.",
                    )
                } else {
                    self.t("没有可显示的文本差异", "No text changes to show")
                },
                p.muted,
            ));
        }
        let count = tab.lines.len();
        let key = key.clone();
        let scroll = &tab.scroll;
        body.child(
            uniform_list(
                format!("git-diff:{:?}:{}", key.group, key.path.display()),
                count,
                cx.processor(move |ui, range: Range<usize>, _, _| {
                    let Some(tab) = ui.files.diff_tabs.get(&key) else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|i| {
                            let line = tab.lines.get(i)?;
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
            .track_scroll(scroll)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .size_full(),
        )
    }
}
