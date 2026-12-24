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

    pub(crate) fn plugin_compatibility(&self, m: &crate::plugins::Manifest, p: Theme) -> Div {
        use crate::plugins::capabilities::{ACTIVITY, supports};
        let mut body = col().gap(px(6.)).flex_none().min_w_0();
        let version = match (m.meta.min_host.as_str(), m.meta.max_host.as_str()) {
            ("", "") => String::new(),
            (min, "") => format!(" ≥ {min}"),
            ("", max) => format!(" ≤ {max}"),
            (min, max) => format!(" {min} – {max}"),
        };
        let compatible = m.compatible();
        let label = format!(
            "{} {}  ·  API {}{}",
            self.t("当前宿主", "Host"),
            env!("CARGO_PKG_VERSION"),
            m.api_version,
            if version.is_empty() {
                String::new()
            } else {
                format!("  ·  {}{version}", self.t("版本要求", "Requires"))
            }
        );
        body = body.child(text(label, 12., p.sub));
        if let Err(e) = compatible {
            body = body.child(notice(p, "CircleAlert", p.red, &e.to_string()));
        }
        for (keys, label) in [
            (&m.requires, self.t("必需", "Required")),
            (&m.optional, self.t("可选", "Optional")),
        ] {
            for name in keys {
                let (state, color) = if supports(name) {
                    (self.t("支持", "Supported"), p.green)
                } else {
                    (self.t("当前构建不可用", "Unavailable in this build"), p.red)
                };
                body = body.child(
                    row()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(text(label, 12., p.sub))
                        .child(text(name, 12., p.text))
                        .child(text(state, 12., color)),
                );
            }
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
        }
        body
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
        let unsigned = m.origin == crate::plugins::trust::Origin::Developer;
        let label = if unsigned {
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
        let hint = if running {
            let stop = self.t(
                "请先取消更新并停止此插件，再重新选包。",
                "Cancel and stop this plugin before choosing its update again.",
            );
            notice(p, "CircleAlert", p.red, stop)
        } else {
            let disabled = self.t(
                "安装或更新后默认禁用，不会自动启动。",
                "New and updated plugins stay disabled until you enable them.",
            );
            text(disabled, 12., p.muted)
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
                available && !running && self.workspace_writable(),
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
            .child(self.plugin_compatibility(m, p))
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
                self.plugin_origin(m.origin),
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
            .when(!m.description(self.lang()).is_empty(), |d| {
                d.child(text(m.description(self.lang()), 12., p.sub).line_clamp(3))
            })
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
        let (label, color) = match &item.status {
            Status::Disabled => (self.t("已禁用", "Disabled").to_owned(), p.muted),
            Status::Ready if m.kind == Kind::Native => (
                self.t("已启用 · 未启动", "Enabled · Stopped").to_owned(),
                p.blue,
            ),
            Status::Ready => (self.t("已启用", "Enabled").to_owned(), p.green),
            Status::Running(pid) => (
                format!("{} · PID {pid}", self.t("运行中", "Running")),
                p.green,
            ),
            Status::Blocked(_) => (self.t("已阻止", "Blocked").to_owned(), p.red),
            Status::Failed(_) => (self.t("异常", "Error").to_owned(), p.red),
        };
        let blocked = matches!(item.status, Status::Blocked(_));
        let enabled = item.enabled;
        let status = row()
            .gap(px(8.))
            .flex_none()
            .child(dot(color))
            .child(text(label, 12., color))
            .child(self.plugin_toggle(item, p, cx));
        let title = row()
            .gap(px(8.))
            .min_w_0()
            .child(p.home(
                m.glyph(match m.kind {
                    Kind::Native => TERMINAL,
                    Kind::Resource => PALETTE,
                    Kind::Declarative => LAYERS,
                }),
                16.,
                p.accent,
            ))
            .child(
                text(m.display_name(self.lang()), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate()
                    .id(format!("plugin-name-{id}"))
                    .tooltip(p.tip(format!("{} · {}", m.display_name(self.lang()), m.id))),
            )
            .child(
                text(format!("v{}", m.version), 12., p.muted)
                    .min_w_0()
                    .truncate(),
            );
        p.settings_card()
            .p(px(16.))
            .gap(px(9.))
            .child(
                row()
                    .gap(px(10.))
                    .justify_between()
                    .when(width < 510., |d| d.flex_col().items_start())
                    .child(title)
                    .child(status),
            )
            .child(
                row()
                    .gap(px(8.))
                    .min_w_0()
                    .child(p.badge(self.local_plugin_kind(m.kind)))
                    .child(
                        text(format!("{id}  ·  {}", m.target), 12., p.muted)
                            .truncate()
                            .min_w_0()
                            .id(format!("plugin-id-{id}"))
                            .tooltip(p.tip(id.clone())),
                    ),
            )
            .when(!m.description(self.lang()).is_empty(), |d| {
                d.child(text(m.description(self.lang()), 12., p.sub).line_clamp(2))
            })
            .when_some(
                match &item.status {
                    Status::Failed(reason) | Status::Blocked(reason) => Some(reason),
                    _ => None,
                },
                |d, reason| d.child(notice(p, "CircleAlert", p.red, reason)),
            )
            .when_some(item.usage, |d, (bytes, cpu)| {
                d.child(text(
                    format!(
                        "{:.1} MiB  ·  CPU {}",
                        bytes as f64 / 1048576.,
                        cpu.map_or_else(|| "…".to_owned(), |v| format!("{v:.1}%"))
                    ),
                    12.,
                    p.muted,
                ))
            })
            .child(text(self.plugin_origin(item.origin), 12., p.sub))
            .when(enabled && !removing && !blocked, |d| {
                let settings = m
                    .contributes
                    .settings
                    .iter()
                    .filter(|s| s.key != crate::plugins::AGENT_ACTIVITY)
                    .map(|s| {
                        (
                            s.key.as_str(),
                            m.localized(self.lang(), &format!("setting.{}", s.key), &s.title),
                        )
                    });
                let activity = m.shares_activity().then_some((
                    crate::plugins::AGENT_ACTIVITY,
                    self.t(
                        "分享智能体状态（不含终端内容）",
                        "Share agent status (no terminal content)",
                    ),
                ));
                d.children(
                    activity
                        .into_iter()
                        .chain(settings)
                        .map(|(setting, title)| {
                            let key = setting.to_owned();
                            let value = item.values[&key];
                            let owner = id.clone();
                            row()
                                .gap(px(8.))
                                .justify_between()
                                .child(text(title, 13., p.text).flex_1().min_w_0())
                                .child(control(
                                    self.switch_view(
                                        format!("plugin-setting-{id}-{key}"),
                                        value,
                                        p,
                                    ),
                                    editable,
                                    cx,
                                    move |ui, cx| {
                                        ui.plugin_action(
                                            Action::Configure(owner.clone(), key.clone(), !value),
                                            cx,
                                        );
                                    },
                                ))
                        }),
                )
                .when(!m.contributes.commands.is_empty(), |d| {
                    d.child(row().gap(px(6.)).flex_wrap().children(
                        m.contributes.commands.iter().map(|command| {
                            let shortcut = item.shortcut(command, self.lang());
                            control(
                                p.button(format!("plugin-command-{id}-{}", command.id), "")
                                    .child(p.home(m.glyph(COMMAND), 14., p.sub))
                                    .child(text(&shortcut.title, 12., p.text).truncate()),
                                editable && item.active(),
                                cx,
                                move |ui, cx| ui.invoke_plugin(shortcut.clone(), cx),
                            )
                        }),
                    ))
                })
            })
            .child(if removing {
                self.local_plugin_remove(item, p, cx)
            } else {
                self.local_plugin_actions(item, p, editable, cx)
            })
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
        let key = id.clone();
        row()
            .gap(px(8.))
            .flex_wrap()
            .when(item.manifest.kind == Kind::Native, |d| {
                let key = id.clone();
                let (glyph, label) = if running {
                    (STOP, self.t("停止", "Stop"))
                } else {
                    (PLAY, self.t("启动", "Start"))
                };
                d.child(control(
                    p.button(format!("plugin-run-{id}"), "")
                        .child(icon(glyph, 14., p.sub))
                        .child(label),
                    editable
                        && item.enabled
                        && !matches!(item.status, Status::Blocked(_))
                        && (running
                            || !item.manifest.needs_grant(
                                item.values.get(crate::plugins::AGENT_ACTIVITY) == Some(&true),
                            )),
                    cx,
                    move |ui, cx| {
                        let action = if running {
                            Action::Stop(key.clone())
                        } else {
                            Action::Start(key.clone())
                        };
                        ui.plugin_action(action, cx)
                    },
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
            .when(running, |d| {
                let key = id.clone();
                d.child(control(
                    p.button(format!("plugin-ping-{id}"), self.t("检测 IPC", "Test IPC")),
                    editable,
                    cx,
                    move |ui, cx| ui.plugin_action(Action::Ping(key.clone()), cx),
                ))
            })
            .child(row().flex_1())
            .child(control(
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
