use super::{
    GitPanel, Workspace,
    reader::{Group, Item, Snapshot, Target},
    tree::{Entry, FileTree},
};
use crate::style::*;
use gpui::{Div, FontWeight, UniformListScrollHandle, prelude::*, px, rgb, rgba, uniform_list};
use std::{collections::HashSet, ops::Range, path::PathBuf};

#[derive(Default)]
pub(super) struct ChangeList {
    tree: FileTree,
    filter: usize,
    totals: [usize; 4],
    flat: bool,
    scroll: UniformListScrollHandle,
}

fn change_stats(stats: super::reader::LineStats) -> Option<(u64, u64)> {
    match stats {
        super::reader::LineStats::Counts { added, removed } if added > 0 || removed > 0 => {
            Some((added, removed))
        }
        _ => None,
    }
}

fn category(mark: &str) -> usize {
    match mark {
        "?" | "A" => 2,
        "D" => 3,
        _ => 1,
    }
}

impl ChangeList {
    pub(super) fn rebuild(&mut self, data: &Snapshot) {
        self.tree.rows.clear();
        let mut unique = [HashSet::new(), HashSet::new(), HashSet::new()];
        for item in &data.items {
            if let Item::File(c) = item {
                unique[category(c.mark) - 1].insert(&c.path);
            }
        }
        self.totals = [
            data.marks.len(),
            unique[0].len(),
            unique[1].len(),
            unique[2].len(),
        ];
        let mut group_files = Vec::new();
        for (index, item) in data.items.iter().enumerate() {
            match item {
                Item::Heading(group, count) => {
                    group_files.clear();
                    for (i, entry) in data.items.iter().enumerate().skip(index + 1).take(*count) {
                        if let Item::File(change) = entry
                            && (self.filter == 0 || self.filter == category(change.mark))
                        {
                            group_files.push((i, change.path.as_path()));
                        }
                    }
                    if group_files.is_empty() {
                        continue;
                    }
                    self.tree.rows.push(Entry::Group(*group, group_files.len()));
                    if self.tree.folded.contains(&(Some(*group), PathBuf::new())) {
                        continue;
                    }
                    if self.flat {
                        self.tree
                            .rows
                            .extend(group_files.iter().map(|(i, _)| Entry::File(*i, 0)));
                    } else {
                        self.tree.append_tree(Some(*group), &mut group_files);
                    }
                }
                Item::File(_) => {}
            }
        }
    }
}

impl GitPanel {
    fn regroup(&mut self, reset: bool) {
        if let Some(Ok(snapshot)) = &self.snapshot {
            self.changes.rebuild(snapshot);
            if reset {
                self.changes.scroll = UniformListScrollHandle::new();
            }
        }
    }
}

impl Workspace {
    fn git_row(&self, i: usize, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let entry = self.git.changes.tree.rows.get(i)?;
        let line = row().w_full().px(px(4.)).h(px(crate::dock::TREE_ROW));
        let base = row()
            .id(("git-entry", i))
            .size_full()
            .pr(px(6.))
            .gap(px(5.))
            .rounded_sm()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(crate::settings::mix(p.bg, p.accent, 13))));
        let (group, path, depth, count) = match entry {
            Entry::Group(group, count) => (*group, PathBuf::new(), 0, *count),
            Entry::Folder {
                group,
                path,
                depth,
                count,
            } => ((*group)?, path.clone(), *depth + 1, *count),
            Entry::File(index, depth) => {
                let Item::File(change) = self.git.status()?.items.get(*index)? else {
                    return None;
                };
                let tag = change.mark;
                let name_color = match tag {
                    "M" => p.blue,
                    "A" => p.green,
                    "D" => p.muted,
                    "U" | "?" => p.red,
                    "T" => p.blue,
                    _ => p.text,
                };
                let label = if self.git.changes.flat {
                    change.path.display().to_string()
                } else {
                    super::tree::file_label(&change.path, *depth)
                };
                let target = change.clone();
                let token = self.git.cancel.clone();
                let entry = base
                    .pl(px(17. + crate::dock::tree_indent(*depth)))
                    .pr(px(5.))
                    .flex_1()
                    .min_w_0()
                    .tooltip(p.tip(change.path.display().to_string()))
                    .child(crate::artwork::file(&label, 16.))
                    .child(text(label, 12., name_color).flex_1().min_w_0().truncate())
                    .child(crate::files::git_badge(tag, self, p))
                    .when_some(change_stats(change.stats), |row, (added, removed)| {
                        row.child(text(format!("+{added}"), 10., p.green).flex_none())
                            .child(text(format!("−{removed}"), 10., p.red).flex_none())
                    });
                // 拖出的是本机路径，远程文件没有。
                let entry = if self.git.remote() {
                    entry
                } else {
                    self.project_file_drag_source(entry, change.path.clone(), false, p)
                };
                return Some(
                    line.pr(px(6.))
                        .child(entry.on_click(cx.listener(move |ui, _, _, cx| {
                            if std::sync::Arc::ptr_eq(&token, &ui.git.cancel) {
                                ui.view_change(target.clone(), cx);
                            }
                        })))
                        .children(
                            self.index_actions(change)
                                .into_iter()
                                .map(|action| self.index_button(change, action, p, cx)),
                        ),
                );
            }
        };
        let heading = depth == 0;
        let label = if heading {
            self.git_section(group).to_owned()
        } else {
            path.file_name()?.to_string_lossy().into_owned()
        };
        let key = (Some(group), path);
        let closed = self.git.changes.tree.folded.contains(&key);
        let group_color = match group {
            Group::Staged => p.green,
            Group::Working => p.blue,
            Group::Untracked => p.red,
        };
        let group_icon = match group {
            Group::Staged => CHECK,
            Group::Working => PEN,
            Group::Untracked => ADD,
        };
        let group_bg = crate::settings::mix(p.bg, group_color, if heading { 9 } else { 0 });
        Some(
            line.child(
                base.pl(px(crate::dock::tree_indent(depth.saturating_sub(1))))
                    .when(heading, |r| {
                        r.bg(rgb(group_bg))
                            .border_l_2()
                            .border_color(rgb(group_color))
                    })
                    .when(!heading, |el| {
                        el.tooltip(p.tip(key.1.display().to_string()))
                    })
                    .child(icon(if closed { CHEVRON } else { DOWN }, 12., p.muted))
                    .when(heading, |r| r.child(icon(group_icon, 12., group_color)))
                    .when(!heading, |r| {
                        r.child(crate::artwork::folder(&label, !closed, 16.))
                    })
                    .child(
                        text(
                            label,
                            if heading { 11. } else { 12. },
                            if heading { group_color } else { p.sub },
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(
                            count.to_string(),
                            11.,
                            if heading { group_color } else { p.muted },
                        )
                        .bg(rgb(if heading { p.bg } else { p.panel }))
                        .px(px(5.))
                        .rounded_md(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let list = &mut ui.git.changes;
                        if !list.tree.folded.remove(&key) {
                            list.tree.folded.insert(key.clone());
                        }
                        ui.git.regroup(false);
                        cx.notify();
                    })),
            ),
        )
    }

    pub(crate) fn git_panel(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        if let Some(commit) = &self.git.commit {
            return self.commit_review(commit, p, cx);
        }
        if let Some(edit) = &self.git.edit {
            return self.index_review(edit, p, cx);
        }
        if let Some(branch) = &self.git.branch {
            return self.branch_review(branch, p, cx);
        }
        if self.git.updating {
            return p.panel_message(
                REFRESH,
                self.t("正在本地提交…", "Committing locally…"),
                p.blue,
            );
        }
        if let Some(detail) = &self.git.detail {
            return self.git_detail(detail, p, cx);
        }
        let status = self.git.status();
        let amber = if p.light_surface() {
            0x986100
        } else {
            0xf0b850
        };
        let list = &self.git.changes;
        let folded = !list.tree.folded.is_empty();
        let actions = row()
            .flex_none()
            .gap(px(2.))
            .child(
                p.icon_button("git-style", if list.flat { FOLDER } else { GRID })
                    .size(px(26.))
                    .tooltip(p.tip(if list.flat {
                        self.t("目录树", "Tree")
                    } else {
                        self.t("平铺列表", "Flat list")
                    }))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.git.changes.flat = !ui.git.changes.flat;
                        ui.git.changes.tree.folded.clear();
                        ui.git.regroup(true);
                        cx.notify();
                    })),
            )
            .child(
                p.button(
                    "git-collapse",
                    if folded {
                        self.t("展开", "Expand")
                    } else {
                        self.t("收起", "Fold")
                    },
                )
                .h(px(25.))
                .px(px(6.))
                .text_size(px(12.))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.git.changes.tree.folded.clear();
                    if !folded {
                        for g in [Group::Staged, Group::Working, Group::Untracked] {
                            ui.git.changes.tree.folded.insert((Some(g), PathBuf::new()));
                        }
                    }
                    ui.git.regroup(true);
                    cx.notify();
                })),
            )
            .child(
                p.icon_button("git-refresh", REFRESH)
                    .size(px(26.))
                    .tooltip(p.tip(self.t("刷新", "Refresh")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.load_git(cx))),
            );
        let panel = col().flex_1().min_h_0().overflow_hidden().child(
            p.panel_header()
                .px(px(5.))
                .child(
                    p.segmented().flex_1().min_w_0().children(
                        [self.t("变更", "Changes"), self.t("历史", "History")]
                            .into_iter()
                            .enumerate()
                            .map(|(i, label)| {
                                let active = self.git.log_open() == (i == 1);
                                p.segment(("git-mode", i), label, active)
                                    .h(px(24.))
                                    .px(px(4.))
                                    .flex_1()
                                    .min_w_0()
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        if i == 1 {
                                            ui.load_log(None, cx);
                                        } else {
                                            ui.git.blur();
                                            cx.notify();
                                        }
                                    }))
                            }),
                    ),
                )
                .child(actions),
        );
        let Some(data) = status else {
            return panel.child(match &self.git.snapshot {
                Some(Err(fault)) => p.panel_message(BRANCH, self.git_issue(*fault), amber),
                _ => p.panel_message(REFRESH, self.t("读取变更…", "Loading changes…"), p.muted),
            });
        };
        let branch = if data.initial {
            self.t("尚无提交", "No commits")
        } else {
            &data.branch
        };
        let panel = panel
            .child(
                row()
                    .mx(px(8.))
                    .mt(px(5.))
                    .flex_none()
                    .h(px(27.))
                    .gap(px(7.))
                    .rounded_md()
                    .px(px(8.))
                    .bg(rgba((p.blue << 8) | 0x16))
                    .child(icon(FOLDER, 14., p.blue))
                    .child(
                        text(self.work_scope_name().unwrap_or_default(), 13., p.blue)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(icon(BRANCH, 12., amber))
                    .child(
                        text(branch, 11., p.sub)
                            .max_w(px(110.))
                            .truncate()
                            .id("git-branch-name")
                            .tooltip(p.tree_tip(branch)),
                    )
                    .when(self.git.remote() && self.git_writable(), |r| {
                        r.child(
                            p.icon_button("git-branch-new", ADD)
                                .size(px(21.))
                                .tooltip(p.tip(self.t(
                                    "新建分支；切换分支请到「历史」",
                                    "New branch. Switch branches in History.",
                                )))
                                .on_click(cx.listener(|ui, _, window, cx| {
                                    let target = Target::Create(String::new());
                                    ui.review_branch(target, window, cx);
                                })),
                        )
                    }),
            )
            .child(
                row()
                    .h(px(36.))
                    .px(px(8.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(
                        p.segmented().flex_1().min_w_0().children(
                            [
                                (self.t("全部", "All"), p.text),
                                (self.t("修改", "Mod"), p.blue),
                                (self.t("新增", "New"), p.green),
                                (self.t("删除", "Del"), p.red),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (label, hue))| {
                                let active = list.filter == i;
                                p.segment(("git-filter", i), "", active)
                                    .aria_label(label)
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(24.))
                                    .px(px(2.))
                                    .gap(px(3.))
                                    .when(width >= 344., |el| {
                                        el.child(icon([GRID, PEN, ADD, TRASH][i], 12., hue))
                                    })
                                    .child(text(label, 11., hue).min_w_0().truncate())
                                    .child(
                                        text(list.totals[i].to_string(), 11., p.text)
                                            .flex_none()
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.git.changes.filter = i;
                                        ui.git.changes.tree.folded.clear();
                                        ui.git.regroup(true);
                                        cx.notify();
                                    }))
                            }),
                        ),
                    ),
            )
            .when(data.clipped, |el| {
                el.child(
                    text(self.t("仅显示部分变更", "Partial results"), 12., amber)
                        .px(px(10.))
                        .flex_none(),
                )
            });
        let footer = self.commit_footer(data, p, cx);
        if list.tree.rows.is_empty() && data.clipped {
            return panel
                .child(p.panel_message(
                    SEARCH,
                    self.t(
                        "结果不完整，请用 Git 核对其余文件",
                        "Incomplete results. Check remaining files in Git.",
                    ),
                    amber,
                ))
                .child(footer);
        }
        if list.tree.rows.is_empty() {
            return panel
                .child(p.panel_message(
                    if list.filter == 0 { CHECK } else { SEARCH },
                    if list.filter == 0 {
                        self.t("没有待处理的变更", "No pending changes")
                    } else {
                        self.t("此分类暂无文件", "No matching files")
                    },
                    if list.filter == 0 { p.green } else { p.muted },
                ))
                .child(footer);
        }
        panel
            .child(
                uniform_list(
                    "git-list",
                    list.tree.rows.len(),
                    cx.processor(move |ui, range: Range<usize>, _, cx| {
                        range.filter_map(|i| ui.git_row(i, p, cx)).collect()
                    }),
                )
                .track_scroll(&list.scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .child(scroll_hint(&list.scroll.0.borrow().base_handle, p))
            .child(footer)
    }
}

#[test]
fn only_available_nonzero_counts_are_shown() {
    use super::reader::LineStats;
    for stats in [
        LineStats::Unavailable,
        LineStats::NotApplicable,
        LineStats::Binary,
        LineStats::Counts {
            added: 0,
            removed: 0,
        },
    ] {
        assert_eq!(change_stats(stats), None);
    }
    assert_eq!(
        change_stats(LineStats::Counts {
            added: 3,
            removed: 0
        }),
        Some((3, 0))
    );
    assert_eq!(
        change_stats(LineStats::Counts {
            added: 0,
            removed: 4
        }),
        Some((0, 4))
    );
}

#[test]
fn filtering_and_folding_preserve_change_scope() {
    let mut data = Snapshot::default();
    data.items.push(Item::Heading(Group::Working, 3));
    for (path, mark) in [
        ("src/a.rs", "M"),
        ("src/inner/b.rs", "D"),
        ("docs/readme.md", "M"),
    ] {
        data.marks.insert(path.into(), mark);
        data.items.push(Item::File(super::reader::Change {
            path: path.into(),
            mark,
            group: Group::Working,
            stats: super::reader::LineStats::Unavailable,
        }));
    }
    let mut list = ChangeList::default();
    list.rebuild(&data);
    assert_eq!(list.totals, [3, 2, 0, 1]);
    assert_eq!(list.tree.rows.len(), 7);
    list.tree
        .folded
        .insert((Some(Group::Working), "src".into()));
    list.rebuild(&data);
    assert_eq!(list.tree.rows.len(), 4);
    list.filter = 3;
    list.tree.folded.clear();
    list.rebuild(&data);
    assert_eq!(list.tree.rows.len(), 4);
}
