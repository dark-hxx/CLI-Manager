use super::{
    GitPanel, Workspace,
    reader::{Group, Item, Snapshot},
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
        let line = row().w_full().h(px(27.));
        let base = row()
            .id(("git-entry", i))
            .size_full()
            .pr(px(10.))
            .gap(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)));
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
                let color = match category(tag) {
                    2 => p.green,
                    3 => p.red,
                    _ => p.blue,
                };
                let label = if self.git.changes.flat || *depth == 24 {
                    change.path.display().to_string()
                } else {
                    change.path.file_name()?.to_string_lossy().into_owned()
                };
                let (glyph, tint) = match change.path.extension().and_then(|ext| ext.to_str()) {
                    Some("rs") => (CODE, 0xd48557),
                    Some("json" | "toml" | "yml" | "yaml") => (
                        SLIDERS,
                        if p.light_surface() {
                            0x915900
                        } else {
                            0xeab655
                        },
                    ),
                    Some("md" | "txt") => (FILE, p.blue),
                    Some("ts" | "js" | "tsx" | "py" | "java") => (CODE, p.blue),
                    _ => (FILE, p.muted),
                };
                let target = change.clone();
                let token = self.git.cancel.clone();
                return Some(
                    line.pr(px(6.))
                        .child(
                            base.pl(px(29. + (*depth).min(8) as f32 * 14.))
                                .pr(px(5.))
                                .flex_1()
                                .min_w_0()
                                .tooltip(p.tip(change.path.display().to_string()))
                                .child(icon(glyph, 14., tint))
                                .child(
                                    text(label, 13., if tag == "D" { p.red } else { p.text })
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                )
                                .child(
                                    text(
                                        if tag == "?" {
                                            "U"
                                        } else if tag == "U" {
                                            "!"
                                        } else {
                                            tag
                                        },
                                        11.,
                                        color,
                                    )
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .rounded_md()
                                    .px(px(5.))
                                    .bg(rgba((color << 8) | 0x18)),
                                )
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if std::sync::Arc::ptr_eq(&token, &ui.git.cancel) {
                                        ui.view_change(target.clone(), cx);
                                    }
                                })),
                        )
                        .when(matches!(tag, "?" | "M" | "A" | "D"), |line| {
                            line.child(self.index_button(change, p, cx))
                        }),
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
        Some(
            line.child(
                base.pl(px(10. + depth.saturating_sub(1).min(8) as f32 * 14.))
                    .when(heading, |r| r.bg(rgb(p.rail)))
                    .child(icon(if closed { CHEVRON } else { DOWN }, 12., p.muted))
                    .when(!heading, |r| r.child(icon(FOLDER, 15., p.blue)))
                    .child(
                        text(label, if heading { 12. } else { 13. }, p.sub)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(count.to_string(), 11., p.muted)
                            .bg(rgb(p.panel))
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

    pub(crate) fn git_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        if let Some(commit) = &self.git.commit {
            return self.commit_review(commit, p, cx);
        }
        if let Some(edit) = &self.git.edit {
            return self.index_review(edit, p, cx);
        }
        if self.git.updating {
            return text(self.t("正在本地提交…", "Committing locally…"), 13., p.blue).p(px(12.));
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
        let panel = col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(
                row()
                    .flex_none()
                    .h(px(38.))
                    .gap(px(5.))
                    .px(px(9.))
                    .bg(rgb(p.panel))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(icon(BRANCH, 16., amber))
                    .child(
                        text(self.t("Git 变更", "Git changes"), 13., p.text)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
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
                    ),
            )
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .px(px(5.))
                    .gap(px(4.))
                    .children(
                        [self.t("变更", "Changes"), self.t("历史", "History")]
                            .into_iter()
                            .enumerate()
                            .map(|(i, label)| {
                                let active = self.git.log_open() == (i == 1);
                                row()
                                    .id(("git-mode", i))
                                    .h(px(28.))
                                    .flex_1()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(active, |r| r.bg(rgba((amber << 8) | 0x22)))
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .child(text(label, 13., if active { amber } else { p.sub }))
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
            );
        let Some(data) = status else {
            let msg = match &self.git.snapshot {
                Some(Err(f)) => self.git_issue(*f),
                _ => self.t("读取变更…", "Loading changes…"),
            };
            return panel.child(text(msg, 13., p.sub).p(px(14.)));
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
                    .my(px(5.))
                    .flex_none()
                    .h(px(27.))
                    .gap(px(7.))
                    .rounded_md()
                    .px(px(8.))
                    .bg(rgba((p.blue << 8) | 0x16))
                    .child(icon(FOLDER, 14., p.blue))
                    .child(
                        text(
                            self.project().map(|p| p.name.as_str()).unwrap_or_default(),
                            13.,
                            p.blue,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(text(branch, 12., p.sub).max_w(px(110.)).truncate()),
            )
            .child(
                row()
                    .h(px(38.))
                    .px(px(5.))
                    .gap(px(2.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .children(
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
                            row()
                                .id(("git-filter", i))
                                .flex_1()
                                .min_w_0()
                                .h(px(26.))
                                .rounded_md()
                                .cursor_pointer()
                                .justify_center()
                                .gap(px(3.))
                                .when(active, |r| {
                                    r.border_1().border_color(rgb(p.muted)).bg(rgb(p.hover))
                                })
                                .hover(move |r| r.bg(rgb(p.panel)))
                                .child(icon([GRID, PEN, ADD, TRASH][i], 12., hue))
                                .child(text(label, 12., hue))
                                .child(
                                    text(list.totals[i].to_string(), 12., p.text)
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
            )
            .child(
                row()
                    .h(px(29.))
                    .flex_none()
                    .px(px(11.))
                    .gap(px(7.))
                    .child(text(
                        format!("{} {}", list.totals[list.filter], self.t("个文件", "files")),
                        12.,
                        p.muted,
                    ))
                    .when(data.clipped, |r| {
                        r.child(text(
                            self.t("仅显示部分变更", "Partial results"),
                            12.,
                            amber,
                        ))
                    }),
            );
        let footer = self.commit_footer(data, p, cx);
        if list.tree.rows.is_empty() {
            return panel
                .child(
                    row()
                        .flex_1()
                        .p(px(16.))
                        .gap(px(9.))
                        .child(icon(CHECK, 15., p.green))
                        .child(text(
                            if list.filter == 0 {
                                self.t("没有待处理的变更", "No pending changes")
                            } else {
                                self.t("此分类暂无文件", "No matching files")
                            },
                            13.,
                            p.muted,
                        )),
                )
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
