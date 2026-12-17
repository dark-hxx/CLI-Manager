use super::{CopyMenu, Draft, Mode, Proxy, ProxyPage, Target, Tool};
use crate::{editor::tool_icon, style::*, workspace::Workspace};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, FontWeight, anchored, deferred, div, point,
    prelude::*, px, rgb, size,
};

const UP: &str = "M6 15l6-6 6 6";
const SAVE: &str = "M4 3h13l4 4v13H3V3z M8 3v6h8V3 M8 20v-7h8v7";
const NETWORK: &str = "M9 3h6v6H9z M3 16h6v5H3z M15 16h6v5h-6z M12 9v4 M6 16v-3h12v3";
fn surface(p: Theme) -> u32 {
    if p.light_surface() { p.panel } else { 0x232020 }
}
fn inset(p: Theme) -> u32 {
    if p.light_surface() { p.rail } else { 0x121111 }
}
fn pill(label: impl Into<String>, color: u32, p: Theme) -> Div {
    text(label, 10.5, color)
        .font_weight(FontWeight::MEDIUM)
        .min_w_0()
        .truncate()
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(rgb(inset(p)))
}
fn agent_name(tool: Tool, large: bool, selected: bool, p: Theme) -> Div {
    row()
        .gap(px(6.))
        .min_w_0()
        .child(
            text(tool.agent_label(), if large { 15. } else { 13. }, p.text)
                .truncate()
                .min_w_0()
                .when(selected, |d| d.font_weight(FontWeight::BOLD)),
        )
        .child(p.badge(tool.command()).text_color(rgb(p.muted)).py(px(1.)))
}
fn tile(size: f32, p: Theme) -> Div {
    row()
        .flex_none()
        .size(px(size))
        .justify_center()
        .rounded_lg()
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.rail))
}
fn segment(active: bool, p: Theme) -> Div {
    row()
        .justify_center()
        .h(px(28.))
        .rounded_md()
        .border_1()
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(rgb(p.muted))
        .when(active, |d| {
            d.bg(rgb(p.active))
                .border_color(rgb(p.accent))
                .text_color(rgb(p.accent))
                .font_weight(FontWeight::BOLD)
        })
        .when(!active, |d| {
            d.border_color(gpui::transparent_black())
                .hover(move |s| s.bg(rgb(p.hover)))
        })
}
fn segments(p: Theme) -> Div {
    row()
        .p(px(3.))
        .rounded_lg()
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(inset(p)))
        .flex_none()
}

impl Workspace {
    pub(crate) fn proxy_page(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let heading = self.settings_heading(
            self.t("代理配置", "Proxy"),
            self.t(
                "配置全局与按 Agent（CLI 类型）的网络代理，并在新建内置终端时自动注入环境变量。",
                "Configure global and per-Agent proxies for new built-in terminals.",
            ),
            p,
            cx,
        );
        let Some(page) = &self.proxy_editor else {
            return heading;
        };
        let width = width - 34.;
        let narrow = width < 820.;
        let rail = if narrow {
            0.
        } else {
            (width * 0.28).clamp(280., 380.)
        };
        let agents = col()
            .id("proxy-agents")
            .flex_none()
            .p(px(10.))
            .gap(px(4.))
            .bg(rgb(p.rail))
            .border_color(rgb(p.line))
            .when(narrow, |d| d.h(px(196.)).overflow_y_scroll().border_b_1())
            .when(!narrow, |d| d.w(px(rail)).border_r_1())
            .children(
                page.agents
                    .iter()
                    .enumerate()
                    .filter(|(_, (t, d))| page.visible(*t, d, &self.prefs.connections))
                    .map(|(i, (t, d))| self.agent_row(i, *t, d, page.selected == *t, p, cx)),
            );
        let panel = col()
            .flex_none()
            .when(!narrow, |d| d.flex_row().min_h(px(410.)))
            .rounded_xl()
            .border_1()
            .border_color(rgb(p.line))
            .overflow_hidden()
            .bg(rgb(surface(p)))
            .child(agents)
            .child(
                self.agent_detail(page, width - rail - 48., p, cx)
                    .when(!narrow, |d| d.flex_1()),
            );
        col().flex_1().min_h_0().min_w_0().child(heading).child(
            col()
                .id("proxy-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&page.scroll)
                .px(px(16.))
                .py(px(20.))
                .child(self.global_proxy_card(page, width, p, cx))
                .child(self.proxy_filters(page, width, p, cx))
                .child(panel),
        )
    }

    fn global_proxy_card(&self, page: &ProxyPage, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let data = &self.prefs.connections;
        let enabled = data.global_enabled();
        let legacy = matches!(data.rule(None), Proxy::Direct);
        let status = match data.rule(None) {
            Proxy::Custom { url, .. } if enabled => {
                format!("{} · {url}", self.t("已启用", "Enabled"))
            }
            Proxy::Custom { url, .. } => {
                format!("{} {url}", self.t("未启用 · 已保存", "Disabled · Saved"))
            }
            Proxy::Direct => self.t("直连（旧配置）", "Direct (legacy)").into(),
            _ => self.t("未启用", "Disabled").into(),
        };
        let open = page.expanded;
        let caption = if open {
            self.t("收起", "Collapse")
        } else {
            self.t("配置", "Configure")
        };
        let subtitle = self.t(
            "向新启动的内置终端注入 HTTP_PROXY / HTTPS_PROXY / ALL_PROXY / NO_PROXY（外部终端不注入）。",
            "Inject HTTP_PROXY / HTTPS_PROXY / ALL_PROXY / NO_PROXY into new built-in terminals only.",
        );
        let priority = self.t(
            concat!(
                "优先级：项目级 > Agent > 全局；项目手写 env_vars 中的代理变量仍优先于代理配置。",
                "SSH 项目默认不继承本机全局/Agent 代理。当项目和 Agent 均未单独覆盖时生效。",
                "若启用 WSL2 NAT 模式，请使用宿主机局域网 IP 代替 127.0.0.1。"
            ),
            concat!(
                "Priority: explicit project env_vars > project > Agent > global. ",
                "SSH does not inherit local proxy rules. For WSL2 NAT use the host LAN IP instead of 127.0.0.1."
            ),
        );
        let title = row()
            .gap(px(8.))
            .child(
                text(self.t("全局代理", "Global proxy"), 14., p.text)
                    .flex_none()
                    .font_weight(FontWeight::BOLD),
            )
            .child(pill(status, if enabled { p.green } else { p.text }, p))
            .when(page.global.dirty(data.rule(None)), |d| {
                d.child(dot(p.accent))
            });
        let header = row()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .child(
                tile(36., p)
                    .bg(rgb(p.active))
                    .child(icon(GLOBE, 16., p.accent)),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(3.))
                    .child(title)
                    .child(text(subtitle, 12., p.muted)),
            )
            .child(
                p.button("proxy-configure", caption)
                    .child(icon(if open { UP } else { DOWN }, 13., p.sub))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(page) = &mut ui.proxy_editor {
                            page.configure(!open);
                        }
                        cx.notify();
                    })),
            )
            .child(
                self.switch_view("global-proxy-enabled", enabled, p)
                    .when(!enabled, |d| {
                        d.bg(rgb(if p.light_surface() { p.muted } else { 0x464242 }))
                    })
                    .tooltip(p.tip(self.t("切换全局代理开关", "Toggle global proxy")))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.save_proxy(None, Some(!enabled), cx)),
                    ),
            );
        let mut card = col()
            .flex_none()
            .rounded_xl()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(surface(p)))
            .child(header);
        if open {
            let hint = self.t(
                "支持 HTTP / HTTPS / SOCKS5 / SOCKS5H；在服务器地址栏粘贴完整代理 URL 可自动拆分填充。",
                "HTTP / HTTPS / SOCKS5 / SOCKS5H. Paste a proxy URL into the server field to fill it automatically.",
            );
            let details = col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    text(self.t("代理服务器", "Proxy server"), 13., p.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(text(hint, 12., p.muted));
            let mut fields = col()
                .px(px(18.))
                .py(px(14.))
                .border_t_1()
                .border_color(rgb(p.line))
                .gap(px(12.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(details)
                        .child(self.copy_button(page, None, p, cx)),
                );
            if legacy {
                let notice = self.t(
                    "旧配置会清除继承的代理变量。",
                    "Legacy direct mode clears inherited proxies.",
                );
                let reset = p
                    .button(
                        "proxy-default",
                        self.t("恢复系统默认", "Use system defaults"),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.save_proxy(None, Some(false), cx)));
                fields = fields.child(
                    row()
                        .gap(px(8.))
                        .child(text(notice, 12., p.muted).flex_1())
                        .when(!page.global.dirty(data.rule(None)), |d| d.child(reset)),
                );
            }
            card = card.child(
                fields
                    .child(self.endpoint_fields(None, width - 36., p, cx))
                    .child(self.proxy_actions(None, &page.global, p, cx)),
            );
        }
        card.child(
            row()
                .gap(px(8.))
                .px(px(18.))
                .py(px(9.))
                .bg(rgb(p.rail))
                .rounded_b_xl()
                .border_t_1()
                .border_color(rgb(p.line))
                .child(icon(NETWORK, 14., p.muted).flex_none())
                .child(text(priority, 12., p.muted).min_w_0().flex_1()),
        )
    }

    fn proxy_filters(&self, page: &ProxyPage, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let count = |mode| {
            Tool::CLIS
                .iter()
                .filter(|&&t| Mode::of(self.prefs.connections.rule(Some(t))) == mode)
                .count()
        };
        let custom = count(Mode::Custom);
        let direct = count(Mode::Direct);
        let filters = [
            (false, self.t("全部", "All"), Tool::CLIS.len()),
            (true, self.t("已覆盖", "Overridden"), custom + direct),
        ];
        let summary = row()
            .gap(px(6.))
            .flex_wrap()
            .child(
                text(self.t("按 Agent 代理", "Per-Agent proxy"), 14., p.text)
                    .font_weight(FontWeight::BOLD),
            )
            .when(custom > 0, |d| {
                d.child(pill(
                    format!("{custom} {}", self.t("项自定义", "custom")),
                    p.green,
                    p,
                ))
            })
            .when(direct > 0, |d| {
                d.child(pill(
                    format!("{direct} {}", self.t("项直连", "direct")),
                    p.blue,
                    p,
                ))
            });
        let description = self.t(
            "Agent 清单与新建项目「CLI 类型」一致。可为每个 Agent 选择继承全局、自定义代理或显式直连。",
            "Same CLI types as New Project. Choose global, custom or direct for each Agent.",
        );
        let controls = filters.into_iter().map(|(overrides, title, n)| {
            segment(overrides == page.overrides, p)
                .id(("proxy-filter", overrides as usize))
                .px(px(11.))
                .child(format!("{title} ({n})"))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(page) = &mut ui.proxy_editor {
                        page.overrides = overrides;
                    }
                    cx.notify();
                }))
        });
        row()
            .flex_none()
            .items_end()
            .mt(px(20.))
            .mb(px(10.))
            .px(px(4.))
            .gap(px(10.))
            .when(width < 680., |d| d.flex_col().items_start())
            .child(
                col()
                    .min_w_0()
                    .gap(px(3.))
                    .when(width >= 680., |d| d.flex_1())
                    .child(summary)
                    .child(text(description, 12., p.muted)),
            )
            .child(segments(p).children(controls))
    }

    fn proxy_status(&self, rule: &Proxy, short: bool) -> String {
        let data = &self.prefs.connections;
        match rule {
            Proxy::Direct => self.t("直连", "Direct").into(),
            Proxy::Custom { url, .. } => format!("{} · {url}", self.t("自定义", "Custom")),
            Proxy::Inherit => match data.rule(None) {
                Proxy::Custom { url, .. } if data.global_enabled() => {
                    format!("{} · {url}", self.t("跟随全局", "Global"))
                }
                Proxy::Direct => self.t("跟随全局 · 直连", "Global · Direct").into(),
                _ if short => self.t("跟随全局", "Inherit global").into(),
                _ => self.t("跟随全局（未启用）", "Global (disabled)").into(),
            },
        }
    }

    fn agent_row(
        &self,
        i: usize,
        tool: Tool,
        d: &Draft,
        selected: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let rule = self.prefs.connections.rule(Some(tool));
        // 左栏预览正在编辑的规则，详情标题始终展示已保存的规则。
        let (summary, tone) = match d.mode {
            Mode::Custom => (
                d.endpoint
                    .preview()
                    .map(|(url, _)| url)
                    .unwrap_or_else(|| self.t("自定义", "Custom").into()),
                p.green,
            ),
            Mode::Direct => (self.t("直连", "Direct").into(), p.blue),
            Mode::Inherit => (self.proxy_status(&Proxy::Inherit, true), p.muted),
        };
        let indicator = if d.dirty(rule) {
            Some(0xe3a342)
        } else {
            match rule {
                Proxy::Inherit => None,
                Proxy::Direct => Some(p.blue),
                _ => Some(p.green),
            }
        };
        row()
            .id(("proxy-agent", i))
            .flex_none()
            .h(px(56.))
            .px(px(10.))
            .gap(px(10.))
            .cursor_pointer()
            .rounded_lg()
            .border_1()
            .border_color(gpui::transparent_black())
            .when(selected, |d| {
                d.bg(rgb(p.hover)).border_color(rgb(p.accent).opacity(0.32))
            })
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(tile(30., p).child(tool_icon(tool, p)))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(3.))
                    .child(agent_name(tool, false, selected, p))
                    .child(text(summary, 11., tone).truncate()),
            )
            .when_some(indicator, |d, c| d.child(dot(c)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if let Some(page) = &mut ui.proxy_editor {
                    page.select(tool);
                }
                cx.notify();
            }))
    }

    fn agent_detail(&self, page: &ProxyPage, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let tool = page.selected;
        let target = Some(tool);
        let Some(draft) = page.draft(target) else {
            return div();
        };
        let data = &self.prefs.connections;
        let rule = data.rule(target);
        let color = match rule {
            Proxy::Inherit => p.text,
            Proxy::Direct => p.blue,
            _ => p.green,
        };
        let info = row()
            .gap(px(12.))
            .min_w_0()
            .when(width >= 470., |d| d.flex_1())
            .child(tile(40., p).child(tool_icon(tool, p)))
            .child(
                col()
                    .min_w_0()
                    .gap(px(4.))
                    .child(agent_name(tool, true, true, p))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(pill(self.proxy_status(rule, false), color, p))
                            .when(draft.dirty(rule), |d| {
                                d.child(
                                    text(self.t("未保存", "Unsaved"), 11., p.accent).flex_none(),
                                )
                            }),
                    ),
            );
        let modes = [
            (Mode::Inherit, self.t("跟随全局", "Inherit global")),
            (Mode::Custom, self.t("自定义代理", "Custom proxy")),
            (
                Mode::Direct,
                self.t("直连（不使用代理）", "Direct (no proxy)"),
            ),
        ];
        let selector = segments(p).children(modes.into_iter().map(|(mode, label)| {
            segment(draft.mode == mode, p)
                .id(("proxy-mode", mode as usize))
                .flex_1()
                .when(width < 400., |d| {
                    d.text_size(px(11.)).h(px(40.)).text_center()
                })
                .child(label)
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(page) = &mut ui.proxy_editor {
                        page.select(tool);
                        if let Some(d) = page.draft_mut(target) {
                            d.mode = mode;
                            d.error = None;
                        }
                    }
                    cx.notify();
                }))
        }));
        let body = if draft.mode == Mode::Custom {
            self.endpoint_fields(target, width, p, cx)
        } else {
            let msg = match (draft.mode, data.rule(None)) {
                (Mode::Direct, _) | (_, Proxy::Direct) => self
                    .t(
                        "覆盖全局代理，并在创建终端进程时清除宿主机继承的代理环境变量。",
                        "Clear inherited proxy variables when starting the terminal.",
                    )
                    .to_owned(),
                (_, Proxy::Custom { url, .. }) if data.global_enabled() => format!(
                    "{}{url}",
                    self.t("当前将跟随全局代理：", "Using global proxy: ")
                ),
                _ => self
                    .t(
                        "当前全局代理未启用，将按直连或系统默认环境启动。",
                        "Global proxy is disabled. The terminal will use system defaults.",
                    )
                    .to_owned(),
            };
            row()
                .min_h(px(56.))
                .px(px(14.))
                .py(px(12.))
                .gap(px(12.))
                .rounded_lg()
                .bg(rgb(p.rail))
                .border_1()
                .border_color(rgb(p.line))
                .when(draft.mode == Mode::Direct, |d| {
                    d.bg(rgb(p.green).opacity(0.06))
                        .border_color(rgb(p.green).opacity(0.2))
                })
                .when(draft.mode == Mode::Inherit && data.global_enabled(), |d| {
                    d.bg(rgb(p.accent).opacity(0.06))
                        .border_color(rgb(p.accent).opacity(0.2))
                })
                .child(text(msg, 12., p.muted).min_w_0().flex_1())
                .when(draft.mode == Mode::Inherit && !data.global_enabled(), |d| {
                    d.child(
                        p.button(
                            "configure-global",
                            self.t("配置全局代理", "Configure global"),
                        )
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(page) = &mut ui.proxy_editor {
                                page.configure(true);
                            }
                            cx.notify();
                        })),
                    )
                })
        };
        col()
            .px(px(24.))
            .py(px(20.))
            .min_w_0()
            .gap(px(16.))
            .child(
                row()
                    .gap(px(10.))
                    .pb(px(14.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .when(width < 470., |d| d.flex_col().items_start())
                    .child(info)
                    .child(self.copy_button(page, target, p, cx)),
            )
            .child(selector)
            .child(body)
            .child(self.proxy_actions(target, draft, p, cx))
    }

    fn proxy_actions(&self, target: Target, draft: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let dirty = draft.dirty(self.prefs.connections.rule(target));
        let can_save = dirty || draft.error.is_some();
        let id = target.is_some() as usize;
        let actions = row()
            .gap(px(10.))
            .justify_end()
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when(target.is_none() || draft.mode == Mode::Custom, |d| {
                d.child(self.proxy_test_controls(target, p, cx))
            })
            .when(dirty, |d| {
                d.child(
                    p.button(("proxy-revert", id), "")
                        .child(icon(REFRESH, 13., p.muted))
                        .child(self.t("还原", "Reset"))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            let lang = ui.lang();
                            if let Some(page) = &mut ui.proxy_editor {
                                page.reset(target, &ui.prefs.connections, lang);
                            }
                            cx.notify();
                        })),
                )
            })
            .child(
                row()
                    .id(("proxy-save", id))
                    .flex_none()
                    .gap(px(8.))
                    .px(px(12.))
                    .h(px(32.))
                    .rounded_md()
                    .bg(rgb(if can_save { p.primary } else { p.hover }))
                    .text_size(px(13.))
                    .text_color(rgb(if can_save { p.on_primary } else { p.muted }))
                    .child(icon(
                        SAVE,
                        14.,
                        if can_save { p.on_primary } else { p.muted },
                    ))
                    .child(self.t("保存", "Save"))
                    .when(!can_save, |d| d.opacity(0.6))
                    .when(can_save, |d| {
                        d.cursor_pointer().hover(|s| s.opacity(0.9)).on_click(
                            cx.listener(move |ui, _, _, cx| ui.save_proxy(target, None, cx)),
                        )
                    }),
            );
        col()
            .gap(px(8.))
            .when_some(draft.error, |d, e| d.child(text(e, 12., p.red)))
            .child(actions)
    }

    fn copy_button(&self, page: &ProxyPage, target: Target, p: Theme, cx: &Context<Self>) -> Div {
        let menu = page.menu.as_ref().filter(|m| m.target == target);
        let open = menu.is_some();
        let button = p
            .button(("proxy-copy", target.is_some() as usize), "")
            .child(icon(COPY, 14., p.sub))
            .child(self.t("从已有配置复制", "Copy from existing"))
            .child(icon(if menu.is_some() { UP } else { DOWN }, 13., p.sub))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if let Some(page) = &mut ui.proxy_editor {
                    if open {
                        page.menu = None;
                    } else {
                        page.copy_menu(target);
                    }
                }
                cx.notify();
            }));
        div()
            .relative()
            .flex_none()
            .child(button)
            .when_some(menu, |d, m| {
                d.child(
                    div().absolute().right_0().top_0().child(
                        deferred(
                            anchored()
                                .position_mode(AnchoredPositionMode::Local)
                                .attach(
                                    Bounds::new(Default::default(), size(px(0.), px(32.))),
                                    Anchor::BottomRight,
                                )
                                .offset(point(px(0.), px(4.)))
                                .snap_to_window_with_margin(px(8.))
                                .child(self.copy_sources(m, p, cx)),
                        )
                        .with_priority(3),
                    ),
                )
            })
    }

    fn copy_sources(
        &self,
        menu: &CopyMenu,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let target = menu.target;
        let list = col()
            .id("proxy-copy-list")
            .max_h(px(270.))
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .children(
                menu.sources
                    .iter()
                    .enumerate()
                    .map(|(index, (source, url, auth))| {
                        let name =
                            source.map_or(self.t("全局代理", "Global proxy"), Tool::agent_label);
                        col()
                            .id(("proxy-source", index))
                            .flex_none()
                            .rounded_md()
                            .px(px(9.))
                            .py(px(6.))
                            .gap(px(3.))
                            .cursor_pointer()
                            .when(menu.cursor == index, |d| d.bg(rgb(p.hover)))
                            .hover(move |s| s.bg(rgb(p.active)))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(source.map_or_else(
                                        || row().child(icon(GLOBE, 14., p.muted)),
                                        |tool| tool_icon(tool, p),
                                    ))
                                    .child(text(name, 13., p.text).flex_1().truncate())
                                    .when(*auth, |d| {
                                        d.child(pill(self.t("含认证", "Auth"), p.sub, p))
                                    }),
                            )
                            .child(text(url, 11., p.muted).truncate())
                            .on_click(cx.listener(move |ui, _, _, cx| ui.copy_proxy(index, cx)))
                    }),
            );
        col()
            .id("proxy-copy-dropdown")
            .occlude()
            .w(px(300.))
            .p(px(5.))
            .bg(rgb(p.panel))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                if let Some(page) = &mut ui.proxy_editor
                    && page.menu.as_ref().is_some_and(|m| m.target == target)
                {
                    page.menu = None;
                    cx.notify();
                }
            }))
            .child(
                text(
                    self.t(
                        "复制代理地址、认证与 NO_PROXY",
                        "Copy proxy, credentials and NO_PROXY",
                    ),
                    12.,
                    p.sub,
                )
                .p(px(8.)),
            )
            .when(menu.sources.is_empty(), |d| {
                d.child(
                    text(
                        self.t("暂无其他已配置的代理可复制", "No other configured proxies"),
                        12.,
                        p.muted,
                    )
                    .p(px(8.)),
                )
            })
            .child(list)
    }
}
