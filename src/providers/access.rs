//! 目录与 CLI Home 共用一份检测结果。预览只保存脱敏摘要，确认时重新计算实际内容。
use super::{Surface, Tool, Workspace, settings_import::Import};
use crate::{provider::global, style::*};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, relative, rgb, rgba};

#[derive(Default)]
pub(super) struct Access {
    pub tool: Option<Tool>,
    pub status: Option<Result<global::Status, String>>,
    pub loading: bool,
    notify_scan: bool,
    scan: u64,
    pub epoch: u64,
    pub dialog: Option<Dialog>,
}

pub(super) enum Dialog {
    Read,
    Choose,
    Review(global::Preview),
    Confirm(global::Preview),
    Import(Import),
    Importing,
    SavingImport { ids: Vec<u64>, common: Vec<Tool> },
    Writing,
    Failed(String),
}

impl Access {
    pub fn busy(&self) -> bool {
        matches!(
            self.dialog,
            Some(Dialog::Writing | Dialog::Importing | Dialog::SavingImport { .. })
        )
    }

    pub fn current(&self, tool: Tool, id: u64) -> bool {
        self.tool == Some(tool) && matches!(&self.status,Some(Ok(s)) if s.matches.as_slice()==[id])
    }
}

impl Workspace {
    pub(crate) fn scan_global(&mut self, cx: &mut Context<Self>) {
        if !self.in_catalog() {
            return;
        }
        let tool = self.provider_tool;
        let state = &mut self.catalog.access;
        if state.tool != Some(tool) {
            state.status = None;
        }
        state.tool = Some(tool);
        state.loading = true;
        state.scan += 1;
        let scan = state.scan;
        let prefs = self.prefs.clone();
        cx.spawn(async move |view, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { global::inspect(&prefs, tool) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                let state = &mut ui.catalog.access;
                if state.scan == scan && state.tool == Some(tool) {
                    state.loading = false;
                    let notify = std::mem::take(&mut state.notify_scan);
                    let error = status.as_ref().err().cloned();
                    state.status = Some(status);
                    if notify && ui.in_catalog() && ui.provider_tool == tool {
                        ui.show(
                            error.unwrap_or_else(|| {
                                ui.t(
                                    "目录及全局状态已刷新",
                                    "Catalog and global status refreshed",
                                )
                                .into()
                            }),
                            cx,
                        );
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.catalog.menu = None;
        self.catalog.reset_results();
        self.catalog.access.notify_scan = true;
        self.scan_global(cx);
        cx.notify();
    }

    pub(super) fn global_eligible(&self, id: u64) -> bool {
        self.prefs.can_route(self.provider_tool, id)
            && self
                .prefs
                .providers
                .iter()
                .any(|p| p.id == id && p.managed.is_some())
    }

    pub(super) fn close_access(&mut self, cx: &mut Context<Self>) {
        if !self.catalog.access.busy() {
            self.catalog.access.epoch += 1;
            self.catalog.access.dialog = None;
            cx.notify();
        }
    }

    pub(super) fn begin_access(&mut self, dialog: Dialog, cx: &mut Context<Self>) -> u64 {
        self.preedit.clear();
        self.cursor = None;
        self.catalog.menu = None;
        self.catalog.searching = false;
        self.catalog.keyboard_focus = false;
        self.catalog.editing_home = false;
        if let Some(draft) = &mut self.catalog.common {
            draft.focused = false;
        }
        let state = &mut self.catalog.access;
        state.epoch += 1;
        state.dialog = Some(dialog);
        cx.notify();
        state.epoch
    }

    pub(super) fn preview_global(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.catalog.access.busy() {
            return;
        }
        if self
            .catalog
            .common
            .as_ref()
            .is_some_and(|d| d.dirty() || d.pending.is_some())
        {
            self.show(
                self.t(
                    "请先保存或放弃通用配置更改",
                    "Save or discard common edits first.",
                ),
                cx,
            );
            return;
        }
        let epoch = self.begin_access(Dialog::Read, cx);
        let tool = self.provider_tool;
        let prefs = self.prefs.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { global::preview(&prefs, tool, id) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.catalog.access.epoch != epoch || !ui.in_catalog() || tool != ui.provider_tool
                {
                    return;
                }
                ui.catalog.access.dialog = Some(match result {
                    Ok(preview) => Dialog::Review(preview),
                    Err(message) => Dialog::Failed(message),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn confirm_global(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Review(_)) = &self.catalog.access.dialog
            && let Some(Dialog::Review(plan)) = self.catalog.access.dialog.take()
        {
            self.begin_access(Dialog::Confirm(plan), cx);
        }
    }

    pub(super) fn write_global(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        if self.agents.setup_busy {
            self.show(
                self.t("请等待 Hook 操作结束", "Wait for hook setup to finish."),
                cx,
            );
            return;
        }
        if !matches!(self.catalog.access.dialog, Some(Dialog::Confirm(_))) {
            return;
        }
        let Some(Dialog::Confirm(plan)) = self.catalog.access.dialog.take() else {
            return;
        };
        let restoring = plan.provider.is_none();
        let prefs = self.prefs.clone();
        let epoch = self.begin_access(Dialog::Writing, cx);
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { global::commit(&prefs, plan) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.catalog.access.epoch != epoch {
                    return;
                }
                ui.catalog.access.dialog = None;
                if ui.catalog.surface == Surface::Home && ui.in_catalog() {
                    ui.inspect_provider_home(cx);
                }
                ui.scan_global(cx);
                match result {
                    Ok(()) => {
                        let msg = if restoring {
                            ui.t("已还原 CLI Home 备份", "CLI Home backup restored")
                        } else {
                            ui.t(
                                "已应用到 CLI Home，原配置已加密备份",
                                "Applied to CLI Home. Previous files backed up securely.",
                            )
                        };
                        ui.show(msg, cx);
                    }
                    Err(message) => ui.catalog.access.dialog = Some(Dialog::Failed(message)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn access_dialog(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let dialog = self.catalog.access.dialog.as_ref()?;
        let title = match dialog {
            Dialog::Read => self.t("正在读取…", "Reading…"),
            Dialog::Choose => self.t("选择全局供应商", "Choose global provider"),
            Dialog::Review(_) => self.t("全局配置差异", "Global changes"),
            Dialog::Confirm(_) => self.t("确认更改全局配置？", "Change global settings?"),
            Dialog::Writing => self.t("正在写入 CLI Home…", "Writing CLI Home…"),
            Dialog::Import(_) | Dialog::Importing | Dialog::SavingImport { .. } => {
                self.t("从 CC Switch 导入", "Import from CC Switch")
            }
            Dialog::Failed(_) => self.t("操作未完成", "Operation not completed"),
        };
        let busy = self.catalog.access.busy();
        let content = match dialog {
            Dialog::Choose => self.global_choices(p, cx),
            Dialog::Review(plan) | Dialog::Confirm(plan) => {
                self.global_changes(plan, matches!(dialog, Dialog::Confirm(_)), p, cx)
            }
            Dialog::Import(data) => self.import_content(data, p, cx),
            Dialog::Failed(message) => col()
                .gap(px(16.))
                .child(text(message, 13., p.red))
                .child(row().justify_end().child(self.cancel_access(p, cx))),
            _ => col().child(text(self.t("请稍候…", "Please wait…"), 13., p.muted)),
        };
        let sheet = col()
            .occlude()
            .min_h_0()
            .max_h(relative(0.9))
            .w(relative(0.88))
            .max_w(px(710.))
            .p(px(20.))
            .gap(px(16.))
            .bg(rgb(p.panel))
            .rounded_xl()
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .child(
                row()
                    .flex_none()
                    .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .when(!busy, |el| {
                        el.child(
                            p.icon_button("access-close", CROSS)
                                .tooltip(p.tip(self.t("关闭  Esc", "Close  Esc")))
                                .on_click(cx.listener(|ui, _, _, cx| ui.close_access(cx))),
                        )
                    }),
            )
            .child(content);
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000099))
                .child(
                    div()
                        .id("access-background")
                        .absolute()
                        .inset_0()
                        .on_click(cx.listener(|ui, _, _, cx| ui.close_access(cx))),
                )
                .child(sheet),
        )
    }

    pub(super) fn cancel_access(&self, p: Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        p.button("cancel-access", self.t("取消", "Cancel"))
            .on_click(cx.listener(|ui, _, _, cx| ui.close_access(cx)))
    }
}
