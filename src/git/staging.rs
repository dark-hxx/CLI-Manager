use super::reader::{Action, Change, Group, IndexEdit};
use crate::{
    style::{ADD, BACK, BRANCH, FILE, MINUS, Theme, col, icon, row, text},
    workspace::Workspace,
};
use gpui::{AppContext, Context, Div, FontWeight, Stateful, prelude::*, px, rgb};
use std::sync::Arc;

impl Workspace {
    fn index_label(&self, action: Action) -> &'static str {
        match action {
            Action::Unstage => self.t("取消暂存", "Unstage"),
            Action::Stage => self.t("暂存文件", "Stage file"),
            Action::Discard => self.t("放弃改动", "Discard changes"),
        }
    }

    /// 一行文件右侧的操作。只有远程项目提供放弃改动，仅观看时都不显示。
    pub(super) fn index_actions(&self, item: &Change) -> Vec<Action> {
        if !matches!(item.mark, "?" | "M" | "A" | "D") || !self.git_writable() {
            return Vec::new();
        }
        let mut actions = Vec::with_capacity(2);
        if self.git.remote() && item.group == Group::Working && matches!(item.mark, "M" | "D") {
            actions.push(Action::Discard);
        }
        actions.push(if item.group == Group::Staged {
            Action::Unstage
        } else {
            Action::Stage
        });
        actions
    }

    pub(super) fn index_button(
        &self,
        item: &Change,
        action: Action,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let change = item.clone();
        let token = self.git.cancel.clone();
        let glyph = match action {
            Action::Unstage => MINUS,
            Action::Stage => ADD,
            Action::Discard => BACK,
        };
        let hint = format!("{} · {}", self.index_label(action), item.path.display());
        p.icon_button(
            format!("index:{action:?}:{:?}:{}", item.group, item.path.display()),
            glyph,
        )
        .size(px(23.))
        .tooltip(p.tip(hint))
        .on_click(cx.listener(move |ui, _, _, cx| {
            cx.stop_propagation();
            if !Arc::ptr_eq(&token, &ui.git.cancel) || ui.git.edit.is_some() {
                return;
            }
            let Some(status) = ui.git.status() else {
                return;
            };
            let edit = if action == Action::Discard {
                IndexEdit::discard(status, &change)
            } else {
                IndexEdit::prepare(status, &change)
            };
            match edit {
                Ok(edit) => {
                    ui.reset_input();
                    ui.git.next_request();
                    ui.git.edit = Some(edit);
                    cx.notify();
                }
                Err(fault) => ui.show(ui.git_issue(fault), cx),
            }
        }))
    }

    pub(super) fn index_review(&self, edit: &IndexEdit, p: Theme, cx: &Context<Self>) -> Div {
        let label = self.index_label(edit.action);
        let token = self.git.cancel.clone();
        let root = self.work_scope_path();
        let discard = edit.action == Action::Discard;
        let prompt = if discard {
            self.t(
                "用暂存区里的内容覆盖对方电脑上的这个文件。未暂存的改动会丢失，无法恢复。",
                "Overwrites this file on the remote computer with its staged version. Unstaged changes are lost and cannot be recovered.",
            )
        } else if edit.partial {
            self.t(
                "此文件同时有已暂存和未暂存内容。操作将替换整个文件的暂存版本，可能丢失单独暂存的内容。工作区文件不变。",
                "This file has both staged and unstaged changes. Replacing the entire index entry may lose staged-only content. The working file stays unchanged.",
            )
        } else {
            self.t(
                "只更新这个文件的暂存状态，不修改工作区文件或提交。",
                "Only this file's index entry changes. Working files and commits stay untouched.",
            )
        };
        col().flex_1().min_h_0().child(
            col()
                .id("index-review")
                .size_full()
                .p(px(14.))
                .gap(px(12.))
                .overflow_y_scroll()
                .child(
                    row()
                        .gap(px(8.))
                        .child(icon(BRANCH, 16., p.accent))
                        .child(text(label, 15., p.text).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(
                    col()
                        .gap(px(9.))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.rail))
                        .p(px(11.))
                        .flex_none()
                        .child(
                            text(self.work_scope_name().unwrap_or_default(), 13., p.text)
                                .font_weight(FontWeight::MEDIUM)
                                .truncate(),
                        )
                        .child(
                            text(&root, 12., p.muted)
                                .truncate()
                                .id("review-path")
                                .tooltip(p.tip(root)),
                        )
                        .child(
                            row()
                                .gap(px(7.))
                                .pt(px(9.))
                                .border_t_1()
                                .border_color(rgb(p.line))
                                .child(icon(FILE, 15., p.accent))
                                .child(
                                    text(edit.change.path.display().to_string(), 13., p.text)
                                        .line_height(px(19.))
                                        .min_w_0()
                                        .flex_1(),
                                ),
                        ),
                )
                .child(
                    text(
                        prompt,
                        13.,
                        if discard {
                            p.red
                        } else if edit.partial {
                            p.accent
                        } else {
                            p.sub
                        },
                    )
                    .line_height(px(19.)),
                )
                .when(self.git.updating, |d| {
                    d.child(text(
                        if discard {
                            self.t("正在放弃改动…", "Discarding changes…")
                        } else {
                            self.t("正在更新暂存区…", "Updating index…")
                        },
                        13.,
                        p.blue,
                    ))
                })
                .when(!self.git.updating, |d| {
                    d.child(
                        row()
                            .gap(px(8.))
                            .justify_end()
                            .flex_none()
                            .child(
                                p.button("index-cancel", self.t("取消", "Cancel"))
                                    .tooltip(p.tip("Esc"))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        if !ui.git.updating {
                                            ui.git.edit = None;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                p.primary("index-apply")
                                    .h(px(32.))
                                    .text_size(px(13.))
                                    .child(label)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        if Arc::ptr_eq(&ui.git.cancel, &token) {
                                            ui.apply_index_edit(cx);
                                        }
                                    })),
                            ),
                    )
                }),
        )
    }

    fn apply_index_edit(&mut self, cx: &mut Context<Self>) {
        let (Some((owner, root)), Some(edit)) = (self.git.owner.clone(), self.git.edit.clone())
        else {
            return;
        };
        if self.git.updating || !self.in_work_scope(owner, &root) {
            return;
        }
        self.git.updating = true;
        let token = self.git.next_request();
        let action = edit.action;
        let task = cx.background_spawn(async move {
            let outcome = edit.apply(&root, &token);
            (root, token, outcome)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, outcome) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !Arc::ptr_eq(&ui.git.cancel, &token) || !ui.in_work_scope(owner, &root) {
                    return;
                }
                let message = match outcome {
                    Err(fault) => ui.git_issue(fault),
                    Ok(()) => match action {
                        Action::Stage => ui.t("已暂存文件", "File staged"),
                        Action::Unstage => ui.t(
                            "已取消暂存，工作区文件不变",
                            "Unstaged. Working file unchanged.",
                        ),
                        Action::Discard => ui.t("已放弃改动", "Changes discarded"),
                    },
                };
                let list = std::mem::take(&mut ui.git.changes);
                ui.load_git(cx);
                ui.git.changes = list;
                ui.show(message, cx);
            });
        })
        .detach();
        cx.notify();
    }
}
