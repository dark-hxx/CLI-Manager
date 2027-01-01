mod details;
use super::{
    GitPanel,
    reader::{self, Fault, History, Target},
};
use crate::{find::Line, style::*, workspace::Workspace};
use gpui::{
    AppContext, ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent,
    UniformListScrollHandle, prelude::*, px, rgb, uniform_list,
};
use std::{
    ops::Range,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Log {
    data: Option<Result<History, Fault>>,
    branch: Option<String>,
    offsets: Vec<usize>,
    paging: bool,
    page_issue: Option<PageIssue>,
    refs: Line,
    search: Line,
    filtering_refs: bool,
    rows: Vec<usize>,
    refs_rows: Vec<RefRow>,
    selected: Option<usize>,
    files: Option<Result<reader::CommitFiles, Fault>>,
    tree: super::tree::FileTree,
    file_scroll: UniformListScrollHandle,
    refs_scroll: UniformListScrollHandle,
    collapsed: [bool; 4],
    cancel: Arc<AtomicBool>,
    details: Arc<AtomicBool>,
    scroll: UniformListScrollHandle,
}

#[derive(Clone, Copy)]
enum PageIssue {
    Oversize,
    Read(Fault),
}

enum RefRow {
    Group(usize, usize),
    Ref(usize),
    Tree(usize),
}

impl Drop for Log {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.details.store(true, Ordering::Relaxed);
    }
}

const PREFIXES: [&str; 3] = ["refs/heads/", "refs/remotes/", "refs/tags/"];

impl Log {
    fn history(&self) -> Option<&History> {
        self.data.as_ref()?.as_ref().ok()
    }
    fn input(&mut self) -> &mut Line {
        if self.filtering_refs {
            &mut self.refs
        } else {
            &mut self.search
        }
    }
    fn filter(&mut self) {
        if self.filtering_refs {
            self.refs_scroll = Default::default();
            if !self.refs.query.trim().is_empty() {
                self.collapsed[..3].fill(false);
            }
        }
        self.update_filter(self.filtering_refs);
    }
    fn update_filter(&mut self, refs: bool) {
        let Some(Ok(data)) = &self.data else {
            return;
        };
        if refs {
            let query = self.refs.query.trim().to_lowercase();
            self.refs_rows.clear();
            for (group, prefix) in PREFIXES.iter().enumerate() {
                let start = self.refs_rows.len();
                self.refs_rows.push(RefRow::Group(group, 0));
                for (i, name) in data.branches.iter().enumerate() {
                    if name
                        .strip_prefix(prefix)
                        .is_some_and(|label| label.to_lowercase().contains(&query))
                    {
                        self.refs_rows.push(RefRow::Ref(i));
                    }
                }
                self.refs_rows[start] = RefRow::Group(group, self.refs_rows.len() - start - 1);
                if self.collapsed[group] {
                    self.refs_rows.truncate(start + 1);
                }
            }
            self.refs_rows.push(RefRow::Group(3, data.worktrees.len()));
            if !self.collapsed[3] {
                self.refs_rows
                    .extend((0..data.worktrees.len()).map(RefRow::Tree));
            }
        } else {
            let query = self.search.query.trim().to_lowercase();
            self.rows = data
                .commits
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    query.is_empty()
                        || item.hash.contains(&query)
                        || item.author.to_lowercase().contains(&query)
                        || item.subject.to_lowercase().contains(&query)
                })
                .map(|(i, _)| i)
                .collect();
            self.scroll = UniformListScrollHandle::new();
            if self.selected.is_some_and(|i| !self.rows.contains(&i)) {
                self.details.store(true, Ordering::Relaxed);
                self.selected = None;
                self.files = None;
            }
        }
    }
}

impl GitPanel {
    pub(crate) fn log_open(&self) -> bool {
        self.history.is_some()
    }
    pub(crate) fn blur(&mut self) {
        self.history = None;
        self.commit = None;
        if !self.updating {
            self.edit = None;
            self.branch = None;
        }
    }
    pub(crate) fn insert(&mut self, text: &str) -> bool {
        if let Some(commit) = &mut self.commit {
            if !self.updating {
                commit.insert(text);
            }
            return true;
        }
        if let Some(branch) = &mut self.branch {
            if !self.updating {
                branch.insert(text);
            }
            return true;
        }
        let Some(log) = &mut self.history else {
            return false;
        };
        log.input().insert(text, 128);
        log.filter();
        true
    }
}

impl Workspace {
    pub(super) fn load_log(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        let Some((owner, root)) = self.work_scope() else {
            return;
        };
        let mut log = Log::default();
        if let Some(old) = &mut self.git.history {
            log.search = std::mem::take(&mut old.search);
            log.refs = std::mem::take(&mut old.refs);
            log.collapsed = old.collapsed;
        }
        self.reset_input();
        log.branch = branch.clone();
        let token = log.cancel.clone();
        self.git.history = Some(log);
        cx.notify();
        let task = cx.background_spawn(async move {
            let result = reader::history(&root, branch.as_deref(), &token);
            (root, token, result)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, result) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.in_work_scope(owner, &root)
                    && let Some(log) = ui.git.history.as_mut()
                    && Arc::ptr_eq(&log.cancel, &token)
                {
                    log.data = Some(result);
                    log.update_filter(true);
                    log.update_filter(false);
                    if let Some(i) = log.rows.first().copied() {
                        ui.select_commit(i, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn turn_log_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some((owner, root)) = self.work_scope() else {
            return;
        };
        let Some(log) = self.git.history.as_mut() else {
            return;
        };
        let Some(data) = log.history() else { return };
        if log.paging || (next && !data.more) || (!next && log.offsets.is_empty()) {
            return;
        }
        let tip = data.tip.clone();
        let mut offsets = log.offsets.clone();
        if next {
            offsets.push(offsets.last().copied().unwrap_or(0) + data.commits.len());
        } else {
            offsets.pop();
        }
        let offset = offsets.last().copied().unwrap_or(0);
        let token = log.cancel.clone();
        let branch = log.branch.clone();
        log.paging = true;
        log.page_issue = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            let page = reader::history_page(
                &root,
                branch.as_deref(),
                Some(&tip),
                offset,
                reader::COMMIT_LIMIT,
                &token,
            );
            (root, token, page)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, page) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.in_work_scope(owner, &root) {
                    return;
                }
                let Some(log) = ui
                    .git
                    .history
                    .as_mut()
                    .filter(|log| Arc::ptr_eq(&log.cancel, &token))
                else {
                    return;
                };
                log.paging = false;
                cx.notify();
                match page {
                    Ok(page) if !page.commits.is_empty() => {
                        log.details.store(true, Ordering::Relaxed);
                        log.selected = None;
                        log.files = None;
                        log.data = Some(Ok(page));
                        log.offsets = offsets;
                        log.update_filter(true);
                        log.update_filter(false);
                        if let Some(i) = log.rows.first().copied() {
                            ui.select_commit(i, cx);
                        }
                    }
                    Ok(page) if page.clipped => log.page_issue = Some(PageIssue::Oversize),
                    Ok(_) => log.page_issue = Some(PageIssue::Read(Fault::Changed)),
                    Err(f) => log.page_issue = Some(PageIssue::Read(f)),
                }
            });
        })
        .detach();
    }

    fn select_commit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((owner, root)) = self.work_scope() else {
            return;
        };
        let Some(log) = self.git.history.as_mut() else {
            return;
        };
        let Some(commit) = log.history().and_then(|h| h.commits.get(i)) else {
            return;
        };
        let hash = commit.hash.clone();
        log.selected = Some(i);
        log.files = None;
        log.tree = Default::default();
        log.file_scroll = Default::default();
        log.details.store(true, Ordering::Relaxed);
        log.details = Arc::default();
        let token = log.details.clone();
        let task = cx.background_spawn(async move {
            let files = reader::commit_files(&root, &hash, &token);
            (root, token, files)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, files) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.in_work_scope(owner, &root)
                    && let Some(log) = ui.git.history.as_mut()
                    && Arc::ptr_eq(&log.details, &token)
                {
                    log.files = Some(files);
                    log.rebuild_files();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn git_insert(&mut self, text: &str) -> bool {
        !self.prefs.workspace_layout.panel_hidden && self.git.insert(text)
    }

    pub(crate) fn git_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.prefs.workspace_layout.panel_hidden {
            return false;
        }
        if self.git.commit.is_some() {
            return self.commit_key(key, cx);
        }
        if self.git.branch.is_some() {
            return self.branch_key(key, cx);
        }
        if key.key == "escape" && self.git.edit.is_some() && !self.git.updating {
            self.git.edit = None;
            cx.notify();
            return true;
        }
        let Some(log) = self.git.history.as_mut() else {
            return false;
        };
        let ctrl = key.modifiers.control;
        let name = key.key.as_str();
        match name {
            "escape" => self.git.blur(),
            _ if !(ctrl && !key.modifiers.shift && matches!(name, "a" | "f" | "v"))
                && self.prefs.appearance.shortcut_action(key, false) == Some("g") =>
            {
                self.toggle_panel(crate::model::Panel::Git, cx)
            }
            "tab" => log.filtering_refs = !log.filtering_refs,
            "v" if ctrl => self.paste(cx),
            "a" if ctrl => log.input().select_all(),
            "c" if ctrl && log.input().selected() => cx.write_to_clipboard(
                ClipboardItem::new_string(log.input().selected_text().to_owned()),
            ),
            "f" if ctrl => {
                log.filtering_refs = false;
                log.search.select_all();
            }
            "enter" if log.filtering_refs => {
                if let Some(name) = log.refs_rows.iter().find_map(|row| match row {
                    RefRow::Ref(i) => log.history()?.branches.get(*i).cloned(),
                    _ => None,
                }) {
                    self.load_log(Some(name), cx);
                }
            }
            "enter" | "up" | "down" => {
                let current = log.rows.iter().position(|row| Some(*row) == log.selected);
                let pos = match (current, name) {
                    (Some(i), "up") => i.saturating_sub(1),
                    (Some(i), "down") => (i + 1).min(log.rows.len() - 1),
                    (Some(i), _) => i,
                    _ => 0,
                };
                if let Some(&i) = log.rows.get(pos) {
                    log.scroll
                        .scroll_to_item(pos, gpui::ScrollStrategy::Nearest);
                    self.select_commit(i, cx);
                }
            }
            "delete" | "backspace" | "home" | "end" | "left" | "right" => {
                log.input().edit(name);
                log.filter();
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    fn log_search(&self, log: &Log, refs: bool, p: Theme, cx: &Context<Self>) -> Div {
        let (line, hint) = if refs {
            (&log.refs, self.t("筛选分支和标签", "Filter refs"))
        } else {
            (
                &log.search,
                self.t(
                    "搜索本页提交、作者或 SHA",
                    "Search this page by commit, author or SHA",
                ),
            )
        };
        let base = row().min_w_0().flex_1();
        if log.filtering_refs == refs {
            return base.child(self.line_field(line, hint, p, cx).border_color(rgb(p.blue)));
        }
        base.child(
            row()
                .id(("git-search", refs as usize))
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .px(px(8.))
                .gap(px(5.))
                .rounded_md()
                .bg(rgb(p.bg))
                .cursor_text()
                .child(icon(SEARCH, 13., p.muted))
                .child(
                    text(
                        if line.query.is_empty() {
                            hint
                        } else {
                            &line.query
                        },
                        12.,
                        p.sub,
                    )
                    .truncate(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                        if let Some(log) = &mut ui.git.history {
                            log.filtering_refs = refs;
                            log.input().press(e.position);
                            ui.preedit.clear();
                            cx.notify();
                        }
                    }),
                ),
        )
    }

    fn ref_row(&self, i: usize, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let log = self.git.history.as_ref()?;
        let history = log.history()?;
        let base = row().w_full().h(px(26.)).px(px(7.)).gap(px(5.));
        Some(match *log.refs_rows.get(i)? {
            RefRow::Group(group, count) => {
                let label = [
                    self.t("本地分支", "Local"),
                    self.t("远程分支", "Remote"),
                    self.t("标签", "Tags"),
                    self.t("工作树", "Worktrees"),
                ][group];
                let folded = log.collapsed[group];
                base.px_0().child(
                    row()
                        .id(("log-group", group))
                        .size_full()
                        .gap(px(5.))
                        .px(px(7.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(icon(if folded { CHEVRON } else { DOWN }, 11., p.muted))
                        .child(icon(
                            if group == 3 { "Worktree" } else { BRANCH },
                            13.,
                            p.sub,
                        ))
                        .child(
                            text(label, 12., p.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(text(count.to_string(), 11., p.muted))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(log) = ui.git.history.as_mut() {
                                log.collapsed[group] = !folded;
                                log.update_filter(true);
                                cx.notify();
                            }
                        })),
                )
            }
            RefRow::Ref(index) => {
                let name = history.branches.get(index)?.clone();
                let label = name.splitn(3, '/').nth(2)?;
                let selected = log.branch.as_ref() == Some(&name);
                let current = self.git.status().map(|status| status.branch.as_str());
                let switch = (self.git.remote()
                    && self.git_writable()
                    && name.starts_with(PREFIXES[0])
                    && current.is_some_and(|branch| branch != label))
                .then(|| name.clone());
                base.px_0().child(
                    row()
                        .id(("git-ref", i))
                        .size_full()
                        .pl(px(23.))
                        .pr(px(6.))
                        .cursor_pointer()
                        .when(selected, |r| r.bg(rgb(p.hover)))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .tooltip(p.tip(name.clone()))
                        .gap(px(6.))
                        .child(icon(BRANCH, 12., if selected { p.blue } else { p.muted }))
                        .child(
                            text(label, 12., if selected { p.blue } else { p.sub })
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .when_some(switch, |r, target| {
                            r.child(
                                p.icon_button(("git-switch", i), TRANSFER)
                                    .size(px(21.))
                                    .tooltip(p.tip(self.t("切换到此分支", "Switch to this branch")))
                                    .on_click(cx.listener(move |ui, _, window, cx| {
                                        cx.stop_propagation();
                                        let target = Target::Switch(target.clone());
                                        ui.review_branch(target, window, cx);
                                    })),
                            )
                        })
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.load_log(Some(name.clone()), cx)),
                        ),
                )
            }
            RefRow::Tree(index) => {
                let path = history.worktrees.get(index)?;
                let name = Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path);
                base.pl(px(23.)).child(icon("Worktree", 12., p.sub)).child(
                    text(name, 12., p.sub)
                        .id(("worktree", index))
                        .tooltip(p.tip(path.clone()))
                        .truncate(),
                )
            }
        })
    }

    fn commit_row(&self, i: usize, wide: bool, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let log = self.git.history.as_ref()?;
        let index = *log.rows.get(i)?;
        let item = log.history()?.commits.get(index)?;
        let selected = log.selected == Some(index);
        let request = log.cancel.clone();
        let date = item.date.get(..16).unwrap_or(&item.date);
        let gold = if p.light_surface() {
            0x986400
        } else {
            0xe4c65c
        };
        let previous = i > 0
            && log.history()?.commits[log.rows[i - 1]]
                .parents
                .contains(&item.hash);
        let next = log.rows.get(i + 1).is_some_and(|j| {
            log.history()
                .is_some_and(|h| item.parents.contains(&h.commits[*j].hash))
        });
        Some(
            row().w_full().h(px(33.)).child(
                row()
                    .id(("commit", index))
                    .size_full()
                    .px(px(10.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(gpui::rgba((p.line << 8) | 0x88))
                    .when(selected, |r| r.bg(gpui::rgba((p.blue << 8) | 0x24)))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .tooltip(p.tip(format!("{}  ·  {}", item.subject, item.hash)))
                    .child(
                        col()
                            .w(px(12.))
                            .h_full()
                            .items_center()
                            .justify_center()
                            .flex_none()
                            .child(
                                gpui::div()
                                    .flex_1()
                                    .w(px(1.5))
                                    .when(previous, |d| d.bg(rgb(p.blue))),
                            )
                            .child(
                                gpui::div()
                                    .size(px(9.))
                                    .rounded_full()
                                    .flex_none()
                                    .border_2()
                                    .border_color(rgb(p.blue))
                                    .when(selected, |d| d.bg(rgb(p.blue))),
                            )
                            .child(
                                gpui::div()
                                    .flex_1()
                                    .w(px(1.5))
                                    .when(next, |d| d.bg(rgb(p.blue))),
                            ),
                    )
                    .child(
                        text(&item.subject, 13., p.text)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(!item.refs.is_empty(), |r| {
                        let caption = if item.refs.len() > 1 {
                            format!("{} +{}", item.refs[0], item.refs.len() - 1)
                        } else {
                            item.refs[0].clone()
                        };
                        r.child(
                            text(caption, 11., gold)
                                .id(("log-label", i))
                                .max_w(px(86.))
                                .truncate()
                                .px(px(4.))
                                .rounded_md()
                                .border_1()
                                .bg(gpui::rgba((gold << 8) | 0x15))
                                .border_color(gpui::rgba((gold << 8) | 0x68))
                                .tooltip(p.tip(item.refs.join(" · "))),
                        )
                    })
                    .when(wide, |r| {
                        r.child(
                            text(&item.author, 12., p.sub)
                                .w(px(84.))
                                .flex_none()
                                .truncate(),
                        )
                    })
                    .child(text(date, 12., p.muted).w(px(116.)).flex_none().truncate())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui
                            .git
                            .history
                            .as_ref()
                            .is_some_and(|log| Arc::ptr_eq(&log.cancel, &request))
                        {
                            ui.select_commit(index, cx);
                        }
                    })),
            ),
        )
    }

    pub(crate) fn log_view(
        &self,
        p: Theme,
        side: f32,
        viewport: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let Some(log) = self.git.history.as_ref() else {
            return col();
        };
        let inset = if viewport - side > 780. { side } else { 0. };
        let (left, right) = if self.prefs.workspace_layout.sidebar_right {
            (5., 8. + inset)
        } else {
            (5. + inset, 8.)
        };
        let width = viewport - left - right;
        let wide = width > 832.;
        let header = row()
            .h(px(43.))
            .flex_none()
            .px(px(9.))
            .gap(px(7.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .px(px(11.))
                    .h(px(28.))
                    .child(text(self.t("日志", "Log"), 13., p.text)),
            )
            .child(
                p.button("git-return", self.t("变更", "Changes"))
                    .h(px(28.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.git.blur();
                        cx.notify();
                    })),
            )
            .child(icon(FOLDER, 14., p.blue))
            .child(
                text(self.work_scope_name().unwrap_or_default(), 13., p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(row().w(px(275.)).child(self.log_search(log, false, p, cx)))
            .child(
                p.icon_button("log-refresh", REFRESH)
                    .tooltip(p.tip(self.t("刷新日志", "Refresh history")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.load_log(
                            ui.git.history.as_ref().and_then(|log| log.branch.clone()),
                            cx,
                        );
                    })),
            )
            .child(
                p.icon_button("log-close", CROSS)
                    .tooltip(p.tip(self.t("关闭  Esc", "Close  Esc")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.git.blur();
                        cx.notify();
                    })),
            );
        let branch = self
            .git
            .status()
            .filter(|status| !status.branch.is_empty())
            .map(|status| status.branch.as_str())
            .or(self.branch.as_deref().filter(|_| !self.git.remote()))
            .unwrap_or("HEAD");
        let refs = col()
            .w(px((width * 0.19).clamp(157., 245.)))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(rgb(p.line))
            .child(
                text(self.t("当前分支", "Current branch"), 11., p.muted)
                    .px(px(10.))
                    .pt(px(8.)),
            )
            .child(
                row()
                    .id("git-head")
                    .px(px(10.))
                    .h(px(26.))
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(icon(BRANCH, 13., p.blue))
                    .child(
                        text(
                            branch,
                            13.,
                            if log.branch.is_none() { p.blue } else { p.text },
                        )
                        .truncate(),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.load_log(None, cx))),
            )
            .child(
                row()
                    .h(px(42.))
                    .flex_none()
                    .px(px(7.))
                    .child(self.log_search(log, true, p, cx)),
            )
            .child(
                uniform_list(
                    "git-refs",
                    log.refs_rows.len(),
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range.filter_map(|i| ui.ref_row(i, p, cx)).collect()
                    }),
                )
                .track_scroll(&log.refs_scroll)
                .flex_1()
                .min_h_0(),
            )
            .child(scroll_hint(&log.refs_scroll.0.borrow().base_handle, p));
        let list = col().flex_1().min_w_0().h_full().bg(rgb(p.bg)).child(
            row()
                .h(px(32.))
                .flex_none()
                .gap(px(8.))
                .px(px(10.))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    text(
                        format!(
                            "{}   {}{}",
                            self.t("提交", "Commits"),
                            log.rows.len(),
                            if log.history().is_some_and(|h| h.clipped) {
                                self.t(" · 部分内容已截断", " · Truncated")
                            } else {
                                ""
                            }
                        ),
                        12.,
                        p.muted,
                    )
                    .flex_1()
                    .truncate(),
                )
                .when(wide, |r| {
                    r.child(text(self.t("作者", "Author"), 12., p.muted).w(px(84.)))
                })
                .child(text(self.t("日期", "Date"), 12., p.muted).w(px(116.))),
        );
        let msg = match &log.data {
            None => Some(self.t("正在读取提交记录…", "Loading commits…")),
            Some(Err(f)) => Some(self.git_issue(*f)),
            Some(Ok(data)) if data.clipped && data.commits.is_empty() => Some(self.t(
                "日志超出读取限制，无法完整显示",
                "Log exceeds the read limit",
            )),
            Some(Ok(data)) if data.commits.is_empty() => {
                Some(self.t("此项目还没有提交记录", "No commits for this project yet"))
            }
            _ if log.rows.is_empty() => {
                Some(self.t("本页没有匹配的提交", "No matching commits on this page"))
            }
            _ => None,
        };
        let list = if let Some(label) = msg {
            list.child(
                row()
                    .justify_center()
                    .pt(px(36.))
                    .child(text(label, 13., p.muted)),
            )
        } else {
            list.child(
                uniform_list(
                    "git-log",
                    log.rows.len(),
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|i| ui.commit_row(i, wide, p, cx))
                            .collect()
                    }),
                )
                .track_scroll(&log.scroll)
                .flex_1()
                .min_h_0(),
            )
            .child(scroll_hint(&log.scroll.0.borrow().base_handle, p))
        };
        let list = list.when(
            log.history().is_some_and(|h| h.more) || !log.offsets.is_empty(),
            |list| {
                let mut footer = row()
                    .flex_none()
                    .px(px(8.))
                    .h(px(32.))
                    .gap(px(6.))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(
                        text(
                            if log.paging {
                                self.t("加载中…", "Loading…").to_owned()
                            } else {
                                format!("{} {}", self.t("页码", "Page"), log.offsets.len() + 1)
                            },
                            12.,
                            p.muted,
                        )
                        .flex_1()
                        .truncate(),
                    );
                for (id, next, enabled, label) in [
                    (
                        "git-newer",
                        false,
                        !log.offsets.is_empty(),
                        self.t("上一页", "Newer"),
                    ),
                    (
                        "git-older",
                        true,
                        log.history().is_some_and(|h| h.more),
                        self.t("下一页", "Older"),
                    ),
                ] {
                    footer = footer.child(
                        p.button(id, label)
                            .h(px(24.))
                            .when(!enabled || log.paging, |b| b.opacity(0.45).cursor_default())
                            .when(enabled && !log.paging, |b| {
                                b.on_click(
                                    cx.listener(move |ui, _, _, cx| ui.turn_log_page(next, cx)),
                                )
                            }),
                    );
                }
                // The log covers the workspace toast. Keep paging errors visible
                // inside the log until the next request, without replacing its rows.
                list.when_some(log.page_issue, |list, fault| {
                    let message = match fault {
                        PageIssue::Oversize => self.t(
                            "单条提交超过预览限制，请用 Git 查看。",
                            "Commit too large to preview. View it in Git.",
                        ),
                        PageIssue::Read(Fault::Changed) => self.t(
                            "提交记录已变化，请刷新日志。",
                            "History changed. Refresh the log.",
                        ),
                        PageIssue::Read(other) => self.git_issue(other),
                    };
                    list.child(text(message, 12., p.red).flex_none().px(px(8.)).py(px(3.)))
                })
                .child(footer)
            },
        );
        col()
            .absolute()
            .left(px(left))
            .right(px(right))
            .bottom(px(self.bar_height()))
            .h(px((height * 0.52).clamp(310., 520.)))
            .occlude()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .overflow_hidden()
            .child(header)
            .child(
                row().flex_1().min_h_0().child(refs).child(list).child(
                    col()
                        .h_full()
                        .w(px((width * 0.26).clamp(232., 420.)))
                        .flex_none()
                        .border_l_1()
                        .border_color(rgb(p.line))
                        .child(self.log_details(log, p, cx)),
                ),
            )
    }
}

#[test]
fn filtering_a_log_is_local_and_invalidates_only_hidden_details() {
    let mut log = Log::default();
    let item = reader::Commit {
        hash: "d4cb7e10".repeat(5),
        author: "Workspace".into(),
        subject: "支持工作区".into(),
        date: "2026/12/14 12:20:30".into(),
        parents: vec![],
        refs: vec![],
    };
    log.data = Some(Ok(History {
        branches: vec!["refs/heads/main".into(), "refs/tags/v1.3".into()],
        commits: vec![item],
        ..Default::default()
    }));
    log.selected = Some(0);
    for query in ["D4CB", "支持", "workspace"] {
        log.search = Line::from_text(query.to_owned());
        log.update_filter(false);
        assert_eq!(log.rows, [0]);
        assert_eq!(log.selected, Some(0));
    }
    log.refs = Line::from_text("v1".into());
    log.update_filter(true);
    assert!(matches!(log.refs_rows[3], RefRow::Ref(1)));
    assert_eq!(log.rows, [0]);
    log.search = Line::from_text("missing".into());
    log.update_filter(false);
    assert!(log.rows.is_empty() && log.selected.is_none());
    assert!(log.details.load(Ordering::Relaxed));
    assert!(!log.cancel.load(Ordering::Relaxed));
}
