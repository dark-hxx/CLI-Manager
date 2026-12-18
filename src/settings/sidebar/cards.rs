use super::*;
use crate::{
    settings::{
        palettes::{mix, ratio},
        status_bar::compact_tokens,
    },
    workspace::Page,
};

impl Workspace {
    pub(super) fn skin_colors(&self, id: usize) -> [u32; 3] {
        match id {
            1 => [0x0a0a0a, 0xececec, 0x3dd68c],
            2 => [0xfbf4e8, 0x2e2418, 0x2f8797],
            3 => [0xfff2e4, 0x331d12, 0xc77a1d],
            4 => [0xf8efe1, 0x2b251d, 0x4f8790],
            5 => [0xf6eadc, 0x30251c, 0x596f9c],
            _ => {
                let t = self.prefs.appearance.terminal_palette(self.prefs.light);
                [t.background, t.foreground, t.ansi[6]]
            }
        }
    }

    pub(crate) fn side_theme(&self) -> Theme {
        self.surface_theme(self.skin_colors(self.prefs.appearance.sidebar.skin))
    }

    pub(crate) fn terminal_theme(&self) -> Theme {
        self.surface_theme(self.skin_colors(0))
    }

    fn surface_theme(&self, [bg, fg, accent]: [u32; 3]) -> Theme {
        let light = ratio(bg, 0) > ratio(bg, 0xffffff);
        let mut p = Theme::new(light);
        p.classic = self.prefs.appearance.general.classic;
        let fg = if ratio(bg, fg) >= 4.5 {
            fg
        } else if light {
            0
        } else {
            0xffffff
        };
        let accent = if ratio(bg, accent) >= 3. {
            accent
        } else {
            mix(bg, fg, 80)
        };
        p.bg = bg;
        p.rail = bg;
        p.nav = bg;
        p.panel = mix(bg, fg, 5);
        p.raised = mix(bg, fg, 8);
        p.line = mix(bg, fg, 15);
        p.hover = mix(bg, fg, 10);
        p.pressed = mix(bg, fg, 16);
        p.text = fg;
        p.sub = mix(bg, fg, 85);
        p.muted = mix(bg, fg, 70);
        p.accent = accent;
        p.active = mix(bg, accent, 19);
        p.primary = accent;
        p.primary_hover = mix(accent, fg, 16);
        p.on_primary = if ratio(accent, 0) > ratio(accent, 0xffffff) {
            0
        } else {
            0xffffff
        };
        p
    }
    fn stats_card(&self, group: Group, id: usize, p: Theme, cx: &Context<Self>) -> Div {
        let title = self.side_title(group, id);
        let symbol = match group {
            Group::Stats => [
                symbols::TERMINAL,
                symbols::COINS,
                symbols::FILES,
                symbols::STATS,
                symbols::BOT,
                symbols::PUZZLE,
                symbols::LAYERS,
                symbols::GIT,
            ]
            .get(id),
            Group::Resources => [
                symbols::SERVER,
                symbols::CPU,
                symbols::DATA,
                symbols::GLOBE,
                symbols::FILES,
                symbols::LAYERS,
                symbols::STATS,
            ]
            .get(id),
        }
        .copied()
        .unwrap_or(symbols::STATS);
        let tint = if matches!(group, Group::Resources) {
            p.green
        } else {
            symbol.color(p)
        };
        let summary = match (group, id) {
            (Group::Stats, 0) => Some(self.info_value(0)),
            (Group::Stats, 1) => self
                .linked_usage()
                .map(|usage| compact_tokens(usage.totals().iter().sum())),
            (Group::Stats, 3) => self
                .linked_usage()
                .map(|usage| format!("{} {}", usage.trend.len(), self.t("条", "samples"))),
            (Group::Stats, 5) => self
                .linked_report()
                .map(|usage| format!("{} {}", usage.activity[2], self.t("次", "calls"))),
            (Group::Resources, 1) => Some(self.info_value(6)),
            (Group::Resources, 2) => Some(self.info_value(7)),
            _ => None,
        };
        let body = p
            .panel_card(false)
            .rounded(px(13.))
            .p(px(11.))
            .gap(px(7.))
            .child(
                row()
                    .gap(px(8.))
                    .mb(px(2.))
                    .child(
                        row()
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(mix(p.panel, tint, 25)))
                            .bg(rgb(mix(p.panel, tint, 10)))
                            .child(p.status(symbol, 15., tint)),
                    )
                    .child(
                        text(
                            title,
                            13.,
                            if matches!(group, Group::Resources) {
                                tint
                            } else {
                                p.text
                            },
                        )
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::BOLD),
                    )
                    .when_some(summary, |header, summary| {
                        header.child(gpui::div().flex_1()).child(
                            text(summary, 11., tint)
                                .min_w_0()
                                .truncate()
                                .px(px(7.))
                                .py(px(3.))
                                .rounded_md()
                                .bg(rgb(mix(p.panel, tint, 9)))
                                .border_1()
                                .border_color(rgb(mix(p.panel, tint, 32))),
                        )
                    }),
            );
        let line = |label: &str, value: String| {
            row()
                .gap(px(7.))
                .border_t_1()
                .border_color(rgb(mix(p.panel, p.text, 9)))
                .pt(px(6.))
                .child(text(label, 11., p.muted).flex_1().min_w_0().truncate())
                .child(
                    text(value, 12., p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .max_w(px(145.))
                        .truncate(),
                )
        };
        let s = self.preferences.stats;
        let labels = self.labels();
        match (group, id) {
            (Group::Stats, 0) => self.session_metrics(body, p, cx),
            (Group::Stats, 1) => self.tokens_card(body, p, cx),
            (Group::Stats, 2) => {
                let Some((value, cost)) = self.project_usage() else {
                    return body.child(text(
                        self.t(
                            "所选历史中暂无当前目录的今日记录",
                            "No usage for this directory today in selected sources",
                        ),
                        12.,
                        p.muted,
                    ));
                };
                body.child(line(labels[15], value))
                    .child(line(labels[16], cost))
            }
            (Group::Stats, 3) => {
                let Some(usage) = self.linked_usage() else {
                    return body.child(text(
                        self.t("尚未关联主会话记录", "No linked parent session"),
                        12.,
                        p.muted,
                    ));
                };
                let peak = usage.trend.iter().copied().max().unwrap_or_default();
                body.child(charts::plot(
                    vec![(usage.trend.iter().copied().map(Some).collect(), p.accent)],
                    1,
                    p,
                ))
                .child(charts::field(
                    self.t("Token 增量 · 峰值", "Token delta · peak"),
                    compact_tokens(peak),
                    p.accent,
                    p,
                ))
            }
            (Group::Stats, 4) => {
                let usage = self.linked_usage();
                body.child(line(
                    self.t("模型", "Model"),
                    usage
                        .map(|u| u.active_model.clone())
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "—".into()),
                ))
                .child(line(
                    self.t("最近输入 / 上限", "Last input / limit"),
                    usage
                        .and_then(|u| u.context)
                        .map_or_else(|| "—".into(), |(n, m)| format!("{n} / {m}")),
                ))
                .child(line(labels[1], self.info_value(1)))
                .when_some(
                    usage
                        .and_then(|usage| usage.context)
                        .filter(|&(_, limit)| limit > 0),
                    |body, (used, limit)| {
                        let fraction = used.min(limit) as f32 / limit as f32;
                        body.child(charts::field(
                            self.t("上下文占用", "Context used"),
                            format!("{:.1}%", fraction * 100.),
                            p.green,
                            p,
                        ))
                        .child(
                            row()
                                .h(px(6.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgb(p.bg))
                                .child(
                                    gpui::div()
                                        .h_full()
                                        .w(gpui::relative(fraction))
                                        .bg(rgb(p.green)),
                                ),
                        )
                    },
                )
            }
            (Group::Stats, 5) => {
                let (mcp, skills) = self.prefs.extensions.local_counts();
                let mut tools: Vec<_> = self
                    .linked_report()
                    .into_iter()
                    .flat_map(|report| report.tools.iter())
                    .collect();
                tools.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
                body.child(line(labels[0], self.info_value(0)))
                    .children(
                        tools
                            .into_iter()
                            .take(8)
                            .map(|(name, count)| line(name, count.to_string())),
                    )
                    .child(line(self.t("本地 MCP", "Local MCP"), mcp.to_string()))
                    .child(line(
                        self.t("本地 Skills", "Local Skills"),
                        skills.to_string(),
                    ))
            }
            (Group::Stats, 6) => {
                let count = self
                    .active()
                    .map(|id| self.linked_agent_count(id))
                    .unwrap_or(0);
                body.child(line(
                    self.t("活跃子代理", "Active subagents"),
                    count.to_string(),
                ))
                .children([("Claude Code", 0), ("Codex", 1)].map(|(name, i)| {
                    line(
                        &format!("{name} Hook"),
                        if self.prefs.appearance.notifications.bridges[i] {
                            self.t("开", "On")
                        } else {
                            self.t("关", "Off")
                        }
                        .to_owned(),
                    )
                }))
            }
            (Group::Stats, 7) => {
                let changes = self
                    .linked_usage()
                    .map(|u| u.changes.as_slice())
                    .unwrap_or_default();
                body.when(changes.is_empty(), |e| {
                    e.child(text(
                        self.t(
                            "暂无关联会话的文件变更记录",
                            "No file edits in linked session",
                        ),
                        12.,
                        p.muted,
                    ))
                })
                .children(changes.iter().rev().enumerate().map(|(i, path)| {
                    text(path, 12., p.text)
                        .id(("change-file", i))
                        .truncate()
                        .tooltip(p.tip(path.clone()))
                }))
            }
            (Group::Resources, 6) => body
                .child(text(
                    self.t(
                        "CPU 排行 · 前 5 名（单核 100%）",
                        "Top 5 by CPU (100% per core)",
                    ),
                    12.,
                    p.muted,
                ))
                .when(self.preferences.top_processes.is_empty(), |e| {
                    e.child(text("—", 12., p.muted))
                })
                .children(
                    self.preferences.top_processes.iter().map(|item| {
                        line(&item.name, format!("{:.1}% · {} MiB", item.cpu, item.mib))
                    }),
                ),
            (Group::Resources, 0..=4) => self.resource_metrics(body, id, p),
            (Group::Resources, 5) if !cfg!(windows) => body.child(text(
                self.t(
                    "当前系统未提供 GPU 使用率和独立显存数据。",
                    "GPU usage and dedicated memory are unavailable on this system.",
                ),
                12.,
                p.muted,
            )),
            (Group::Resources, 5) => body
                .child(line(
                    self.t("引擎占用率", "Engine usage"),
                    s.gpu.map_or_else(|| "—".into(), |v| format!("{v}%")),
                ))
                .child(line(
                    labels[23],
                    s.vram
                        .map_or_else(|| "—".into(), |v| format!("{} MiB", v / 1_048_576)),
                )),
            _ => body,
        }
    }

    pub(crate) fn side_name(&self) -> &'static str {
        match self.preferences.side_view {
            SideView::Stats => self.t("实时统计", "Live stats"),
            SideView::Resources => self.t("系统资源监控", "System resources"),
            SideView::Timeline => self.t("时间轴", "Timeline"),
        }
    }
    pub(crate) fn cpu_cat(&self, p: Theme) -> gpui::Stateful<Div> {
        let cpu = self.preferences.stats.cpu;
        let color = match cpu {
            Some(85..) => p.red,
            Some(55..) => p.accent,
            _ => p.sub,
        };
        col()
            .id("cpu-cat")
            .items_center()
            .flex_none()
            .tooltip(p.tip(self.t("本机 CPU 使用率", "Local CPU usage")))
            .child(icon("CliCat", 26., color).h(px(19.)))
            .child(text(
                cpu.map_or_else(|| "—".into(), |n| format!("{n}%")),
                10.,
                color,
            ))
    }
    pub(crate) fn stats_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let sidebar = &self.prefs.appearance.sidebar;
        let groups = [
            (Group::Stats, &sidebar.stats),
            (Group::Resources, &sidebar.resources),
        ];
        let view = self.preferences.side_view;
        let mut p = p;
        if sidebar.skin == 1 {
            p.panel = 0x202020;
            p.line = 0x3e3e3e;
            p.accent = 0x55cee5;
            p.green = 0x3dd68c;
            p.red = 0xf46668;
            p.blue = 0x619afa;
        }
        col()
            .flex_1()
            .min_h_0()
            .when(view != SideView::Timeline, |body| {
                body.child(self.metrics_header(p, cx))
            })
            .child(
                col()
                    .id(("stats-scroll", view as usize))
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .p(px(10.))
                    .gap(px(10.))
                    .when(view == SideView::Timeline, |e| {
                        e.child(text(
                            self.t(
                                "时间轴 · 本次运行的 Hook 事件",
                                "Timeline · Hook events this run",
                            ),
                            14.,
                            p.text,
                        ))
                        .when(self.preferences.events.is_empty(), |e| {
                            e.child(text(self.t("暂无事件", "No events"), 13., p.muted))
                        })
                        .children(
                            self.preferences
                                .events
                                .iter()
                                .map(|v| text(self.event_label(v), 12., p.sub)),
                        )
                    })
                    .children(
                        groups
                            .into_iter()
                            .filter(|(group, _)| {
                                matches!(
                                    (view, group),
                                    (SideView::Stats, Group::Stats)
                                        | (SideView::Resources, Group::Resources)
                                )
                            })
                            .map(|(group, list)| {
                                let empty = !list.iter().any(|x| x.1);
                                col()
                                    .flex_none()
                                    .gap(px(10.))
                                    .children(
                                        list.iter()
                                            .filter(|x| x.1)
                                            .map(|x| self.stats_card(group, x.0, p, cx)),
                                    )
                                    .when(empty, |e| {
                                        e.child(
                                            p.button(
                                                ("side-configure", group as usize),
                                                self.t(
                                                    "所有卡片已隐藏 · 配置",
                                                    "All cards hidden · Configure",
                                                ),
                                            )
                                            .on_click(
                                                cx.listener(move |ui, _, _, cx| {
                                                    ui.navigate(Page::Settings, cx);
                                                    ui.section =
                                                        crate::settings::Section::Workspace;
                                                    ui.edit_sidebar(cx, |a| {
                                                        a.sidebar.expanded[group as usize + 2] =
                                                            true
                                                    });
                                                }),
                                            ),
                                        )
                                    })
                            }),
                    ),
            )
    }
}
