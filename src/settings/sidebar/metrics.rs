use super::{charts::*, *};
use crate::model::Tool;
use crate::settings::{
    mix,
    status_bar::{compact_tokens, rate},
};

fn capacity(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / 1_073_741_824.)
}

fn storage(used: u64, total: u64, color: u32, theme: Theme, labels: [&str; 3]) -> Div {
    let free = total.saturating_sub(used);
    let percent = 100. * used as f64 / total.max(1) as f64;
    row()
        .gap(px(12.))
        .child(ring(
            vec![(used, color), (free, theme.muted)],
            format!("{percent:.0}%"),
            theme,
        ))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(field(labels[0], capacity(used), color, theme))
                .child(field(labels[1], capacity(free), theme.green, theme))
                .child(field(labels[2], capacity(total), theme.text, theme)),
        )
}

impl Workspace {
    pub(super) fn with_metrics_header(&self, body: Div, theme: Theme, cx: &Context<Self>) -> Div {
        let stats = self.preferences.side_view == SideView::Stats;
        let tab = self.active().and_then(|id| self.tab(id));
        // 手动关联的历史只提供用量，不能把它的来源当成正在运行的 CLI。
        let cli = tab
            .filter(|_| stats)
            .map(|tab| self.agents.live_source(tab.id).map_or(tab.tool, |s| s.tool))
            .filter(|tool| Tool::CLIS.contains(tool));
        let live = !stats || tab.is_some_and(|tab| tab.live());
        let indicator = if live { theme.green } else { theme.muted };
        let header = row()
            .flex_none()
            .h(px(37.))
            .px(px(9.))
            .gap(px(if stats { 3. } else { 6. }))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(sheen(theme.panel, theme.bg))
            .child(
                row()
                    .size(px(24.))
                    .flex_none()
                    .justify_center()
                    .child(dot(indicator).size(px(8.))),
            )
            .child(
                text(
                    if stats {
                        self.side_name()
                    } else {
                        self.t("系统资源", "System")
                    },
                    12.,
                    theme.text,
                )
                .font_weight(FontWeight::BOLD)
                .min_w_0()
                .truncate(),
            )
            .when_some(cli, |header, tool| {
                let tint = match tool {
                    Tool::Claude if theme.light_surface() => 0x915b00,
                    Tool::Claude => 0xe7c54e,
                    _ => theme.accent,
                };
                let label = match tool {
                    Tool::Agy => "antigravity",
                    Tool::DeepSeek => "deepseek",
                    _ => tool.command(),
                };
                header.child(
                    row()
                        .id("stats-cli")
                        .h(px(20.))
                        .px(px(4.))
                        .min_w(px(26.))
                        .max_w(px(84.))
                        .gap(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(mix(theme.bg, tint, 34)))
                        .bg(rgb(mix(theme.bg, tint, 8)))
                        .tooltip(theme.tip(tool.label()))
                        .child(crate::editor::tool_icon(tool, theme))
                        .child(
                            text(label, 10., tint)
                                .font_weight(FontWeight::SEMIBOLD)
                                .min_w_0()
                                .truncate(),
                        ),
                )
            })
            .child(
                text(&self.preferences.sampled_at, 10., theme.muted)
                    .min_w_0()
                    .flex_1()
                    .text_right()
                    .truncate(),
            )
            .when(stats, |header| {
                header.child(
                    theme
                        .icon_button("stats-usage", "Coins")
                        .size(px(20.))
                        .tooltip(theme.tip(self.t("查看会话用量与费用", "Session usage and costs")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.open_sessions(ui.project_id(), cx);
                            ui.show_session_usage(true, cx);
                        })),
                )
            });
        #[cfg(windows)]
        let (body, header) = if stats {
            self.with_stats_screenshot(body, header, indicator, theme, cx)
        } else {
            (body, header)
        };
        body.child(
            header.child(
                theme
                    .icon_button("stats-refresh", REFRESH)
                    .size(px(20.))
                    .tooltip(theme.tip(self.t("刷新采样", "Refresh samples")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if stats {
                            ui.refresh_linked_estimate();
                        }
                        ui.refresh_stats();
                        cx.notify();
                    })),
            ),
        )
    }

    pub(super) fn session_metrics(&self, body: Div, theme: Theme, cx: &Context<Self>) -> Div {
        let body = body.when(self.tabs.len() > 1, |body| {
            body.child(
                row()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(self.tabs.iter().map(|tab| {
                        let (id, project) = (tab.id, tab.project);
                        let title = self
                            .prefs
                            .project(project)
                            .map_or("—", |project| &project.name);
                        row()
                            .id(("stats-session", id))
                            .cursor_pointer()
                            .rounded_md()
                            .gap(px(4.))
                            .px(px(6.))
                            .h(px(24.))
                            .when(self.active() == Some(id), |button| {
                                button.bg(rgb(theme.active))
                            })
                            .hover(move |style| style.bg(rgb(theme.hover)))
                            .child(Self::tab_icon(tab, theme))
                            .child(text(title, 11., theme.sub).max_w(px(80.)).truncate())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.choose(project, cx);
                                ui.focus_tab(id, cx);
                            }))
                    })),
            )
        });
        let Some(tab) = self.active().and_then(|id| self.tab(id)) else {
            return body.child(text(
                self.t("暂无活动终端", "No active terminal"),
                12.,
                theme.muted,
            ));
        };
        let project = self.prefs.project(tab.project);
        let session = tab.session();
        let path = session
            .map(|session| &session.cwd)
            .or_else(|| project.map(|project| &project.path))
            .map(|path| path.display().to_string())
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| "—".into());
        let native = self.agents.live_source(tab.id);
        let identity = native
            .map(|source| source.parent.clone())
            .or_else(|| session.map(|session| session.id.to_string()));
        let elapsed = session
            .filter(|session| !session.done())
            .map(|session| session.started.elapsed().as_secs());
        let duration = elapsed.map_or_else(
            || "—".into(),
            |seconds| {
                if seconds >= 3600 {
                    format!("{}h {}m", seconds / 3600, seconds / 60 % 60)
                } else {
                    format!("{}m {}s", seconds / 60, seconds % 60)
                }
            },
        );
        let report = self.linked_report();
        let counts = report.map(|report| report.activity);
        let colors = [theme.accent, theme.blue, 0xe9bd4e];
        let labels = [
            self.t("用户", "User"),
            self.t("助手", "AI"),
            self.t("工具", "Tool"),
        ];
        body.child(field(
            self.t("项目", "Project"),
            project.map_or("—", |project| &project.name).to_string(),
            theme.text,
            theme,
        ))
        .child(
            field(self.t("路径", "Path"), path.clone(), theme.sub, theme)
                .id("metric-path")
                .tooltip(theme.tip(path)),
        )
        .child(field(
            if tab.is_plugin() {
                self.t("插件", "Plugin")
            } else {
                "Shell"
            },
            tab.shell_label.clone(),
            theme.accent,
            theme,
        ))
        .when_some(identity, |body, identity| {
            body.child(
                row()
                    .gap(px(4.))
                    .child(
                        field(
                            if native.is_some() {
                                "sessionId"
                            } else {
                                self.t("终端 ID", "Terminal ID")
                            },
                            identity.clone(),
                            theme.text,
                            theme,
                        )
                        .flex_1()
                        .id("metric-id")
                        .tooltip(theme.tip(identity.clone())),
                    )
                    .child(
                        theme
                            .icon_button("metric-copy", COPY)
                            .size(px(18.))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    identity.clone(),
                                ));
                            })),
                    ),
            )
        })
        .child(field(
            self.labels()[5],
            self.info_value(5),
            theme.text,
            theme,
        ))
        .child(
            row()
                .gap(px(6.))
                .child(tile(
                    self.t("消息与调用", "Messages + calls"),
                    counts.map_or_else(
                        || "—".into(),
                        |values| values.iter().sum::<u64>().to_string(),
                    ),
                    theme.accent,
                    theme,
                ))
                .child(tile(
                    self.t("终端时长", "Terminal age"),
                    duration,
                    theme.green,
                    theme,
                )),
        )
        .when_some(counts, |body, counts| {
            let total = counts.iter().sum::<u64>().max(1);
            body.child(row().h(px(6.)).rounded_full().overflow_hidden().children(
                counts.into_iter().enumerate().map(|(index, count)| {
                    gpui::div()
                        .h_full()
                        .bg(rgb(colors[index]))
                        .w(gpui::relative(count as f32 / total as f32))
                }),
            ))
            .child(row().justify_between().children(
                counts.into_iter().enumerate().map(|(index, count)| {
                    row().gap(px(4.)).child(dot(colors[index])).child(text(
                        format!("{} {count}", labels[index]),
                        10.5,
                        theme.sub,
                    ))
                }),
            ))
        })
        .when(
            self.agents.linked_source(tab.id).is_some() && native.is_none(),
            |body| {
                body.child(text(
                    self.t(
                        "用量来自手动关联的历史",
                        "Usage from manually linked history",
                    ),
                    11.,
                    theme.muted,
                ))
            },
        )
    }

    pub(super) fn tokens_card(&self, body: Div, theme: Theme, cx: &Context<Self>) -> Div {
        let Some(report) = self.linked_usage() else {
            let target = self.active().filter(|&id| {
                self.agents.linked_source(id).is_none() && self.agent_action_label(id).is_some()
            });
            return body
                .child(text(
                    self.t("暂无关联主会话的用量数据", "No linked usage data"),
                    12.,
                    theme.muted,
                ))
                .when_some(target, |body, id| {
                    body.child(
                        theme
                            .button("stats-link", self.t("关联主会话", "Link parent session"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.active() == Some(id) {
                                    ui.pick_agent_parent(id, cx);
                                }
                            })),
                    )
                });
        };
        let totals = report.totals();
        let total = totals.iter().sum();
        let colors = [theme.green, 0xe9bd4e, theme.blue, 0xc679bc];
        let labels = [
            self.t("输入", "Input"),
            self.t("输出", "Output"),
            self.t("缓存命中", "Cache read"),
            self.t("缓存写入", "Cache write"),
        ];
        let token_tile = |index: usize| {
            tile(
                labels[index],
                compact_tokens(totals[index]),
                colors[index],
                theme,
            )
        };
        let (cost, missing) = self.prefs.pricing.usage_cost(&report.rows);
        let estimate = cost.map_or_else(
            || self.t("未配置单价", "No prices").into(),
            |cost| format!("${cost}"),
        );
        body.child(
            row()
                .gap(px(8.))
                .child(ring(
                    totals.into_iter().zip(colors).collect(),
                    compact_tokens(total),
                    theme,
                ))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.))
                        .child(row().gap(px(5.)).child(token_tile(0)).child(token_tile(1)))
                        .child(row().gap(px(5.)).child(token_tile(2)).child(token_tile(3))),
                ),
        )
        .child(
            field(
                self.t("估算费用", "Estimated cost"),
                estimate,
                theme.green,
                theme,
            )
            .pt(px(7.))
            .border_t_1()
            .border_color(rgb(theme.line)),
        )
        .when(report.partial || missing > 0, |body| {
            body.child(text(
                self.t("部分记录或定价缺失", "Partial usage or prices"),
                11.,
                theme.muted,
            ))
        })
    }

    pub(super) fn resource_metrics(&self, body: Div, id: usize, theme: Theme) -> Div {
        let prefs = &self.preferences;
        let stats = prefs.stats;
        let machine = prefs.machine.as_ref();
        let labels = self.labels();
        let storage_labels = [
            self.t("已用", "Used"),
            self.t("可用", "Available"),
            self.t("总计", "Total"),
        ];
        let speed = |index: usize, color| {
            field(
                labels[11 + index],
                stats.rates[index].map_or_else(|| "—".into(), rate),
                color,
                theme,
            )
        };
        let series = |index: usize| {
            prefs
                .samples
                .iter()
                .map(|sample| sample.rates[index])
                .collect()
        };
        let processors = machine.and_then(|machine| machine.processors).map_or_else(
            || "—".into(),
            |(cores, threads)| {
                format!(
                    "{cores} {} / {threads} {}",
                    self.t("核", "cores"),
                    self.t("线程", "threads")
                )
            },
        );
        match id {
            0 => body
                .when_some(machine, |body, snapshot| {
                    body.child(field(
                        "IPv4",
                        snapshot.ip.clone().unwrap_or_else(|| "—".into()),
                        theme.text,
                        theme,
                    ))
                    .child(field(
                        self.t("操作系统", "OS"),
                        snapshot.os.clone(),
                        theme.text,
                        theme,
                    ))
                    .child(field("CPU", processors, theme.text, theme))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(tile(
                                self.t("主机", "Host"),
                                snapshot.host.clone(),
                                theme.accent,
                                theme,
                            ))
                            .child(tile(
                                self.t("运行时间", "Uptime"),
                                format!(
                                    "{}d {}h {}m",
                                    snapshot.uptime / 86400,
                                    snapshot.uptime / 3600 % 24,
                                    snapshot.uptime / 60 % 60
                                ),
                                theme.green,
                                theme,
                            )),
                    )
                })
                .when(machine.is_none(), |body| {
                    body.child(text(
                        self.t("等待本机采样", "Waiting for local sample"),
                        12.,
                        theme.muted,
                    ))
                }),
            1 => body.child(plot(
                vec![(
                    prefs.samples.iter().map(|sample| sample.cpu).collect(),
                    theme.green,
                )],
                100,
                theme,
            )),
            2 => body
                .when_some(stats.physical, |body, (used, total)| {
                    body.child(storage(used, total, theme.red, theme, storage_labels))
                })
                .child(field(labels[8], self.info_value(8), theme.text, theme)),
            3 => body
                .child(plot(
                    vec![(series(0), theme.green), (series(1), theme.blue)],
                    1,
                    theme,
                ))
                .child(speed(0, theme.green))
                .child(speed(1, theme.blue)),
            4 => body
                .when_some(
                    machine.and_then(|machine| machine.disk.as_ref()),
                    |body, (drive, used, total)| {
                        body.child(field(
                            self.t("系统盘", "System drive"),
                            drive.clone(),
                            theme.text,
                            theme,
                        ))
                        .child(storage(
                            *used,
                            *total,
                            mix(theme.panel, 0xffcf49, 90),
                            theme,
                            storage_labels,
                        ))
                    },
                )
                .child(speed(2, theme.sub))
                .child(speed(3, theme.sub)),
            _ => body,
        }
    }
}
