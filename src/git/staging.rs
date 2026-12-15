use super::reader::{Change, Group, IndexEdit};
use crate::{
    style::{ADD, BRANCH, FILE, MINUS, Theme, col, icon, row, text},
    workspace::Workspace,
};
use gpui::{AppContext, Context, Div, FontWeight, Stateful, prelude::*, px, rgb};
use std::sync::Arc;

impl Workspace {
    fn index_label(&self, group: Group) -> &'static str {
        if group == Group::Staged {
            self.t("取消暂存", "Unstage")
        } else {
            self.t("暂存文件", "Stage file")
        }
    }

    pub(super) fn index_button(
        &self,
        item: &Change,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let change = item.clone();
        let token = self.git.cancel.clone();
        let glyph = if item.group == Group::Staged {
            MINUS
        } else {
            ADD
        };
        let hint = format!("{} · {}", self.index_label(item.group), item.path.display());
        p.icon_button(
            format!("index:{:?}:{}", item.group, item.path.display()),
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
            match IndexEdit::prepare(status, &change) {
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
        let label = self.index_label(edit.change.group);
        let token = self.git.cancel.clone();
        let root = self
            .project_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let prompt = if edit.partial {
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
                            text(
                                self.project()
                                    .map(|project| project.name.as_str())
                                    .unwrap_or_default(),
                                13.,
                                p.text,
                            )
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
                    text(prompt, 13., if edit.partial { p.accent } else { p.sub })
                        .line_height(px(19.)),
                )
                .when(self.git.updating, |d| {
                    d.child(text(
                        self.t("正在更新暂存区…", "Updating index…"),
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
        if self.git.updating
            || self.project_id() != Some(owner)
            || self.project_dir() != Some(root.as_path())
        {
            return;
        }
        self.git.updating = true;
        let token = self.git.next_request();
        let staged = edit.change.group != Group::Staged;
        let task = cx.background_spawn(async move {
            let outcome = edit.apply(&root, &token);
            (root, token, outcome)
        });
        cx.spawn(async move |this, cx| {
            let (root, token, outcome) = task.await;
            let _ = this.update(cx, |ui, cx| {
                if !Arc::ptr_eq(&ui.git.cancel, &token)
                    || ui.project_id() != Some(owner)
                    || ui.project_dir() != Some(root.as_path())
                {
                    return;
                }
                let message = match outcome {
                    Ok(()) if staged => ui.t("已暂存文件", "File staged"),
                    Ok(()) => ui.t(
                        "已取消暂存，工作区文件不变",
                        "Unstaged. Working file unchanged.",
                    ),
                    Err(fault) => ui.git_issue(fault),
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
