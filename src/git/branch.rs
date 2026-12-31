//! 切换或新建远程项目的分支。先核对再执行，本机面板没有这两项。
use super::reader::{BranchEdit, Fault, Target};
use crate::{
    find::Line,
    style::{BRANCH, Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, ClipboardItem, Context, Div, FontWeight, Keystroke, Window, prelude::*, px,
};
use std::sync::Arc;

pub(super) struct Draft {
    edit: BranchEdit,
    name: Line,
    issue: Option<Fault>,
}

impl Draft {
    pub(super) fn insert(&mut self, text: &str) {
        if matches!(self.edit.target, Target::Create(_)) {
            self.name.insert(text, 200);
            self.issue = None;
        }
    }

    fn ready(&self) -> bool {
        matches!(self.edit.target, Target::Switch(_)) || !self.name.query.trim().is_empty()
    }
}

impl Workspace {
    pub(super) fn review_branch(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git.updating || !self.git_writable() {
            return;
        }
        let Some(status) = self.git.status() else {
            return;
        };
        match BranchEdit::prepare(status, target) {
            Err(fault) => self.show(self.git_issue(fault), cx),
            Ok(edit) => {
                self.reset_input();
                self.git.next_request();
                self.git.branch = Some(Draft {
                    edit,
                    name: Line::default(),
                    issue: None,
                });
                window.focus(&self.focus, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn branch_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Desk {
            return false;
        }
        let Some(draft) = &mut self.git.branch else {
            return false;
        };
        if self.git.updating {
            return true;
        }
        let ctrl = key.modifiers.control;
        match key.key.as_str() {
            "escape" => self.git.branch = None,
            // 切换会改写文件，只能点按钮确认。
            "enter" if matches!(draft.edit.target, Target::Create(_)) => self.apply_branch(cx),
            "v" if ctrl => self.paste(cx),
            "a" if ctrl => draft.name.select_all(),
            "c" if ctrl && draft.name.selected() => cx.write_to_clipboard(
                ClipboardItem::new_string(draft.name.selected_text().to_owned()),
            ),
            name @ ("delete" | "backspace" | "home" | "end" | "left" | "right") => {
                draft.name.edit(name);
                draft.issue = None;
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    pub(super) fn branch_review(&self, draft: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let token = self.git.cancel.clone();
        let (title, note, route) = match &draft.edit.target {
            Target::Switch(name) => (
                self.t("切换分支", "Switch branch"),
                self.t(
                    "会改写对方电脑上这个项目的文件。未提交的改动会保留；如果会被覆盖，则不切换。",
                    "Files in this project on the remote computer will change. Uncommitted changes are kept. Nothing is switched if they would be overwritten.",
                ),
                format!(
                    "{} → {}",
                    draft.edit.branch,
                    name.strip_prefix("refs/heads/").unwrap_or(name)
                ),
            ),
            Target::Create(_) => (
                self.t("新建分支", "New branch"),
                self.t(
                    "从当前提交新建分支并切换过去，文件不变。",
                    "Creates a branch at the current commit and switches to it. Files stay unchanged.",
                ),
                draft.edit.branch.clone(),
            ),
        };
        let ready = draft.ready() && self.preedit.is_empty();
        let panel = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(px(14.))
            .gap(px(12.))
            .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(
                text(self.work_scope_name().unwrap_or_default(), 13., p.text)
                    .font_weight(FontWeight::MEDIUM)
                    .truncate(),
            )
            .child(
                row()
                    .gap(px(7.))
                    .child(icon(BRANCH, 14., p.blue))
                    .child(text(route, 13., p.blue).flex_1().min_w_0().truncate()),
            )
            .when(matches!(draft.edit.target, Target::Create(_)), |d| {
                d.child(row().flex_none().child(self.line_field(
                    &draft.name,
                    self.t("分支名", "Branch name"),
                    p,
                    cx,
                )))
            })
            .child(text(note, 13., p.sub).line_height(px(19.)))
            .when_some(draft.issue, |d, fault| {
                d.child(text(self.git_issue(fault), 12., p.red).line_height(px(18.)))
            });
        if self.git.updating {
            return panel.child(text(
                self.t("正在切换分支…", "Switching branch…"),
                13.,
                p.blue,
            ));
        }
        let apply = p
            .primary("branch-apply")
            .h(px(32.))
            .text_size(px(13.))
            .child(title);
        panel.child(
            row()
                .gap(px(8.))
                .justify_end()
                .flex_none()
                .child(
                    p.button("branch-cancel", self.t("取消", "Cancel"))
                        .tooltip(p.tip("Esc"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if !ui.git.updating {
                                ui.git.branch = None;
                                cx.notify();
                            }
                        })),
                )
                .child(if ready {
                    apply.on_click(cx.listener(move |ui, _, _, cx| {
                        if Arc::ptr_eq(&ui.git.cancel, &token) {
                            ui.apply_branch(cx);
                        }
                    }))
                } else {
                    apply.opacity(0.45).cursor(gpui::CursorStyle::Arrow)
                }),
        )
    }

    fn apply_branch(&mut self, cx: &mut Context<Self>) {
        let (Some((owner, root)), Some(draft)) = (self.git.owner.clone(), &self.git.branch) else {
            return;
        };
        if self.git.updating
            || !draft.ready()
            || !self.preedit.is_empty()
            || !self.in_work_scope(owner, &root)
        {
            return;
        }
        let mut edit = draft.edit.clone();
        if let Target::Create(name) = &mut edit.target {
            *name = draft.name.query.trim().to_owned();
        }
        self.git.updating = true;
        let token = self.git.next_request();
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
                ui.git.updating = false;
                // 名字有问题时留在原处修改；其他失败要重新读取后再确认。
                if let Err(fault @ (Fault::BranchName | Fault::BranchExists)) = outcome
                    && let Some(draft) = &mut ui.git.branch
                {
                    draft.issue = Some(fault);
                    cx.notify();
                    return;
                }
                let message = match outcome {
                    Ok(()) => ui.t("已切换分支", "Branch switched"),
                    Err(fault) => ui.git_issue(fault),
                };
                ui.load_git(cx);
                ui.show(message, cx);
            });
        })
        .detach();
        cx.notify();
    }
}
