mod form;
use super::mix;
use crate::{
    plugins::{Action, Item, Kind, Preview, Status},
    style::*,
    workspace::Workspace,
};
use gpui::{Div, FontWeight, Stateful, prelude::*, px, rgb};

fn control(
    button: Stateful<Div>,
    enabled: bool,
    cx: &Context<Workspace>,
    action: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
) -> Stateful<Div> {
    if enabled {
        button.on_click(cx.listener(move |ui, _, _, cx| action(ui, cx)))
    } else {
        button.opacity(0.45).cursor_default()
    }
}

fn notice(p: Theme, glyph: &'static str, color: u32, message: &str) -> Div {
    row()
        .flex_none()
        .items_start()
        .gap(px(8.))
        .p(px(10.))
        .rounded(px(8.))
        .bg(rgb(mix(p.panel, color, 7)))
        .child(icon(glyph, 15., color))
        .child(text(message, 12., p.sub).flex_1().min_w_0())
}

impl Workspace {
    pub(crate) fn local_plugin_kind(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::Native => self.t("原生", "Native"),
            Kind::Declarative => self.t("声明式", "Declarative"),
            Kind::Resource => self.t("资源", "Resource"),
        }
    }

    pub(crate) fn plugin_notices(&self, m: &crate::plugins::Manifest, p: Theme) -> Option<Div> {
        use crate::plugins::capabilities::ACTIVITY;
        let issue = m.compatible().err();
        if issue.is_none() && !m.shares_activity() {
            return None;
        }
        let mut body = col().gap(px(6.)).flex_none().min_w_0();
        if let Some(e) = issue {
            body = body.child(notice(p, "CircleAlert", p.red, &e.to_string()));
        }
        if m.shares_activity() {
            let info = if m.requests(ACTIVITY) && m.needs_grant(false) {
                self.t(
                    "需授权：分享聚合智能体状态。未授权不能启动，撤销后停止。",
                    "Required: share aggregate agent status. Revoking stops this plugin.",
                )
            } else {
                self.t(
                    "可选授权：分享聚合智能体状态，不含终端内容。",
                    "Optional: share aggregate agent status, without terminal content.",
                )
            };
            body = body.child(notice(p, "ShieldAlert", p.blue, info));
            if m.requests(crate::plugins::events::AGENT) {
                body = body.child(text(
                    self.t(
                        "授权后同时分享新的 Hook 事件类型，不含路径、标识或会话内容。",
                        "Also shares new Hook event types; no paths, IDs or transcript.",
                    ),
                    12.,
                    p.sub,
                ));
            }
        }
        Some(body)
    }

    pub(crate) fn local_plugin_preview(&self, m: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let previous = self.plugins.items.iter().find(|it| it.manifest.id == m.id);
        let running = previous.is_some_and(|it| matches!(it.status, Status::Running(_)));
        let (label, version) = if let Some(old) = previous {
            (
                self.t("确认更新", "Update plugin"),
                format!("v{} → v{}", old.manifest.version, m.version),
            )
        } else {
            (
                self.t("确认安装", "Install plugin"),
                format!("v{}", m.version),
            )
        };
        let available = !self.plugins.busy;
        let unsigned = m.origin == crate::plugins::trust::Origin::Developer
            && !crate::plugins::bundled::genuine(m);
        let label = if unsigned && previous.is_none() {
            self.t("仍然安装", "Install anyway")
        } else {
            label
        };
        let risk = self.t(
            "原生插件运行时不受沙箱隔离，拥有当前用户的系统权限。请仅安装来自可信来源的插件。",
            "Native plugins run outside a sandbox with your user privileges. Install only from trusted sources.",
        );
        let detail = format!(
            "{}  ·  {}  ·  {}",
            m.id,
            self.local_plugin_kind(m.kind),
            m.target
        );
        let hint = if running && m.needs_grant(false) {
            notice(
                p,
                "CircleAlert",
                p.red,
                self.t(
                    "更新将停止此插件。新版需要重新授权后手动启动。",
                    "The plugin will stop. Grant permission again before starting.",
                ),
            )
        } else if running {
            let info = if previous.is_some_and(|item| {
                item.manifest
                    .contributes
                    .commands
                    .iter()
                    .any(|cmd| cmd.terminal())
            }) {
                self.t("请先断开此插件的终端。确认后重启插件，失败恢复旧版。","Disconnect its terminals first. The plugin restarts after confirmation and rolls back on failure.")
            } else {
                self.t(
                    "确认后仅重启此插件，启动失败自动恢复旧版。",
                    "Only this plugin restarts. Startup failure restores the previous version.",
                )
            };
            notice(p, "CircleAlert", p.blue, info)
        } else if previous.is_some() {
            text(
                self.t(
                    "保留启用状态和数据，不自动启动。",
                    "Keeps enabled state and data without starting.",
                ),
                12.,
                p.muted,
            )
        } else {
            text(
                self.t(
                    "安装后默认禁用，不自动启动。",
                    "New plugins stay disabled until enabled.",
                ),
                12.,
                p.muted,
            )
        };
        let confirm = row()
            .gap(px(8.))
            .justify_end()
            .child(control(
                p.button("plugins-cancel", self.t("取消", "Cancel")),
                available,
                cx,
                |ui, cx| ui.plugin_cancel(cx),
            ))
            .child(control(
                p.primary("plugins-accept").child(label),
                available && self.workspace_writable(),
                cx,
                |ui, cx| ui.plugin_action(Action::Install, cx),
            ));
        p.settings_card()
            .p(px(16.))
            .gap(px(10.))
            .border_color(rgb(mix(p.panel, p.accent, 50)))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(p.home(m.glyph("Package"), 17., p.accent))
                    .child(
                        text(m.display_name(self.lang()), 14., p.text)
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text(version, 12., p.sub)),
            )
            .child(text(detail, 12., p.sub))
            .when_some(self.plugin_notices(m, p), |d, info| d.child(info))
            .when(previous.is_some() && m.shares_activity(), |d| {
                d.child(text(
                    self.t(
                        "更新后需重新授权分享状态。",
                        "Grant status access again after updating.",
                    ),
                    12.,
                    p.accent,
                ))
            })
            .child(text(
                self.plugin_origin(m.origin, m),
                12.,
                if unsigned { p.red } else { p.sub },
            ))
            .child(
                text(
                    format!("{}: {}", self.t("来源", "Source"), m.source),
                    12.,
                    p.sub,
                )
                .truncate()
                .id("plugins-preview-source")
                .tooltip(p.tip(m.source.clone())),
            )
            .child(
                text(
                    format!("{}: {}", self.t("入口", "Entry"), m.entry),
                    12.,
                    p.muted,
                )
                .truncate()
                .id("plugins-preview-entry")
                .tooltip(p.tip(m.entry.clone())),
            )
            .when(
                previous.is_some() && !m.meta.changelog.trim().is_empty(),
                |d| {
                    d.child(text(self.t("本次更新", "Release notes"), 12., p.text))
                        .child(text(&m.meta.changelog, 12., p.sub))
                },
            )
            .when(
                !m.description(self.lang()).is_empty()
                    && (previous.is_none() || m.meta.changelog.trim().is_empty()),
                |d| d.child(text(m.description(self.lang()), 12., p.sub).line_clamp(3)),
            )
            .when(m.kind == Kind::Native, |d| {
                d.child(notice(
                    p,
                    "ShieldAlert",
                    if unsigned { p.red } else { p.accent },
                    risk,
                ))
            })
            .when(m.kind != Kind::Native, |d| {
                d.child(notice(
                    p,
                    "Info",
                    p.blue,
                    self.t(
                        "声明式扩展仅使用宿主提供的操作，不会启动独立程序。",
                        "Data-only packages cannot launch a process.",
                    ),
                ))
            })
            .when(
                !m.contributes.commands.is_empty() || !m.contributes.settings.is_empty(),
                |d| {
                    d.child(text(
                        format!(
                            "{}: {}  ·  {}: {}  ·  {}: {}  ·  {}: {}",
                            self.t("命令", "Commands"),
                            m.contributes.commands.len(),
                            self.t("菜单", "Menus"),
                            m.contributes.menus.len(),
                            self.t("设置", "Settings"),
                            m.contributes.settings.len(),
                            self.t("状态栏", "Status bar"),
                            usize::from(m.contributes.status_bar.is_some())
                        ),
                        12.,
                        p.sub,
                    ))
                },
            )
            .child(hint)
            .child(confirm)
    }

    pub(crate) fn plugin_toggle(&self, item: &Item, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let id = &item.manifest.id;
        let editable =
            self.workspace_writable() && !self.plugins.busy && self.plugins.preview.is_none();
        let toggle = if matches!(item.status, Status::Running(_)) {
            self.t("禁用插件并停止运行", "Disable and stop plugin")
        } else if item.enabled {
            self.t("禁用插件", "Disable plugin")
        } else {
            self.t("启用插件", "Enable plugin")
        };
        let blocked = matches!(item.status, Status::Blocked(_));
        let enabled = item.enabled;
        let key = id.clone();
        control(
            self.switch_view(format!("plugin-toggle-{id}"), enabled, p)
                .tooltip(p.tip(toggle)),
            editable && self.plugins.confirm.is_none() && (!blocked || enabled),
            cx,
            move |ui, cx| {
                ui.market.focused = false;
                ui.preedit.clear();
                let action = if enabled {
                    Action::Disable(key.clone())
                } else {
                    Action::Enable(key.clone())
                };
                ui.plugin_action(action, cx)
            },
        )
    }

    pub(crate) fn plugin_status_label(&self, item: &Item, p: Theme) -> (&'static str, u32) {
        match item.status {
            Status::Disabled => (self.t("已禁用", "Disabled"), p.muted),
            Status::Ready | Status::Running(_) if item.manifest.has_lazy_card() => {
                (self.t("已启用", "Enabled"), p.green)
            }
            Status::Ready if item.manifest.kind == Kind::Native => {
                (self.t("已启用", "Enabled"), p.blue)
            }
            Status::Ready => (self.t("已启用", "Enabled"), p.green),
            Status::Running(_) => (self.t("插件运行中", "Plugin running"), p.green),
            Status::Unresponsive => (self.t("插件无响应", "Plugin unresponsive"), p.red),
            Status::Blocked(_) => (self.t("已阻止", "Blocked"), p.red),
            Status::Failed(_) => (self.t("异常", "Error"), p.red),
        }
    }

    pub(crate) fn plugin_card_buttons(
        &self,
        item: &Item,
        p: Theme,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let ready = self.workspace_writable()
            && !self.plugins.busy
            && self.plugins.preview.is_none()
            && self.plugins.confirm.is_none()
            && !item.needs_activity_grant();
        let retry = matches!(item.status, Status::Failed(_) | Status::Unresponsive);
        item.shortcuts_at(crate::plugins::CARD, self.lang())
            .into_iter()
            .enumerate()
            .map(|(index, shortcut)| {
                let key = format!("plugin-card-{}-{}", item.manifest.id, shortcut.command);
                let (button, color) = if index == 0 {
                    (p.primary(key), p.on_primary)
                } else {
                    (p.button(key, ""), p.sub)
                };
                let hint = if retry {
                    format!("{} · {}", self.t("重试", "Retry"), shortcut.title)
                } else {
                    shortcut.title.clone()
                };
                control(
                    button
                        .max_w(px(190.))
                        .child(icon(shortcut.glyph, 14., color))
                        .child(
                            gpui::div()
                                .min_w_0()
                                .truncate()
                                .child(shortcut.title.clone()),
                        )
                        .tooltip(p.tip(hint)),
                    ready,
                    cx,
                    move |ui, cx| ui.invoke_plugin(shortcut.clone(), cx),
                )
            })
            .collect()
    }

    pub(crate) fn local_plugin_card(
        &self,
        item: &Item,
        p: Theme,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let m = &item.manifest;
        let id = &m.id;
        let editable =
            self.workspace_writable() && !self.plugins.busy && self.plugins.preview.is_none();
        let removing = self.plugins.confirm.as_ref() == Some(id);
        let (label, color) = self.plugin_status_label(item, p);
        let lazy_card = m.has_lazy_card();
        let blocked = matches!(item.status, Status::Blocked(_));
        let enabled = item.enabled;
        let status = row()
            .gap(px(8.))
            .flex_none()
            .child(dot(color))
            .child(text(label, 12., color))
            .child(self.plugin_toggle(item, p, cx));
        let glyph = m.glyph(match m.kind {
            Kind::Native => TERMINAL,
            Kind::Resource => PALETTE,
            Kind::Declarative => LAYERS,
        });
        let managing = self.market.management || removing;
        let mut card = p
            .settings_card()
            .p(px(18.))
            .gap(px(14.))
            .child(
                row()
                    .gap(px(12.))
                    .flex_wrap()
                    .child(
                        row()
                            .size(px(44.))
                            .flex_none()
                            .justify_center()
                            .rounded(px(12.))
                            .bg(rgb(mix(p.panel, p.accent, 13)))
                            .child(p.home(glyph, 23., p.accent)),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .flex_basis(px(220.))
                            .gap(px(5.))
                            .child(
                                row()
                                    .gap(px(9.))
                                    .child(
                                        text(m.display_name(self.lang()), 16., p.text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .min_w_0()
                                            .truncate()
                                            .id(format!("plugin-name-{id}"))
                                            .tooltip(p.tip(format!(
                                                "{} · {}",
                                                m.display_name(self.lang()),
                                                id
                                            ))),
                                    )
                                    .child(
                                        text(format!("v{}", m.version), 12., p.muted).truncate(),
                                    ),
                            )
                            .when(!m.description(self.lang()).is_empty(), |d| {
                                d.child(text(m.description(self.lang()), 13., p.sub).line_clamp(2))
                            }),
                    )
                    .child(status),
            )
            .when_some(
                match &item.status {
                    Status::Failed(reason) | Status::Blocked(reason) => Some(reason),
                    _ => None,
                },
                |d, reason| d.child(notice(p, "CircleAlert", p.red, reason)),
            );
        if enabled
            && !blocked
            && !removing
            && (m.shares_activity() || m.writes_projects() || !m.contributes.settings.is_empty())
        {
            card = card.child(self.plugin_form(item, editable, width, p, cx));
        }
        if item.active() && !removing && m.detail_commands().next().is_some() {
            card = card.child(self.local_plugin_commands(item, p, width, editable, cx));
        }
        card = card.child(
            row()
                .flex_wrap()
                .gap(px(8.))
                .pt(px(12.))
                .border_t_1()
                .border_color(rgb(p.settings_divider()))
                .child(text(
                    format!(
                        "{}  ·  {}",
                        self.local_plugin_kind(m.kind),
                        self.plugin_origin(item.origin, m)
                    ),
                    12.,
                    p.sub,
                ))
                .when(m.kind == Kind::Native, |d| {
                    d.child(text(
                        self.t(
                            "使用当前用户权限，非沙箱运行",
                            "Runs with your account permissions, outside a sandbox",
                        ),
                        12.,
                        p.muted,
                    ))
                })
                .child(row().flex_1())
                .when(!removing, |d| {
                    d.children(self.plugin_card_buttons(item, p, cx))
                })
                .when(
                    enabled && !blocked && !item.active() && !removing && !lazy_card,
                    |d| {
                        let key = id.clone();
                        let grant = item.needs_activity_grant();
                        let retry = matches!(item.status, Status::Failed(_) | Status::Unresponsive);
                        d.child(control(
                            p.primary(format!("plugin-run-{id}"))
                                .child(icon(PLAY, 14., p.on_primary))
                                .child(if retry {
                                    self.t("重启插件", "Restart plugin")
                                } else {
                                    self.t("启动插件", "Start plugin")
                                }),
                            editable && !grant,
                            cx,
                            move |ui, cx| {
                                ui.plugin_action(
                                    if retry {
                                        Action::Restart(key.clone())
                                    } else {
                                        Action::Start(key.clone())
                                    },
                                    cx,
                                )
                            },
                        ))
                    },
                )
                .when(!removing, |d| {
                    d.child(control(
                        p.button("plugin-management", self.t("插件管理", "Manage plugin"))
                            .child(icon(if managing { DOWN } else { CHEVRON }, 14., p.sub)),
                        true,
                        cx,
                        |ui, cx| {
                            ui.market.management = !ui.market.management;
                            cx.notify();
                        },
                    ))
                }),
        );
        if removing {
            return card.child(self.local_plugin_remove(item, p, cx));
        }
        if managing {
            let mut details = row().flex_wrap().gap(px(12.));
            if lazy_card {
                let state = match item.status {
                    Status::Running(_) => self.t("插件进程运行中", "Plugin process running"),
                    Status::Ready => self.t(
                        "插件进程未运行 · 打开面板时加载",
                        "Plugin idle · loads when opened",
                    ),
                    _ => "",
                };
                if !state.is_empty() {
                    details = details.child(text(state, 12., p.muted));
                }
            }
            if let Status::Running(pid) = item.status {
                details = details.child(text(format!("PID {pid}"), 12., p.muted));
            }
            if let Some((bytes, cpu)) = item.usage {
                details = details.child(text(
                    format!(
                        "{:.1} MiB  ·  CPU {}",
                        bytes as f64 / 1048576.,
                        cpu.map_or_else(|| "…".to_owned(), |v| format!("{v:.1}%"))
                    ),
                    12.,
                    p.muted,
                ));
            }
            card = card
                .when(
                    matches!(item.status, Status::Running(_))
                        || (lazy_card && item.status == Status::Ready),
                    |d| d.child(details),
                )
                .child(self.local_plugin_actions(item, p, editable, cx));
        }
        card
    }

    fn local_plugin_commands(
        &self,
        item: &Item,
        p: Theme,
        width: f32,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let m = &item.manifest;
        let id = &m.id;
        let mut actions = row().gap(px(8.)).flex_wrap();
        let mut terminals = false;
        for command in m.detail_commands() {
            if command.terminal() {
                terminals = true;
                continue;
            }
            let shortcut = item.shortcut(command, self.lang());
            let key = format!("plugin-command-{id}-{}", command.id);
            actions = actions.child(control(
                p.button(key, "")
                    .max_w(px((width - 56.).max(140.)))
                    .child(icon(COMMAND, 14., p.sub))
                    .child(
                        gpui::div()
                            .min_w_0()
                            .truncate()
                            .child(shortcut.title.clone()),
                    )
                    .tooltip(p.tip(shortcut.title.clone())),
                editable,
                cx,
                move |ui, cx| ui.invoke_plugin(shortcut.clone(), cx),
            ));
        }
        if terminals {
            let owner = id.clone();
            let button = p
                .button(format!("plugin-terminals-{id}"), "")
                .child(icon(TERMINAL, 14., p.sub))
                .child(self.t("终端操作", "Terminal actions"))
                .child(icon(DOWN, 13., p.sub));
            actions = actions.child(if editable {
                button.on_click(cx.listener(move |ui, e: &gpui::ClickEvent, _, cx| {
                    ui.plugin_menu(&owner, e.position(), true, cx)
                }))
            } else {
                button.opacity(0.45).cursor_default()
            });
        }
        actions
    }

    fn local_plugin_actions(
        &self,
        item: &Item,
        p: Theme,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let id = &item.manifest.id;
        let running = matches!(item.status, Status::Running(_));
        let fixed =
            item.manifest.kind == Kind::Native && crate::plugins::bundled::genuine(&item.manifest);
        let key = id.clone();
        row()
            .gap(px(8.))
            .flex_wrap()
            .when(running, |d| {
                let key = id.clone();
                d.child(control(
                    p.button(format!("plugin-run-{id}"), "")
                        .child(icon(STOP, 14., p.sub))
                        .child(self.t("停止", "Stop")),
                    editable,
                    cx,
                    move |ui, cx| ui.plugin_action(Action::Stop(key.clone()), cx),
                ))
            })
            .when(running, |d| {
                let key = id.clone();
                d.child(control(
                    p.button(format!("plugin-restart-{id}"), self.t("重启", "Restart")),
                    editable,
                    cx,
                    move |ui, cx| ui.plugin_action(Action::Restart(key.clone()), cx),
                ))
            })
            .child(row().flex_1())
            // 附带的原生插件一直留在列表里，不用时停用即可。
            .when(!fixed, |d| {
                d.child(control(
                    p.button(format!("plugin-uninstall-{id}"), "")
                        .child(icon(TRASH, 14., p.red))
                        .child(self.t("卸载", "Uninstall"))
                        .text_color(rgb(p.red)),
                    editable,
                    cx,
                    move |ui, cx| {
                        ui.plugins.confirm = Some(key.clone());
                        cx.notify();
                    },
                ))
            })
    }

    fn local_plugin_remove(&self, item: &Item, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.manifest.id.clone();
        let editable = !self.plugins.busy && self.plugins.preview.is_none();
        let prompt = if matches!(item.status, Status::Running(_)) {
            self.t(
                "停止并卸载此插件？将保留插件数据。",
                "Stop and uninstall this plugin? Plugin data will be kept.",
            )
        } else {
            self.t(
                "卸载此插件？将保留插件数据。",
                "Uninstall this plugin? Plugin data will be kept.",
            )
        };
        row()
            .flex_wrap()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(p.settings_divider()))
            .pt(px(10.))
            .child(text(prompt, 12., p.sub).flex_1().flex_basis(px(210.)))
            .child(
                row()
                    .gap(px(8.))
                    .child(control(
                        p.button(
                            format!("plugin-remove-cancel-{id}"),
                            self.t("取消", "Cancel"),
                        ),
                        editable,
                        cx,
                        |ui, cx| {
                            ui.plugins.confirm = None;
                            cx.notify();
                        },
                    ))
                    .child(control(
                        p.button(
                            format!("plugin-remove-accept-{id}"),
                            self.t("确认卸载", "Uninstall"),
                        )
                        .text_color(rgb(p.red)),
                        editable && self.workspace_writable(),
                        cx,
                        move |ui, cx| ui.plugin_action(Action::Uninstall(id.clone()), cx),
                    )),
            )
    }
}
