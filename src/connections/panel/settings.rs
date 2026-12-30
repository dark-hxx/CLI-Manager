use super::{Mode, Proxy, Scope, Tool, Workspace, fields::popup};
use crate::{editor::tool_icon, settings::mix, style::*};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb};

fn pill(label: impl Into<String>, color: u32, p: Theme) -> Div {
    row()
        .min_w_0()
        .px(px(7.))
        .h(px(20.))
        .rounded_full()
        .border_1()
        .border_color(rgb(mix(p.panel, color, 22)))
        .bg(rgb(mix(p.panel, color, 10)))
        .child(
            text(label, 11., color)
                .font_weight(FontWeight::MEDIUM)
                .truncate(),
        )
}

fn card(p: Theme) -> Div {
    col()
        .flex_none()
        .min_w_0()
        .rounded_xl()
        .border_1()
        .border_color(rgb(mix(p.panel, p.text, 10)))
        .bg(rgb(p.panel))
        .overflow_hidden()
}

fn tool_name(tool: Tool, size: f32, color: u32, p: Theme) -> Div {
    row()
        .gap(px(6.))
        .min_w_0()
        .child(
            text(
                match tool {
                    Tool::Codex => "Codex CLI",
                    Tool::Kimi => "Kimi",
                    _ => tool.label(),
                },
                size,
                color,
            )
            .font_weight(FontWeight::SEMIBOLD)
            .truncate(),
        )
        .child(text(tool.command(), 11., p.muted).truncate())
}

fn tile(tool: Tool, size: f32, p: Theme) -> Div {
    row()
        .size(px(size))
        .justify_center()
        .rounded(px(size / 4.))
        .flex_none()
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(mix(p.panel, p.rail, 65)))
        .child(crate::editor::sized_tool_icon(
            tool,
            if size > 30. { 20. } else { 16. },
            p,
        ))
}

impl Workspace {
    fn proxy_copy(&self, scope: Scope, p: Theme, cx: &Context<Self>) -> Div {
        let panel = &self.proxy_panel;
        let open = panel.copy == Some(scope);
        let sources =
            std::iter::once((Scope::Global, &panel.global, None))
                .chain(
                    panel.agents.iter().enumerate().map(|(index, draft)| {
                        (Scope::Agent(index), draft, Some(Tool::CLIS[index]))
                    }),
                )
                .filter(|(source, draft, tool)| {
                    *source != scope
                        && !draft.locked
                        && (tool.is_none() || draft.mode == Mode::Custom)
                        && draft.parts().address().is_ok()
                });
        let empty = sources.clone().next().is_none();
        let button = p
            .button(format!("copy-from-{}", scope.id()), "")
            .rounded_md()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .child(icon(COPY, 13., p.sub))
            .child(self.t("从已有配置复制", "Copy from"))
            .child(icon(DOWN, 13., p.sub))
            .when(empty, |el| {
                el.opacity(0.5).cursor_default().tooltip(
                    p.tip(self.t("暂无其他已配置的代理可复制", "No other proxies to copy")),
                )
            })
            .when(!empty, |el| {
                el.on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preedit.clear();
                    ui.proxy_panel.blur();
                    ui.proxy_panel.copy = (!open).then_some(scope);
                    cx.notify();
                }))
            });
        col().relative().flex_none().child(button).when(open, |el| {
            let mut menu = p
                .floating_menu("copy-proxy-menu")
                .w(px(310.))
                .max_h(px(340.))
                .overflow_y_scroll()
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.proxy_panel.copy = None;
                    cx.notify();
                }))
                .child(
                    text(
                        self.t(
                            "复制代理地址、认证与 NO_PROXY",
                            "Copy address, authentication and NO_PROXY",
                        ),
                        11.,
                        p.sub,
                    )
                    .p(px(7.)),
                );
            for (source, draft, tool) in sources {
                let parts = draft.parts();
                let Ok(url) = parts.address() else {
                    continue;
                };
                let label = tool.map_or(self.t("全局代理", "Global proxy"), Tool::label);
                menu = menu.child(
                    col()
                        .id(format!("source-{}", source.id()))
                        .flex_none()
                        .gap(px(3.))
                        .p(px(7.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |style| style.bg(rgb(p.hover)))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(if let Some(tool) = tool {
                                    tool_icon(tool, p)
                                } else {
                                    row().child(icon(GLOBE, 14., p.accent))
                                })
                                .child(text(label, 13., p.text).truncate())
                                .when_some(tool, |el, tool| {
                                    el.child(text(tool.command(), 11., p.muted))
                                })
                                .child(div().flex_1())
                                .when(parts.has_auth(), |el| {
                                    el.child(pill(self.t("含认证", "Auth"), p.accent, p))
                                }),
                        )
                        .child(text(url, 11., p.sub).pl(px(23.)).truncate())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.proxy_panel.blur();
                            if let Some(draft) = ui.proxy_mut(scope) {
                                draft.locked = false;
                                draft.fill(parts.clone());
                                if scope != Scope::Global {
                                    draft.mode = Mode::Custom;
                                }
                                draft.reset_feedback();
                                ui.show(
                                    format!(
                                        "{} {label} · {}",
                                        ui.t("已复制自", "Copied from"),
                                        ui.t("请确认后保存", "Review and save")
                                    ),
                                    cx,
                                );
                            }
                        })),
                );
            }
            el.child(popup(140., 28., menu))
        })
    }

    fn proxy_global(&self, p: Theme, cx: &Context<Self>) -> Div {
        let priority = if cfg!(windows) {
            self.t("优先级：项目级 > Agent > 全局；项目手写 env_vars 中的代理变量仍优先于代理配置。当项目和 Agent 均未单独覆盖时生效。若启用 WSL2 NAT 模式，请使用宿主机局域网 IP 代替 127.0.0.1。","Priority: project > Agent > global. Explicit project environment variables take priority. For WSL2 NAT use the host LAN IP instead of 127.0.0.1.")
        } else {
            self.t(
                "优先级：项目环境变量 > 项目代理 > Agent > 全局。内置终端同时设置大小写代理变量。",
                "Priority: project environment > project proxy > Agent > global. Built-in terminals set both upper- and lowercase variables.",
            )
        };
        let draft = &self.proxy_panel.global;
        let expanded = draft.expanded;
        let active = draft.mode == Mode::Custom;
        let color = if active { p.green } else { p.accent };
        let (badge, tone) = match &self.prefs.connections.global {
            Proxy::Custom(endpoint) => (
                format!("{} · {}", self.t("已启用", "Enabled"), endpoint.url),
                p.green,
            ),
            Proxy::Disabled(endpoint) if !endpoint.url.is_empty() => (
                format!(
                    "{} · {} {}",
                    self.t("未启用", "Disabled"),
                    self.t("已保存", "Saved"),
                    endpoint.url
                ),
                p.sub,
            ),
            Proxy::Direct => (self.t("直连", "Direct").into(), p.green),
            _ => (self.t("未启用", "Disabled").into(), p.sub),
        };
        let title = row()
            .gap(px(8.))
            .flex_wrap()
            .child(
                text(self.t("全局代理", "Global proxy"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(pill(badge, tone, p).max_w(px(460.)))
            .when(draft.dirty(), |el| {
                el.child(pill(self.t("未保存", "Unsaved"), 0xc38323, p))
            });
        let controls = row()
            .gap(px(12.))
            .flex_none()
            .when(draft.mode == Mode::Direct, |el| {
                el.child(
                    p.button("clear-legacy-direct", self.t("取消直连", "Clear direct"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.save_proxy(Scope::Global, Some(false), cx)
                        })),
                )
            })
            .child(
                p.button(
                    "proxy-global-expand",
                    if expanded {
                        self.t("收起", "Collapse")
                    } else {
                        self.t("配置", "Configure")
                    },
                )
                .rounded_md()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .child(icon(if expanded { "ChevronUp" } else { DOWN }, 14., p.sub))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preedit.clear();
                    ui.proxy_panel.blur();
                    ui.proxy_panel.global.expanded = !expanded;
                    cx.notify();
                })),
            )
            .child(
                self.switch_view("proxy-global-switch", active, p)
                    .tooltip(p.tip(self.t("切换全局代理开关", "Toggle global proxy")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.save_proxy(Scope::Global, Some(!active), cx)
                    })),
            );
        card(p).child(row().px(px(18.)).py(px(15.)).gap(px(12.))
            .child(row().size(px(36.)).flex_none().rounded(px(10.)).bg(rgb(mix(p.panel,color,11))).border_1().border_color(rgb(mix(p.panel,color,20))).justify_center().child(p.status(symbols::GLOBE,18.,color)))
            .child(col().min_w_0().flex_1().gap(px(3.)).child(title)
                .child(text(self.t("向新启动的内置终端注入 HTTP_PROXY / HTTPS_PROXY / ALL_PROXY / NO_PROXY（外部终端不注入）。","Inject HTTP_PROXY / HTTPS_PROXY / ALL_PROXY / NO_PROXY into new built-in terminals only."),12.,p.sub)))
            .child(controls))
            .when(expanded, |el| el.child(col().px(px(18.)).py(px(16.)).border_t_1().border_color(rgb(p.line)).gap(px(12.))
                .child(row().gap(px(10.)).child(text(self.t("支持 HTTP / HTTPS / SOCKS5 / SOCKS5H；在服务器地址栏粘贴完整代理 URL 可自动拆分填充。","HTTP / HTTPS / SOCKS5 / SOCKS5H. Paste a full proxy URL into Server address to fill in the fields."),12.,p.sub).flex_1().min_w_0())
                    .child(self.proxy_copy(Scope::Global,p,cx)))
                .child(self.proxy_fields(Scope::Global,draft,false,p,cx))))
            .child(row().items_start().gap(px(8.)).px(px(18.)).py(px(10.)).border_t_1().border_color(rgb(p.line)).bg(rgb(mix(p.panel,p.rail,48)))
                .child(icon(BRANCH,14.,p.muted).mt(px(2.)))
                .child(text(priority,12.,p.sub).flex_1().min_w_0()))
    }

    fn proxy_downloads(&self, p: Theme, cx: &Context<Self>) -> Div {
        let secs = self.prefs.appearance.general.component_download_timeout;
        let badge = if secs.is_multiple_of(60) {
            format!(
                "{} {}",
                secs / 60,
                self.t("分钟", "min")
            )
        } else {
            format!("{secs} {}", self.t("秒", "s"))
        };
        card(p).child(
            row()
                .px(px(18.))
                .py(px(15.))
                .gap(px(14.))
                .flex_wrap()
                .justify_between()
                .child(
                    row()
                        .flex_1()
                        .min_w(px(260.))
                        .gap(px(12.))
                        .child(
                            row()
                                .size(px(36.))
                                .flex_none()
                                .rounded(px(10.))
                                .bg(rgb(mix(p.panel, p.accent, 11)))
                                .border_1()
                                .border_color(rgb(mix(p.panel, p.accent, 20)))
                                .justify_center()
                                .child(icon("Download", 18., p.accent)),
                        )
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .gap(px(3.))
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .flex_wrap()
                                        .child(
                                            text(
                                                self.t("插件组件下载", "Component downloads"),
                                                14.,
                                                p.text,
                                            )
                                            .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(pill(
                                            format!(
                                                "{} {badge}",
                                                self.t("超时上限", "Timeout")
                                            ),
                                            p.accent,
                                            p,
                                        )),
                                )
                                .child(text(
                                    self.t(
                                        "GitHub 插件组件下载沿用上方全局代理；连接超时 20 秒，低速（< 1 KB/s）持续 60 秒自动断开，总超时可在此调节（60–3600 秒）。",
                                        "GitHub plugin component downloads use the global proxy above. Connect timeout is 20 s, transfers stalled (< 1 KB/s) for 60 s abort automatically, and max download time is configurable (60–3600 s).",
                                    ),
                                    12.,
                                    p.sub,
                                )),
                        ),
                )
                .child(self.download_timeout_control(p, cx)),
        )
    }

    fn proxy_agents_heading(&self, p: Theme, cx: &Context<Self>) -> Div {
        let rules = &self.prefs.connections.cli;
        let custom = rules
            .values()
            .filter(|rule| matches!(rule, Proxy::Custom(_)))
            .count();
        let direct = rules
            .values()
            .filter(|rule| matches!(rule, Proxy::Direct))
            .count();
        let labels = [
            format!("{} ({})", self.t("全部", "All"), Tool::CLIS.len()),
            format!("{} ({})", self.t("已覆盖", "Overridden"), custom + direct),
        ];
        row().items_end().flex_wrap().gap(px(10.)).px(px(4.))
            .child(col().flex_1().min_w(px(260.)).gap(px(3.))
                .child(text(self.t("按 Agent 代理","Agent proxies"),14.,p.text).font_weight(FontWeight::SEMIBOLD))
                .child(text(self.t("Agent 清单与新建项目「CLI 类型」一致。可为每个 Agent 选择继承全局、自定义代理或显式直连。","Same tools as in New Project. Each Agent can inherit the global proxy, use a custom proxy or connect directly."),12.,p.sub)))
            .when(custom > 0, |el| el.child(pill(format!("{custom} {}",self.t("项自定义","custom")),p.accent,p)))
            .when(direct > 0, |el| el.child(pill(format!("{direct} {}",self.t("项直连","direct")),p.green,p)))
            .child(p.segmented().children(labels.into_iter().enumerate().map(|(index,label)| {
                p.segment(("proxy-filter",index),label,self.proxy_panel.filtered == (index==1))
                    .on_click(cx.listener(move |ui,_,_,cx| {ui.proxy_panel.filtered = index == 1;cx.notify();}))
            })))
    }

    fn proxy_agents(&self, p: Theme, cx: &Context<Self>) -> Vec<Div> {
        let panel = &self.proxy_panel;
        let data = &self.prefs.connections;
        Tool::CLIS
            .into_iter()
            .enumerate()
            .filter_map(|(index, tool)| {
                let draft = &panel.agents[index];
                let selected = panel.selected == index;
                if panel.filtered
                    && !selected
                    && draft.mode == Mode::Inherit
                    && matches!(data.rule(Some(tool)), Proxy::Inherit)
                {
                    return None;
                }
                let (summary, tone) = match draft.mode {
                    Mode::Custom => (
                        draft
                            .parts()
                            .address()
                            .unwrap_or_else(|_| self.t("自定义", "Custom").into()),
                        p.accent,
                    ),
                    Mode::Direct => (self.t("直连", "Direct").into(), p.green),
                    _ => (
                        match &data.global {
                            Proxy::Custom(endpoint) => {
                                format!("{} · {}", self.t("跟随全局", "Global"), endpoint.url)
                            }
                            _ => self.t("跟随全局", "Inherit global").into(),
                        },
                        p.muted,
                    ),
                };
                let dirty = draft.dirty();
                Some(
                    div().child(
                        row()
                            .id(format!("proxy-agent-{}", tool.command()))
                            .w_full()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded_lg()
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .cursor_pointer()
                            .when(selected, |el| {
                                el.bg(rgb(mix(p.panel, p.primary, 10)))
                                    .border_color(rgb(mix(p.panel, p.primary, 28)))
                            })
                            .when(!selected, |el| {
                                el.hover(move |style| style.bg(rgb(p.hover)))
                            })
                            .child(tile(tool, 30., p))
                            .child(
                                col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.))
                                    .child(tool_name(
                                        tool,
                                        13.,
                                        if selected { p.accent } else { p.text },
                                        p,
                                    ))
                                    .child(text(summary, 11., tone).truncate()),
                            )
                            .when(dirty || draft.mode != Mode::Inherit, |el| {
                                el.child(dot(if dirty { 0xd68d23 } else { tone }))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preedit.clear();
                                ui.proxy_panel.blur();
                                ui.proxy_panel.selected = index;
                                if ui.proxy_panel.scroll.logical_scroll_top().0 > 0 {
                                    ui.proxy_panel.scroll.scroll_to_top_of_item(2);
                                }
                                cx.notify();
                            })),
                    ),
                )
            })
            .collect()
    }

    fn proxy_detail(&self, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let index = self.proxy_panel.selected;
        let scope = Scope::Agent(index);
        let tool = Tool::CLIS[index];
        let draft = &self.proxy_panel.agents[index];
        let data = &self.prefs.connections;
        let (saved, color) = match data.rule(Some(tool)) {
            Proxy::Custom(endpoint) => (
                format!("{} · {}", self.t("自定义", "Custom"), endpoint.url),
                p.accent,
            ),
            Proxy::Direct => (self.t("直连", "Direct").into(), p.green),
            _ => (
                match &data.global {
                    Proxy::Custom(endpoint) => {
                        format!("{} · {}", self.t("跟随全局", "Global"), endpoint.url)
                    }
                    Proxy::Direct => self.t("跟随全局 · 直连", "Global · Direct").into(),
                    _ => self.t("跟随全局（未启用）", "Global (disabled)").into(),
                },
                p.sub,
            ),
        };
        let header = row()
            .gap(px(12.))
            .flex_wrap()
            .pb(px(14.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(tile(tool, 40., p))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(6.))
                            .flex_wrap()
                            .child(tool_name(tool, 15., p.text, p))
                            .when(draft.dirty(), |el| {
                                el.child(pill(self.t("未保存", "Unsaved"), 0xc38323, p))
                            }),
                    )
                    .child(row().child(pill(saved, color, p))),
            )
            .child(self.proxy_copy(scope, p, cx));
        let modes = [
            (Mode::Inherit, self.t("跟随全局", "Inherit global")),
            (Mode::Custom, self.t("自定义代理", "Custom proxy")),
            (
                Mode::Direct,
                self.t("直连（不使用代理）", "Direct (no proxy)"),
            ),
        ];
        let selector = p.segmented().children(modes.map(|(mode, label)| {
            p.segment(("proxy-mode", mode as usize), label, mode == draft.mode)
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preedit.clear();
                    ui.proxy_panel.blur();
                    ui.proxy_panel.agents[index].set_mode(mode);
                    cx.notify();
                }))
        }));
        let body = col()
            .min_w_0()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(22.))
            .gap(px(16.))
            .child(header)
            .child(selector);
        if draft.mode == Mode::Custom {
            return body.child(self.proxy_fields(scope, draft, compact, p, cx));
        }
        let (hint, tone, shortcut) = if draft.mode == Mode::Direct {
            (self.t("覆盖全局代理，并在创建终端进程时清除宿主机继承的代理环境变量。","Override the global proxy and clear inherited proxy variables in new terminals.").into(),p.green,false)
        } else if let Proxy::Custom(endpoint) = &data.global {
            (
                format!(
                    "{}{}",
                    self.t("当前将跟随全局代理：", "Inheriting global proxy: "),
                    endpoint.url
                ),
                p.accent,
                false,
            )
        } else if matches!(data.global, Proxy::Direct) {
            (
                self.t("当前将跟随全局直连。", "Inheriting direct connection.")
                    .into(),
                p.green,
                true,
            )
        } else {
            (
                self.t(
                    "当前全局代理未启用，将按直连或系统默认环境启动。",
                    "Global proxy is off. Uses a direct connection or the system environment.",
                )
                .into(),
                p.muted,
                true,
            )
        };
        body.child(
            row()
                .rounded_lg()
                .p(px(12.))
                .gap(px(8.))
                .border_1()
                .border_color(rgb(mix(p.panel, tone, 18)))
                .bg(rgb(mix(p.panel, tone, 6)))
                .child(text(hint, 12., p.sub).flex_1().min_w_0().overflow_hidden())
                .when(shortcut, |el| {
                    el.child(
                        p.button(
                            "proxy-shortcut",
                            self.t("配置全局代理", "Configure global proxy"),
                        )
                        .rounded_md()
                        .bg(rgb(p.panel))
                        .border_color(rgb(p.line))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.proxy_panel.blur();
                            ui.proxy_panel.global.expanded = true;
                            ui.proxy_panel.scroll.set_offset(Default::default());
                            cx.notify();
                        })),
                    )
                }),
        )
        .child(self.proxy_footer(scope, draft, false, p, cx))
    }

    pub(crate) fn proxy_page(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let narrow = width <= 760.;
        let rail_width = (width * 0.28).clamp(280., 380.);
        let rail = col()
            .id("proxy-rail")
            .gap(px(3.))
            .flex_none()
            .min_w_0()
            .p(px(10.))
            .bg(rgb(mix(p.panel, p.rail, 50)))
            .when(narrow, |el| {
                el.w_full().max_h(px(220.)).overflow_y_scroll().border_b_1()
            })
            .when(!narrow, |el| el.w(px(rail_width)).border_r_1())
            .border_color(rgb(p.line))
            .children(self.proxy_agents(p, cx));
        let detail = self.proxy_detail(
            (if narrow { width } else { width - rail_width }) < 600.,
            p,
            cx,
        );
        let workspace = card(p)
            .when(!narrow, |el| el.flex_row().min_h(px(410.)))
            .child(rail)
            .child(
                detail
                    .when(!narrow, |el| el.flex_1())
                    .when(narrow, |el| el.flex_none()),
            );
        col().flex_1().min_h_0().min_w_0()
            .child(self.settings_heading(self.t("代理配置","Proxy settings"),self.t("配置全局与按 Agent（CLI 类型）的网络代理，并在新建内置终端时自动注入环境变量。","Configure global and per-Agent network proxies for new built-in terminals."),p,cx))
            .child(col().id("proxy-page").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.proxy_panel.scroll)
                .px(self.settings_gutter()).pt(px(20.)).pb(px(44.)).gap(px(20.))
                .child(self.proxy_global(p,cx))
                .child(self.proxy_downloads(p,cx))
                .child(col().flex_none().gap(px(10.)).child(self.proxy_agents_heading(p,cx)).child(workspace)))
    }
}
