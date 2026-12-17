use super::{Mode, Proxy, ProxyDraft, Scope, Tool, Workspace, proxy};
use crate::{settings::mix, style::*};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, FontWeight, anchored, deferred, div, point,
    prelude::*, px, rgb, size,
};

pub(super) fn popup(width: f32, height: f32, menu: gpui::Stateful<Div>) -> Div {
    div().absolute().left_0().top_0().child(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .attach(
                    Bounds::new(Default::default(), size(px(width), px(height))),
                    Anchor::BottomLeft,
                )
                .offset(point(px(0.), px(4.)))
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(4),
    )
}

impl Workspace {
    fn activate_proxy(&mut self, scope: Scope) -> Option<&mut ProxyDraft> {
        self.preedit.clear();
        if scope == Scope::Project {
            let editor = self.editor.as_mut()?;
            if editor.pending_proxy() {
                return None;
            }
            editor.focus_proxy();
        } else {
            let panel = &mut self.proxy_panel;
            panel.copy = None;
            if scope == Scope::Global {
                panel.agents[panel.selected].blur();
            } else {
                panel.global.blur();
            }
        }
        self.proxy_mut(scope)
    }

    fn proxy_protocol(
        &self,
        scope: Scope,
        draft: &ProxyDraft,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let width = if scope == Scope::Project { 104. } else { 118. };
        let open = draft.protocol_open;
        col()
            .w(px(width))
            .flex_none()
            .gap(px(4.))
            .child(text(self.t("代理类型", "Protocol"), 12., p.sub))
            .child(
                col()
                    .relative()
                    .h(px(34.))
                    .child(
                        row()
                            .id(format!("proxy-scheme-{}", scope.id()))
                            .w_full()
                            .h_full()
                            .px(px(10.))
                            .rounded_md()
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(if open { p.accent } else { p.line }))
                            .cursor_pointer()
                            .child(text(draft.scheme.to_ascii_uppercase(), 13., p.text).flex_1())
                            .child(icon(DOWN, 13., p.sub))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(draft) = ui.activate_proxy(scope) {
                                    draft.blur();
                                    draft.protocol_open = !open;
                                    cx.notify();
                                }
                            })),
                    )
                    .when(open, |holder| {
                        let menu = p
                            .floating_menu("proxy-scheme-menu")
                            .w(px(width + 8.))
                            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                                if let Some(draft) = ui.proxy_mut(scope) {
                                    draft.protocol_open = false;
                                    cx.notify();
                                }
                            }))
                            .children(proxy::SCHEMES.map(|scheme| {
                                row()
                                    .id(scheme)
                                    .h(px(30.))
                                    .px(px(8.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(p.hover)))
                                    .child(text(scheme.to_ascii_uppercase(), 12., p.text).flex_1())
                                    .when(draft.scheme == scheme, |el| {
                                        el.child(icon(CHECK, 13., p.accent))
                                    })
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        if let Some(draft) = ui.proxy_mut(scope) {
                                            draft.scheme = scheme;
                                            draft.protocol_open = false;
                                            draft.reset_feedback();
                                            cx.notify();
                                        }
                                    }))
                            }));
                        holder.child(popup(width, 34., menu))
                    }),
            )
    }

    fn proxy_field(
        &self,
        scope: Scope,
        draft: &ProxyDraft,
        index: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let project = scope == Scope::Project;
        let optional = self.t("可选", "Optional");
        let (label, hint) = [
            (self.t("服务器地址", "Server address"), "127.0.0.1"),
            (self.t("端口", "Port"), "7897"),
            (self.t("用户名", "Username"), optional),
            (self.t("密码", "Password"), optional),
            (
                self.t(
                    "绕过列表（NO_PROXY，可选）",
                    "Bypass list (NO_PROXY, optional)",
                ),
                "localhost,127.0.0.1,.corp.local",
            ),
        ][index];
        let hidden = index == 3 && !draft.reveal;
        let masked = hidden.then(|| draft.fields[index].masked());
        let line = masked.as_ref().unwrap_or(&draft.fields[index]);
        let preedit = if hidden {
            "•".repeat(self.preedit.chars().count())
        } else {
            self.preedit.clone()
        };
        let field = if draft.focus == Some(index) {
            self.line_field_with_preedit(line, hint, &preedit, p, cx)
        } else {
            let empty = line.query.is_empty();
            row()
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .child(
                    text(
                        if empty { hint } else { &line.query },
                        13.,
                        if empty { p.muted } else { p.text },
                    )
                    .truncate(),
                )
        };
        let field = field
            .id(format!("proxy-{}-{index}", scope.id()))
            .h(px(34.))
            .rounded_md()
            .cursor_text()
            .when(index == 3, |el| el.pr(px(34.)))
            .on_click(cx.listener(move |ui, _, window, cx| {
                if let Some(draft) = ui.activate_proxy(scope) {
                    draft.focus(index);
                    window.focus(&ui.focus, cx);
                    cx.notify();
                }
            }));
        let hint = || {
            text(
                format!(
                    "{}{}",
                    self.t(
                        "自动合并本地回环保护，实际注入：",
                        "Loopback is always bypassed. Effective: "
                    ),
                    proxy::merge(&draft.fields[4].query)
                ),
                11.,
                p.muted,
            )
            .min_w_0()
            .overflow_hidden()
        };
        col()
            .min_w_0()
            .gap(px(4.))
            .when(index != 1, |el| el.flex_1())
            .when(index == 1, |el| {
                el.w(px(if project { 84. } else { 92. })).flex_none()
            })
            .child(
                row()
                    .gap(px(3.))
                    .child(text(label, 12., p.sub))
                    .when(project && index < 2, |el| el.child(text("*", 12., p.red))),
            )
            .when(!project && index == 4, |el| el.child(hint()))
            .child(row().relative().child(field).when(index == 3, |el| {
                el.child(
                    p.icon_button(
                        format!("reveal-{}", scope.id()),
                        if hidden { "Eye" } else { "EyeOff" },
                    )
                    .absolute()
                    .right(px(3.))
                    .top(px(3.))
                    .tooltip(p.tip(if hidden {
                        self.t("显示密码", "Show password")
                    } else {
                        self.t("隐藏密码", "Hide password")
                    }))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(draft) = ui.proxy_mut(scope) {
                            draft.reveal = !draft.reveal;
                            cx.notify();
                        }
                    })),
                )
            }))
            .when(project && index == 4, |el| el.child(hint()))
    }

    pub(super) fn proxy_fields(
        &self,
        scope: Scope,
        draft: &ProxyDraft,
        compact: bool,
        ssh: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let filled = !draft.auth && draft.parts().has_auth();
        let auth = || {
            row()
                .id(format!("proxy-auth-{}", scope.id()))
                .gap(px(5.))
                .flex_none()
                .cursor_pointer()
                .h(px(if compact { 20. } else { 34. }))
                .px(px(4.))
                .rounded_md()
                .hover(move |style| style.bg(rgb(p.hover)))
                .when(filled, |el| el.child(dot(p.primary)))
                .child(text(
                    if filled {
                        self.t("认证（已填）", "Auth configured")
                    } else {
                        self.t("认证（可选）", "Auth (optional)")
                    },
                    12.,
                    if filled { p.accent } else { p.sub },
                ))
                .child(icon(
                    if draft.auth { "ChevronUp" } else { DOWN },
                    14.,
                    p.sub,
                ))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(draft) = ui.activate_proxy(scope) {
                        draft.blur();
                        draft.auth = !draft.auth;
                        cx.notify();
                    }
                }))
        };
        let field = |index| self.proxy_field(scope, draft, index, p, cx);
        col()
            .flex_none()
            .min_w_0()
            .gap(px(12.))
            .child(
                row()
                    .items_end()
                    .gap(px(8.))
                    .child(self.proxy_protocol(scope, draft, p, cx))
                    .child(field(0))
                    .child(field(1))
                    .when(!compact, |el| el.child(auth())),
            )
            .when(compact, |el| el.child(row().child(auth())))
            .when(draft.auth, |el| {
                el.child(row().gap(px(8.)).child(field(2)).child(field(3)))
            })
            .child(field(4).flex_none().w_full())
            .when_some(draft.error, |el, error| {
                el.child(text(error.message(self.lang()), 12., p.red))
            })
            .when(ssh, |el| {
                el.child(text(
                    self.t(
                        "该代理地址将在远端 SSH 会话启动时注入，本机不做本地端口测试。",
                        "Injected on the remote SSH host. Local port testing is disabled.",
                    ),
                    11.,
                    p.muted,
                ))
            })
            .when(!ssh, |el| {
                el.child(self.proxy_footer(scope, draft, true, p, cx))
            })
    }

    pub(super) fn proxy_footer(
        &self,
        scope: Scope,
        draft: &ProxyDraft,
        test: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let dirty = draft.dirty();
        let disabled = !dirty && draft.error.is_none() && self.storage_error.is_none();
        let testing = draft.testing.is_some();
        row()
            .flex_wrap()
            .gap(px(8.))
            .justify_end()
            .when_some(draft.latency, |el, ms| {
                el.child(dot(p.green)).child(text(
                    format!("{} ({ms} ms)", self.t("代理可用", "Proxy reachable")),
                    12.,
                    p.green,
                ))
            })
            .child(div().flex_1())
            .when(test, |el| {
                el.child(
                    p.button(format!("test-{}", scope.id()), "")
                        .rounded_md()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .child(icon(PLAY, 13., p.sub))
                        .child(if testing {
                            self.t("测试中…", "Testing…")
                        } else {
                            self.t("测试连接", "Test connection")
                        })
                        .when(testing, |el| el.opacity(0.55))
                        .on_click(cx.listener(move |ui, _, _, cx| ui.test_proxy(scope, cx))),
                )
            })
            .when(scope != Scope::Project, |el| {
                el.when(dirty, |el| {
                    el.child(
                        p.button(format!("reset-{}", scope.id()), "")
                            .rounded_md()
                            .bg(rgb(p.panel))
                            .child(icon("RotateCcw", 13., p.sub))
                            .child(self.t("还原", "Reset"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                let rule = ui.prefs.connections.rule(match scope {
                                    Scope::Agent(index) => Some(Tool::CLIS[index]),
                                    _ => None,
                                });
                                let saved = ProxyDraft::rule(rule);
                                ui.preedit.clear();
                                if let Some(draft) = ui.proxy_mut(scope) {
                                    let expanded = draft.expanded;
                                    *draft = saved;
                                    draft.expanded = expanded;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .child(
                    p.primary(format!("save-{}", scope.id()))
                        .rounded_md()
                        .child(icon(
                            CHECK,
                            13.,
                            if disabled { p.muted } else { p.on_primary },
                        ))
                        .child(self.t("保存", "Save"))
                        .when(disabled, |el| {
                            el.bg(rgb(p.raised))
                                .text_color(rgb(p.muted))
                                .cursor_default()
                        })
                        .when(!disabled, |el| {
                            el.on_click(
                                cx.listener(move |ui, _, _, cx| ui.save_proxy(scope, None, cx)),
                            )
                        }),
                )
            })
    }

    pub(crate) fn project_proxy_summary(
        &self,
        draft: &ProxyDraft,
        tool: Option<Tool>,
        startup: &str,
        ssh: bool,
    ) -> String {
        let direct = self.t("直连（不使用代理）", "Direct (no proxy)");
        let none = self.t(
            "未设置代理（使用系统环境）",
            "No proxy set (system environment)",
        );
        match draft.mode {
            Mode::Direct => return direct.into(),
            Mode::Custom => {
                return draft
                    .parts()
                    .address()
                    .map(|url| format!("{} · {url}", self.t("项目自定义", "Project proxy")))
                    .unwrap_or_else(|_| {
                        self.t(
                            "项目自定义（待填写地址与端口）",
                            "Project proxy (address and port required)",
                        )
                        .into()
                    });
            }
            _ if ssh => {
                return self
                    .t(
                        "SSH 默认不继承本机代理",
                        "SSH does not inherit local proxies",
                    )
                    .into();
            }
            Mode::System => return none.into(),
            _ => {}
        }
        let data = &self.prefs.connections;
        let agent = tool
            .or_else(|| proxy::startup_agent(startup))
            .filter(|tool| {
                draft.mode == Mode::Inherit && !matches!(data.rule(Some(*tool)), Proxy::Inherit)
            });
        let label = agent.map_or(self.t("全局", "global"), Tool::label);
        let effective = match data.rule(agent) {
            Proxy::Custom(endpoint) => &endpoint.url,
            Proxy::Direct => direct,
            _ => return none.into(),
        };
        format!("{} {label} · {effective}", self.t("跟随", "Follow"))
    }

    pub(crate) fn project_proxy_body(
        &self,
        draft: &ProxyDraft,
        picker: Div,
        summary: &str,
        ssh: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        col().flex_none().border_t_1().border_color(rgb(mix(p.panel,p.text,10))).p(px(12.)).gap(px(12.))
            .child(col().gap(px(4.)).child(text(self.t("代理模式","Proxy mode"),12.,p.sub).font_weight(FontWeight::MEDIUM)).child(picker))
            .child(if draft.mode == Mode::Custom {
                self.proxy_fields(Scope::Project,draft,true,ssh,p,cx)
            } else {
                let hint = if draft.mode == Mode::Direct { self.t("覆盖 Agent、全局及宿主机系统代理变量，以直连方式启动终端。","Clear inherited proxy variables and start the terminal directly.").to_owned() }
                else if ssh {self.t("SSH 远程项目默认不继承本机全局/Agent 代理；如需远端走代理，请选择“自定义项目代理”。","SSH does not inherit local proxies. Choose a custom project proxy for the remote session.").into()}
                else {format!("{}{summary}",self.t("当前生效：","Effective: "))};
                text(hint,11.,p.muted)
            })
    }
}
