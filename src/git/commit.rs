use super::reader::{CommitPlan, Fault, Group, Item, Snapshot};
use crate::{
    find::Line,
    style::{BRANCH, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, ClipboardItem, Context, Div, FontWeight, Keystroke, prelude::*, px, rgb,
    uniform_list,
};
use std::{ops::Range, sync::Arc};

pub(super) struct Draft {
    plan: CommitPlan,
    message: Line,
    confirming: bool,
    issue: Option<Fault>,
}

impl Draft {
    pub(super) fn insert(&mut self, text: &str) {
        if !self.confirming {
            self.message.insert(text, 256);
        }
    }
}

impl Workspace {
    pub(super) fn commit_footer(&self, data: &Snapshot, p: Theme, cx: &Context<Self>) -> Div {
        let count = data
            .items
            .iter()
            .find_map(|item| match item {
                Item::Heading(Group::Staged, count) => Some(*count),
                _ => None,
            })
            .unwrap_or_default();
        let token = self.git.cancel.clone();
        let label = self.t("提交已暂存", "Commit staged");
        let button = p
            .primary("git-commit-open")
            .h(px(31.))
            .flex_1()
            .text_size(px(13.))
            .child(icon(BRANCH, 14., p.on_primary))
            .child(format!("{label} ({count})"));
        row()
            .p(px(9.))
            .flex_none()
            .border_t_1()
            .border_color(rgb(p.line))
            .child(if !self.git_writable() {
                button
                    .opacity(0.5)
                    .cursor(gpui::CursorStyle::Arrow)
                    .tooltip(p.tip(self.git_issue(Fault::ReadOnly)))
            } else if count == 0 {
                button
                    .opacity(0.5)
                    .cursor(gpui::CursorStyle::Arrow)
                    .tooltip(p.tip(self.t("请先暂存文件", "Stage files first")))
            } else {
                button.on_click(cx.listener(move |ui, _, window, cx| {
                    if !Arc::ptr_eq(&ui.git.cancel, &token) || ui.git.updating {
                        return;
                    }
                    let Some(state) = ui.git.status() else { return };
                    match CommitPlan::prepare(state) {
                        Err(fault) => ui.show(ui.git_issue(fault), cx),
                        Ok(plan) => {
                            ui.reset_input();
                            ui.git.next_request();
                            ui.git.commit = Some(Draft {
                                plan,
                                message: Line::default(),
                                confirming: false,
                                issue: None,
                            });
                            window.focus(&ui.focus, cx);
                            cx.notify();
                        }
                    }
                }))
            })
    }

    pub(super) fn commit_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Desk {
            return false;
        }
        let Some(draft) = &mut self.git.commit else {
            return false;
        };
        if self.git.updating {
            return true;
        }
        let ctrl = key.modifiers.control;
        match key.key.as_str() {
            "escape" if draft.confirming => draft.confirming = false,
            "escape" => self.reset_input(),
            _ if draft.confirming => return true,
            "enter" if ctrl => draft.confirming = !draft.message.query.trim().is_empty(),
            "enter" => (),
            "v" if ctrl => self.paste(cx),
            "a" if ctrl => draft.message.select_all(),
            "c" if ctrl && draft.message.selected() => cx.write_to_clipboard(
                ClipboardItem::new_string(draft.message.selected_text().to_owned()),
            ),
            name @ ("delete" | "backspace" | "home" | "end" | "left" | "right") => {
                draft.message.edit(name)
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    pub(super) fn commit_review(&self, draft: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let count = draft.plan.files.len();
        let token = self.git.cancel.clone();
        let ready = !draft.message.query.trim().is_empty() && self.preedit.is_empty();
        let confirming = draft.confirming;
        let remote = self.git.remote();
        let title = if confirming && remote {
            self.t(
                "确认提交到对方电脑",
                "Confirm commit on the remote computer",
            )
        } else if confirming {
            self.t("确认本地提交", "Confirm local commit")
        } else {
            self.t("仅提交已暂存内容", "Commit staged changes only")
        };
        let mut panel = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(px(12.))
            .gap(px(10.))
            .child(text(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(
                row()
                    .gap(px(5.))
                    .child(icon(BRANCH, 14., p.blue))
                    .child(
                        text(
                            format!(
                                "{} · {}",
                                self.work_scope_name().unwrap_or_default(),
                                draft.plan.branch
                            ),
                            13.,
                            p.blue,
                        )
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .child(p.badge(format!("{count} {}", self.t("个文件", "files")))),
            )
            .child(
                uniform_list(
                    "commit-files",
                    count,
                    cx.processor(move |ui, range: Range<usize>, _, _| {
                        range
                            .filter_map(|i| {
                                let file = ui.git.commit.as_ref()?.plan.files.get(i)?;
                                let path = file.path.display().to_string();
                                Some(
                                    row().h(px(25.)).child(
                                        row()
                                            .id(("commit-file", i))
                                            .size_full()
                                            .gap(px(8.))
                                            .tooltip(p.tip(path.clone()))
                                            .child(
                                                text(
                                                    file.mark,
                                                    12.,
                                                    match file.mark {
                                                        "A" => p.green,
                                                        "D" => p.red,
                                                        _ => p.blue,
                                                    },
                                                )
                                                .w(px(12.))
                                                .flex_none(),
                                            )
                                            .child(text(path, 13., p.text).min_w_0().truncate()),
                                    ),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h(px(34.)),
            )
            .child(
                text(
                    if remote {
                        self.t(
                            "仅写入对方电脑上的当前分支；不推送、不签名、不运行 Git 钩子。",
                            "Current branch on the remote computer only. No push, signing or Git hooks.",
                        )
                    } else {
                        self.t(
                            "仅写入本地分支；不推送、不签名、不运行 Git 钩子。",
                            "Local branch only. No push, signing or Git hooks.",
                        )
                    },
                    12.,
                    p.sub,
                )
                .line_height(px(18.)),
            )
            .when_some(draft.issue, |d, fault| {
                d.child(text(self.git_issue(fault), 12., p.red).line_height(px(18.)))
            });
        if confirming {
            panel = panel.child(
                text(draft.message.query.trim(), 13., p.text)
                    .p(px(9.))
                    .bg(rgb(p.rail))
                    .rounded_md(),
            );
        } else {
            panel = panel.child(row().flex_none().child(self.line_field(
                &draft.message,
                self.t("提交说明（单行）", "Commit subject"),
                p,
                cx,
            )));
        }
        if self.git.updating {
            return panel.child(text(
                if remote {
                    self.t("正在提交…", "Committing…")
                } else {
                    self.t("正在本地提交…", "Committing locally…")
                },
                13.,
                p.blue,
            ));
        }
        let action = if confirming {
            self.t("确认提交", "Commit")
        } else {
            self.t("核对提交", "Review")
        };
        let button = p
            .primary("git-commit-submit")
            .h(px(32.))
            .text_size(px(13.))
            .child(action);
        panel.child(
            row()
                .flex_none()
                .gap(px(6.))
                .child(
                    p.button("git-commit-cancel", self.t("取消", "Cancel"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if !ui.git.updating {
                                ui.reset_input();
                                cx.notify();
                            }
                        })),
                )
                .when(confirming, |d| {
                    d.child(
                        p.button("git-commit-edit", self.t("修改", "Edit"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if let Some(draft) = &mut ui.git.commit {
                                    draft.confirming = false;
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(if ready {
                    button
                        .tooltip(p.tip(if confirming { action } else { "Ctrl+Enter" }))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !Arc::ptr_eq(&ui.git.cancel, &token)
                                || ui.git.updating
                                || !ui.preedit.is_empty()
                            {
                                return;
                            }
                            if confirming {
                                ui.apply_commit(cx);
                            } else if let Some(draft) = &mut ui.git.commit {
                                draft.confirming = !draft.message.query.trim().is_empty();
                                cx.notify();
                            }
                        }))
                } else {
                    button.opacity(0.45).cursor(gpui::CursorStyle::Arrow)
                }),
        )
    }

    fn apply_commit(&mut self, cx: &mut Context<Self>) {
        let (Some((id, root)), Some(draft)) = (self.git.owner.clone(), &self.git.commit) else {
            return;
        };
        if !draft.confirming || !self.in_work_scope(id, &root) {
            return;
        }
        let plan = draft.plan.clone();
        let message = draft.message.query.clone();
        self.git.updating = true;
        let token = self.git.next_request();
        let task = cx.background_spawn(async move {
            let outcome = plan.apply(&root, &message, &token);
            (root, token, outcome)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, outcome) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !Arc::ptr_eq(&ui.git.cancel, &token) || !ui.in_work_scope(id, &root) {
                    return;
                }
                ui.git.updating = false;
                match outcome {
                    Ok(hash) => {
                        let open = ui.git.commit.is_some() && ui.page == Page::Desk;
                        ui.load_git(cx);
                        if open {
                            ui.load_log(None, cx);
                        }
                        ui.show(
                            format!(
                                "{} · {}",
                                if ui.git.remote() {
                                    ui.t("已在对方电脑上提交", "Committed on the remote computer")
                                } else {
                                    ui.t("已在本地提交", "Committed locally")
                                },
                                &hash[..8]
                            ),
                            cx,
                        );
                    }
                    Err(error) => {
                        if let Some(draft) = &mut ui.git.commit {
                            draft.confirming = false;
                            draft.issue = Some(error);
                        }
                        // A status notification may have arrived during the write.
                        // Refresh the list underneath, keeping the review and message.
                        ui.refresh_file_git(cx);
                        ui.show(ui.git_issue(error), cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}
