use super::{Workspace, access::Dialog, details::card};
use crate::{provider::global::Preview, style::*};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb};

impl Workspace {
    pub(super) fn current_badge(&self, p: Theme) -> Div {
        p.badge(self.t("当前全局", "Global"))
            .bg(rgb(p.active))
            .text_color(rgb(p.green))
    }

    pub(super) fn global_button(
        &self,
        id: u64,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let ready = self.global_eligible(id);
        p.button(("global-preview", id), "")
            .child(icon("Globe", 14., p.sub))
            .child(self.t("预览全局应用", "Preview global changes"))
            .when(ready, |el| {
                el.on_click(cx.listener(move |ui, _, _, cx| ui.preview_global(Some(id), cx)))
            })
            .when(!ready, |el| {
                el.opacity(0.5).cursor_default().tooltip(p.tip(self.t(
                    "请先启用供应商并补全配置与密钥",
                    "Enable provider and complete settings and credentials first.",
                )))
            })
    }

    pub(super) fn global_panel(&self, saved: bool, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.catalog.access;
        let status = state
            .status
            .as_ref()
            .filter(|_| state.tool == Some(self.provider_tool));
        let mut panel = card(p).flex_none().child(
            row()
                .gap(px(8.))
                .child(icon("Globe", 18., p.accent))
                .child(
                    text(self.t("全局供应商", "Global provider"), 15., p.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(div().flex_1())
                .when(!state.loading, |el| {
                    el.child(
                        p.icon_button("global-refresh", REFRESH)
                            .tooltip(
                                p.tip(self.t("检查当前全局配置", "Check current global settings")),
                            )
                            .on_click(cx.listener(|ui, _, _, cx| ui.scan_global(cx))),
                    )
                }),
        );
        if !saved {
            return panel.child(text(
                self.t(
                    "先保存或重新载入 Home，再管理全局配置。",
                    "Save or reload this Home before managing global settings.",
                ),
                13.,
                p.muted,
            ));
        }
        if state.loading || status.is_none() {
            return panel.child(text(
                self.t("正在核对本机配置…", "Checking local settings…"),
                13.,
                p.muted,
            ));
        }
        let s = match status {
            Some(Ok(s)) => s,
            Some(Err(message)) => return panel.child(text(message, 13., p.red)),
            None => return panel,
        };
        let label = match s.matches.as_slice() {
            [id] => self
                .prefs
                .providers
                .iter()
                .find(|v| v.id == *id)
                .map_or("—", |v| v.name.as_str()),
            [] => self.t("未匹配到已保存的供应商", "No matching saved provider"),
            _ => self.t("多条配置相同，无法唯一识别", "Multiple matching providers"),
        };
        panel = panel
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(text(self.t("当前全局", "Current global"), 13., p.sub))
                    .child(text(label, 14., p.text).min_w_0().truncate())
                    .when(s.drift, |el| {
                        el.child(p.badge(self.t("其他设置有差异", "Settings differ")))
                    }),
            )
            .child(text(
                self.t(
                    "仅核对本机配置文件，不代表进程中的环境变量或工作区默认。",
                    "Based on files, not environment overrides or the workspace default.",
                ),
                12.,
                p.sub,
            ));
        let restore = matches!(s.restore, Ok(true));
        if let Err(reason) = &s.restore {
            panel = panel.child(text(reason, 12., p.red));
        }
        panel.child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    p.button(
                        "global-select",
                        self.t("选择供应商并预览", "Choose provider and preview"),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.begin_access(Dialog::Choose, cx);
                    })),
                )
                .child(
                    p.button("global-revert", "")
                        .child(icon(HISTORY, 14., p.sub))
                        .child(self.t("还原上次备份", "Restore backup"))
                        .when(!restore, |el| {
                            el.opacity(0.45).cursor_default().tooltip(
                                p.tip(self.t("没有可安全还原的备份", "No safe backup to restore")),
                            )
                        })
                        .when(restore, |el| {
                            el.on_click(cx.listener(|ui, _, _, cx| ui.preview_global(None, cx)))
                        }),
                ),
        )
    }

    pub(super) fn global_choices(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let items = self
            .prefs
            .providers
            .iter()
            .filter(|item| item.tool == tool && item.managed.is_some());
        let empty = items.clone().next().is_none();
        col().gap(px(10.)).min_h_0()
            .child(text(self.t("仅可选择已启用且就绪的托管供应商。此步骤不会写文件。","Only enabled, ready managed providers can be selected. This step does not write files."),13.,p.sub))
            .when(empty,|el|el.child(text(self.t("请先在目录中新增或导入供应商。","Add or import a provider first."),14.,p.text)))
            .child(col().id("global-choices").min_h_0().max_h(px(360.)).overflow_y_scroll().gap(px(6.)).children(items.map(|item|{
                let id=item.id;
                let ready=self.global_eligible(id);
                row().id(("global-choice",id)).flex_none().h(px(44.)).px(px(10.)).gap(px(8.)).rounded_md().bg(rgb(p.rail))
                    .child(text(&item.name,14.,p.text).min_w_0().truncate())
                    .when(self.catalog.access.current(tool,id),|el|el.child(self.current_badge(p)))
                    .child(div().flex_1())
                    .when(ready,|el|el.cursor_pointer().hover(move |s|s.bg(rgb(p.hover)))
                        .child(text(self.t("预览","Preview"),13.,p.accent)).child(icon(CHEVRON,14.,p.accent))
                        .on_click(cx.listener(move|ui,_,_,cx|ui.preview_global(Some(id),cx))))
                    .when(!ready,|el|el.opacity(0.65).child(text(self.t("已禁用或未就绪","Disabled or not ready"),13.,p.muted)))
            })))
    }

    pub(super) fn global_changes(
        &self,
        plan: &Preview,
        confirm: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let restore = plan.provider.is_none();
        let mut body = col()
            .gap(px(10.))
            .min_h_0()
            .id("global-diff")
            .overflow_y_scroll();
        let target = plan
            .provider
            .and_then(|id| self.prefs.providers.iter().find(|v| v.id == id));
        let name = target.map_or(self.t("还原上次备份", "Restore backup"), |v| {
            v.name.as_str()
        });
        body = body
            .child(
                text(format!("{} · {name}", plan.tool.label()), 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(plan.dir.display().to_string(), 13., p.sub));
        if let Some(m) = target.and_then(|v| v.managed.as_ref()) {
            body = body.child(text(
                format!(
                    "{}  ·  {}",
                    m.base_url,
                    m.request_model(plan.tool, self.prefs.common(plan.tool))
                ),
                13.,
                p.text,
            ));
        }
        for change in plan.changes.iter().filter(|_| !confirm) {
            body = body.child(
                col()
                    .flex_none()
                    .p(px(12.))
                    .rounded_md()
                    .bg(rgb(p.rail))
                    .gap(px(6.))
                    .child(row().gap(px(8.)).child(p.badge(change.action)).child(text(
                        &change.name,
                        14.,
                        p.text,
                    )))
                    .child(text(change.fields.join("   "), 12., p.sub)),
            );
        }
        if plan.changes.is_empty() {
            body = body.child(text(
                self.t(
                    "配置一致，无需写入。",
                    "Already up to date. Nothing to write.",
                ),
                13.,
                p.green,
            ));
        } else {
            let msg = if restore {
                self.t("将还原上次应用前的原件，并移除当时新建的配置文件。还原成功后清除本次备份。",
                "Restore the original files and remove files created by the last apply. The backup is removed after restoration.")
            } else {
                self.t("将替换此 Home 的当前认证，API 密钥会明文保存在 CLI 配置中。原文件加密备份，仅保留上一版。不会改变项目绑定。",
                "This replaces authentication in this Home. The API key is saved in plaintext in CLI files. Only the previous version is kept as an encrypted backup. Project bindings are unchanged.")
            };
            body = body.child(text(msg, 13., p.sub)).child(text(
                self.t(
                    "影响所有使用此目录的客户端。操作前请退出相关 CLI。",
                    "All clients using this Home are affected. Close those CLIs before continuing.",
                ),
                13.,
                p.red,
            ));
            if plan.http {
                body = body.child(text(
                    self.t(
                        "HTTP 未加密，密钥和对话可能被截获。",
                        "HTTP is unencrypted. Keys and conversations may be intercepted.",
                    ),
                    13.,
                    p.red,
                ));
            }
        }
        let apply = if restore {
            self.t("确认还原", "Restore backup")
        } else {
            self.t("确认应用", "Apply globally")
        };
        col().min_h_0().gap(px(14.)).child(body).child(
            row()
                .flex_none()
                .gap(px(10.))
                .justify_end()
                .child(self.cancel_access(p, cx))
                .when(!plan.changes.is_empty(), |el| {
                    el.child(
                        p.primary("global-commit")
                            .child(if confirm {
                                apply
                            } else {
                                self.t("继续确认", "Review and confirm")
                            })
                            .when(confirm, |el| el.bg(rgb(p.red)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if confirm {
                                    ui.write_global(cx);
                                } else {
                                    ui.confirm_global(cx);
                                }
                            })),
                    )
                }),
        )
    }
}
