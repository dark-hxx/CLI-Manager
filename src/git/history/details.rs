use super::{Log, Workspace};
use crate::{git::tree::Entry, style::*};
use gpui::{Div, FontWeight, prelude::*, px, rgb, uniform_list};
use std::ops::Range;

impl Log {
    pub(super) fn rebuild_files(&mut self) {
        self.tree.rows.clear();
        let Some(Ok(files)) = &self.files else {
            return;
        };
        let mut paths: Vec<_> = files
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.path.as_path()))
            .collect();
        self.tree.append_tree(None, &mut paths);
    }
}

impl Workspace {
    fn commit_file_row(&self, i: usize, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let log = self.git.history.as_ref()?;
        let entry = log.tree.rows.get(i)?;
        let base = row().h(px(27.)).w_full();
        let indent = |depth: usize| px(9. + depth.min(7) as f32 * 12.);
        match entry {
            Entry::Group(..) => None,
            Entry::Folder {
                depth, path, count, ..
            } => {
                let key = (None, path.clone());
                let closed = log.tree.folded.contains(&key);
                let label = path.file_name()?.to_string_lossy().into_owned();
                let token = log.details.clone();
                Some(
                    base.child(
                        row()
                            .id(("commit-dir", i))
                            .size_full()
                            .gap(px(5.))
                            .pl(indent(*depth))
                            .pr(px(13.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .tooltip(p.tip(path.display().to_string()))
                            .child(icon(if closed { CHEVRON } else { DOWN }, 11., p.sub))
                            .child(crate::artwork::folder(&label, !closed, 15.))
                            .child(text(label, 13., p.text).flex_1().min_w_0().truncate())
                            .child(text(count.to_string(), 11., p.muted))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(log) = &mut ui.git.history
                                    && std::sync::Arc::ptr_eq(&token, &log.details)
                                {
                                    if !log.tree.folded.remove(&key) {
                                        log.tree.folded.insert(key.clone());
                                    }
                                    log.rebuild_files();
                                    cx.notify();
                                }
                            })),
                    ),
                )
            }
            Entry::File(index, depth) => {
                let file = log.files.as_ref()?.as_ref().ok()?.files.get(*index)?;
                let hue = match file.mark {
                    "A" => p.green,
                    "D" => p.red,
                    _ => p.blue,
                };
                let path = file.path.display().to_string();
                let label = super::super::tree::file_label(&file.path, *depth);
                let stats = file.added.zip(file.removed);
                Some(
                    base.child(
                        row()
                            .id(("commit-file", i))
                            .size_full()
                            .gap(px(5.))
                            .pl(indent(*depth))
                            .pr(px(11.))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .tooltip(p.tip(path))
                            .child(text(file.mark, 12., hue).font_weight(FontWeight::BOLD))
                            .child(crate::artwork::file(&label, 14.))
                            .child(text(label, 12.5, p.text).flex_1().min_w_0().truncate())
                            .when_some(stats, |el, (added, removed)| {
                                el.child(text(format!("+{added}"), 12., p.green).flex_none())
                                    .child(text(format!("-{removed}"), 12., p.red).flex_none())
                            })
                            .when(stats.is_none(), |el| {
                                el.child(text(self.t("二进制", "Binary"), 11., p.muted))
                            }),
                    ),
                )
            }
        }
    }

    pub(super) fn log_details(&self, log: &Log, p: Theme, cx: &Context<Self>) -> Div {
        let body = col().flex_1().min_h_0();
        let Some(commit) = log.selected.and_then(|i| log.history()?.commits.get(i)) else {
            return body.justify_center().items_center().child(text(
                self.t("选择一条提交以查看详情", "Select a commit for details"),
                12.,
                p.muted,
            ));
        };
        let hash = commit.hash.clone();
        let parents = commit
            .parents
            .iter()
            .map(|s| &s[..7])
            .collect::<Vec<_>>()
            .join("  ");
        let meta = |label, value: &str| {
            row()
                .h(px(19.))
                .gap(px(4.))
                .child(text(label, 11.5, p.muted).w(px(52.)).flex_none())
                .child(text(value, 12., p.text).flex_1().min_w_0().truncate())
        };
        let body = body.child(
            col()
                .flex_none()
                .px(px(12.))
                .pt(px(9.))
                .pb(px(7.))
                .gap(px(2.))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    row()
                        .gap(px(7.))
                        .child(icon(
                            "GitCommitHorizontal",
                            15.,
                            if p.light_surface() {
                                0x96720a
                            } else {
                                0xeac957
                            },
                        ))
                        .child(
                            text(&commit.subject, 14., p.text)
                                .id("log-subject")
                                .tooltip(p.tip(commit.subject.clone()))
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .mb(px(3.))
                        .child(
                            text(hash.clone(), 11., p.muted)
                                .font_family(crate::platform::CODE_FONT)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            p.icon_button("copy-sha", COPY)
                                .size(px(21.))
                                .tooltip(p.tip(format!("{}: {hash}", self.t("复制", "Copy"))))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        hash.clone(),
                                    ))
                                })),
                        ),
                )
                .child(meta(self.t("作者", "Author"), &commit.author))
                .child(meta(self.t("日期", "Date"), &commit.date))
                .child(meta(
                    self.t("父提交", "Parents"),
                    if parents.is_empty() { "—" } else { &parents },
                )),
        );
        let data = match &log.files {
            None => {
                return body
                    .child(text(self.t("读取文件…", "Loading files…"), 12., p.muted).p(px(11.)));
            }
            Some(Err(e)) => return body.child(text(self.git_issue(*e), 12., p.red).p(px(11.))),
            Some(Ok(files)) => files,
        };
        let body = body.child(
            row()
                .flex_none()
                .h(px(28.))
                .px(px(12.))
                .gap(px(7.))
                .child(text(self.t("变更文件", "Files changed"), 12., p.sub))
                .child(text(data.files.len().to_string(), 11., p.muted))
                .when(data.clipped, |r| {
                    r.child(text(self.t("部分结果", "Partial"), 11., p.muted))
                }),
        );
        if data.files.is_empty() {
            return body.child(
                text(
                    if data.clipped {
                        self.t(
                            "变更列表不完整，请用 Git 核对",
                            "Incomplete file list. Check in Git.",
                        )
                    } else {
                        self.t("此范围没有文件变更", "No changes in scope")
                    },
                    12.,
                    p.sub,
                )
                .px(px(12.)),
            );
        }
        body.child(
            uniform_list(
                "commit-files",
                log.tree.rows.len(),
                cx.processor(move |ui, range: Range<usize>, _, cx| {
                    range.filter_map(|i| ui.commit_file_row(i, p, cx)).collect()
                }),
            )
            .track_scroll(&log.file_scroll)
            .flex_1()
            .min_h_0(),
        )
        .child(scroll_hint(&log.file_scroll.0.borrow().base_handle, p))
    }
}
