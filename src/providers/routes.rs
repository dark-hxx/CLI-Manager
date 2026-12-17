//! FarDock 的路由边界是本机 CLI 的启动快照，不劫持其他进程的 HTTP 请求。
use super::{Surface, Tool, Workspace};
use crate::{model::Provider, settings::Section, style::*, workspace::Confirm};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb};

fn short(value: &str) -> String {
    if value.chars().count() > 128 {
        format!("{}…", value.chars().take(127).collect::<String>())
    } else {
        value.to_owned()
    }
}

impl Workspace {
    pub(super) fn follow_provider_label(&self, tool: Tool) -> &'static str {
        if self.prefs.default_provider(tool).is_some() {
            self.t("跟随工作区默认", "Use workspace default")
        } else {
            self.t("跟随 CLI 默认配置", "Use CLI default")
        }
    }

    pub(crate) fn provider_default_confirmation(
        &self,
        tool: Tool,
        id: Option<u64>,
    ) -> (&'static str, String, &'static str) {
        let source = self
            .prefs
            .providers
            .iter()
            .find(|p| Some(p.id) == id && p.tool == tool);
        let name = source.map_or(self.t("CLI 默认", "CLI default"), |p| p.name.as_str());
        let count = self
            .prefs
            .projects
            .iter()
            .filter(|p| p.ssh.is_none() && p.provider(tool).is_none())
            .count();
        let endpoint = source.map_or(String::new(), |item| item.summary(self.prefs.common(tool)));
        let endpoint = short(&endpoint);
        let name = short(name);
        let projects = self.t(
            "未单独绑定的本机项目：",
            "Local projects without an override:",
        );
        let notice=self.t(
            "后续新建或续聊可能向此供应商发送内容。项目单独绑定和现有进程不变，不写入 CLI 全局配置。",
            "New launches and resumed conversations may send content to this provider. Project overrides, running sessions and global CLI files stay unchanged.",
        );
        (
            self.t("更改工作区默认供应商？", "Change workspace default?"),
            format!(
                "{} → {name}\n{endpoint}\n{projects} {count}\n{notice}",
                tool.label()
            ),
            self.t("确认更改", "Confirm"),
        )
    }

    pub(crate) fn apply_provider_default(
        &mut self,
        tool: Tool,
        id: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if !self.in_catalog() || tool != self.provider_tool || !self.provider_writable(cx) {
            return;
        }
        if !self.prefs.set_default_provider(tool, id) {
            self.show(
                self.t(
                    "供应商状态已变更，请重新确认",
                    "Provider changed. Review again.",
                ),
                cx,
            );
            return;
        }
        self.save_provider_change(
            self.t(
                "工作区默认已保存，仅影响后续新会话",
                "Default saved for new launches",
            )
            .into(),
            cx,
        );
    }

    fn route_candidate(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.id;
        let tool = item.tool;
        let current = self.prefs.default_provider(tool) == Some(id);
        let available = self.prefs.can_route(tool, id);
        row()
            .h(px(54.))
            .gap(px(9.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(dot(if current {
                p.accent
            } else if available {
                p.green
            } else {
                p.muted
            }))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(3.))
                    .child(
                        text(&item.name, 13., p.text)
                            .font_weight(FontWeight::MEDIUM)
                            .truncate(),
                    )
                    .child(text(item.summary(self.prefs.common(tool)), 12., p.muted).truncate()),
            )
            .when(current, |el| {
                el.child(
                    p.badge(self.t("工作区默认", "Default"))
                        .text_color(rgb(p.accent)),
                )
            })
            .when(!current && !available, |el| {
                el.child(self.provider_status(item, p))
            })
            .child(
                p.icon_button(("route-details", id), CODE)
                    .tooltip(p.tip(self.t("供应商详情", "Provider details")))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.open_details(id, cx))),
            )
            .when(available || current, |el| {
                el.child(
                    p.button(
                        ("route-set", id),
                        if current {
                            self.t("恢复 CLI 默认", "Reset")
                        } else {
                            self.t("设为默认", "Set default")
                        },
                    )
                    .h(px(28.))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.ask(Confirm::ProviderDefault(tool, (!current).then_some(id)), cx)
                    })),
                )
            })
    }

    pub(super) fn provider_routes(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let providers = self.prefs.providers.iter().filter(|item| item.tool == tool);
        let empty = providers.clone().next().is_none();
        let description=self.t(
            "本机启动顺序：项目指定 → 工作区默认 → CLI 自身配置。仅作用于新会话，不运行中转服务或自动切换。",
            "New local launches: project override → workspace default → CLI settings. No relay service or automatic failover.",
        );
        let defaults = super::details::card(p)
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(BRANCH, 16., p.accent))
                    .child(
                        text(self.t("工作区默认供应商", "Workspace default"), 15., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1())
                    .child(
                        p.button("route-proxy", self.t("出站代理", "Outbound proxy"))
                            .child(icon(EXTERNAL, 13., p.sub))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.reset_input();
                                ui.section = Section::Proxy;
                                ui.refresh_settings_section(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(text(description, 12., p.sub).line_height(px(18.)))
            .when(empty, |el| {
                el.child(
                    p.button("routes-add-first", self.t("去供应商目录", "Go to catalog"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.switch_provider_surface(Surface::Catalog, cx)
                        })),
                )
            })
            .child(col().children(providers.map(|item| self.route_candidate(item, p, cx))));
        let active = self
            .tabs
            .iter()
            .filter(|tab| {
                tab.tool == tool && tab.session().is_some_and(|s| !s.done()) && tab.ssh.is_none()
            })
            .collect::<Vec<_>>();
        let sessions = super::details::card(p)
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(TERMINAL, 16., p.accent))
                    .child(
                        text(self.t("运行中的会话", "Live sessions"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(active.len().to_string())),
            )
            .when(active.is_empty(), |el| {
                el.child(text(
                    self.t(
                        "此工具暂无运行中的会话。",
                        "No active sessions for this tool.",
                    ),
                    12.,
                    p.muted,
                ))
            })
            .children(active.into_iter().map(|tab| {
                let project = self.prefs.project(tab.project);
                let launched = tab
                    .provider
                    .as_deref()
                    .unwrap_or_else(|| self.t("CLI 默认", "CLI default"));
                let next = project
                    .and_then(|project| self.prefs.provider(project, tool))
                    .map_or(self.t("CLI 默认", "CLI default"), |p| p.name.as_str());
                row()
                    .gap(px(9.))
                    .child(
                        text(
                            format!("#{} · {}", tab.id, project.map_or("", |p| &p.name)),
                            13.,
                            p.text,
                        )
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .child(text(launched, 12., p.sub).min_w_0().truncate())
                    .when(next != launched, |el| {
                        el.child(
                            text(format!("{}: {next}", self.t("下次", "Next")), 12., p.accent)
                                .min_w_0()
                                .truncate(),
                        )
                    })
            }));
        col().flex_1().min_h_0().child(
            col()
                .id("routing-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(12.))
                .child(defaults)
                .child(sessions),
        )
    }
}

#[test]
fn launched_profile_is_stable_when_workspace_default_or_override_changes() -> anyhow::Result<()> {
    use crate::{model::Settings, provider::LaunchProvider};
    let tmp = tempfile::tempdir()?;
    let mut prefs = Settings::default();
    let project = prefs.select(tmp.path().into());
    let [a, b] = ["studio", "prototype"].map(|name| {
        let id = prefs.allocate();
        prefs.providers.push(Provider {
            id,
            tool: Tool::Codex,
            name: name.into(),
            target: name.into(),
            managed: None,
        });
        id
    });
    let route = |prefs: &Settings| {
        prefs
            .provider(prefs.project(project).unwrap(), Tool::Codex)
            .map(|p| p.id)
    };
    assert!(prefs.set_provider_enabled(a, false));
    assert!(!prefs.set_default_provider(Tool::Codex, Some(a)));
    assert!(prefs.set_provider_enabled(a, true));
    assert!(!prefs.set_default_provider(Tool::Claude, Some(a)));
    assert!(prefs.set_default_provider(Tool::Codex, Some(a)));
    assert_eq!(route(&prefs), Some(a));
    assert!(!prefs.set_provider_enabled(a, false));
    assert!(!prefs.remove_provider(a));
    let prev = LaunchProvider::capture(&prefs.providers[0], &prefs);
    assert!(prefs.bind(project, Tool::Codex, Some(b)));
    let mut stored = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
    assert!(
        stored
            .provider(stored.project(project).unwrap(), Tool::Claude)
            .is_none()
    );
    assert_eq!(route(&stored), Some(b));
    assert!(stored.bind(project, Tool::Codex, None));
    assert_eq!(route(&stored), Some(a));
    assert!(stored.set_default_provider(Tool::Codex, Some(b)));
    assert_eq!(route(&stored), Some(b));
    assert!(stored.remove_provider(a));
    assert_eq!(
        prev.prepare(Tool::Codex, &[], &mut Default::default())?
            .target
            .as_deref(),
        Some("studio")
    );
    assert!(stored.set_default_provider(Tool::Codex, None));
    assert_eq!(route(&stored), None);
    Ok(())
}
