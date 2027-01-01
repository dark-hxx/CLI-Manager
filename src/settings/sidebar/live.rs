use super::*;
use crate::pricing::Pricing;
use crate::session_history::DailyReport;
use crate::settings::{
    mix,
    status_bar::{ProjectUsage, compact_tokens},
};

fn context_gauge(used: u64, limit: u64, theme: Theme) -> Option<(f32, u32)> {
    if limit == 0 {
        return None;
    }
    let fraction = used.min(limit) as f32 / limit as f32;
    let color = if fraction >= 0.8 {
        theme.red
    } else if fraction >= 0.5 {
        if theme.light_surface() {
            0x915b00
        } else {
            0xffc041
        }
    } else {
        theme.green
    };
    Some((fraction, color))
}

#[test]
fn context_meter_and_badge_share_thresholds_and_ignore_unknown_limits() {
    let theme = Theme::new(false);
    assert_eq!(context_gauge(1, 0, theme), None);
    assert_eq!(context_gauge(49, 100, theme), Some((0.49, theme.green)));
    assert_eq!(context_gauge(50, 100, theme), Some((0.5, 0xffc041)));
    let mut light = Theme::new(true);
    light.classic = true;
    assert_eq!(context_gauge(79, 100, light), Some((0.79, 0x915b00)));
    assert_eq!(context_gauge(80, 100, theme), Some((0.8, theme.red)));
    assert_eq!(context_gauge(110, 100, theme), Some((1., theme.red)));
}

impl Workspace {
    fn session_metrics(&self, body: Div, theme: Theme, cx: &Context<Self>) -> Div {
        let Some(tab) = self.active().and_then(|id| self.tab(id)) else {
            return body.child(text(
                self.t("暂无活动终端", "No active terminal"),
                12.,
                theme.muted,
            ));
        };
        let project = self.prefs.project(tab.project);
        let session = tab.session();
        let remote = tab.remote.as_ref();
        let project_label = if let Some(meta) = remote {
            format!("{} · {}", meta.host_label, meta.project_name)
        } else {
            project.map_or("—", |p| &p.name).into()
        };
        let path = if let Some(meta) = remote {
            meta.display_path.clone()
        } else {
            session
                .map(|session| &session.cwd)
                .or_else(|| project.map(|project| &project.path))
                .map(|path| path.display().to_string())
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| "—".into())
        };
        let identity = self.agents.live_parent(tab.id);
        let duration = session
            .filter(|s| identity.is_some() && !s.done())
            .map_or_else(
                || "—".into(),
                |s| {
                    let secs = s.started.elapsed().as_secs();
                    if secs >= 3600 {
                        format!("{}h {}m", secs / 3600, secs / 60 % 60)
                    } else {
                        format!("{}m {}s", secs / 60, secs % 60)
                    }
                },
            );
        let branch = if let Some(meta) = remote {
            meta.git_branch.clone().unwrap_or_else(|| "—".into())
        } else {
            self.info_value(5)
        };
        let remote_conn = remote.and_then(|_| session.and_then(|s| s.remote_conn_state()));
        let remote_role = remote.and_then(|_| session.and_then(|s| s.remote_role()));
        let tab_id = tab.id;
        let counts = self.linked_report().map_or([0; 3], |r| r.activity);
        let total = counts.iter().sum::<u64>();
        let first = counts.iter().position(|n| *n > 0);
        let last = counts.iter().rposition(|n| *n > 0);
        let colors = [theme.green, theme.blue, yellow(theme)];
        let labels = [
            self.t("用户", "User"),
            self.t("助手", "Assistant"),
            self.t("工具", "Tool"),
        ];
        let field = |symbol, label, value: String, color| {
            row()
                .gap(px(4.))
                .h(px(20.))
                .child(icon(symbol, 10., theme.muted))
                .child(pair(label, value, color, theme).flex_1())
        };
        let short_path = path.replace('\\', "/");
        let tail = short_path.rsplitn(4, '/').collect::<Vec<_>>();
        let display = if tail.len() == 4 {
            format!("…/{}/{}/{}", tail[2], tail[1], tail[0])
        } else {
            path.clone()
        };
        let conn_row = remote_conn.map(|conn| {
            let (label_txt, color) = match conn {
                crate::plugins::remote_terminal::RemoteConnState::Connected => {
                    (self.t("已连接", "Connected"), theme.green)
                }
                crate::plugins::remote_terminal::RemoteConnState::Reconnecting => {
                    (self.t("重连中…", "Reconnecting…"), yellow(theme))
                }
                crate::plugins::remote_terminal::RemoteConnState::Disconnected => {
                    (self.t("已断开", "Disconnected"), theme.red)
                }
            };
            let role_txt = match remote_role {
                Some(crate::plugins::remote_terminal::RemoteControlRole::Writer) => {
                    self.t("可写入", "Writer")
                }
                Some(crate::plugins::remote_terminal::RemoteControlRole::Reader) => {
                    self.t("只读", "Reader")
                }
                None => "—",
            };
            let mut r = row().gap(px(6.)).h(px(22.)).items_center().child(
                pair(
                    self.t("远端状态", "Remote"),
                    format!("{label_txt} · {role_txt}"),
                    color,
                    theme,
                )
                .flex_1(),
            );
            if remote_role == Some(crate::plugins::remote_terminal::RemoteControlRole::Reader) {
                r = r.child(
                    gpui::div()
                        .id("metric-take-control")
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(theme.raised))
                        .text_size(gpui::rems(10. / 16.))
                        .text_color(rgb(theme.accent))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(theme.hover)))
                        .child(self.t("接管控制权", "Take Control"))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(tab) = ui.tab(tab_id)
                                && let Some(sess) = tab.session()
                            {
                                sess.take_remote_control();
                                cx.notify();
                            }
                        })),
                );
            }
            r
        });
        body.child(
            col()
                .child(field(
                    "StatProject",
                    self.t("项目", "Project"),
                    project_label,
                    theme.text,
                ))
                .child(
                    field("FolderOpen", self.t("路径", "Path"), display, theme.muted)
                        .id("metric-path")
                        .tooltip(theme.tip(path)),
                )
                .child(field(
                    "TerminalSquare",
                    if tab.is_plugin() {
                        self.t("插件", "Plugin")
                    } else {
                        "Shell"
                    },
                    tab.shell_label.clone(),
                    theme.accent,
                ))
                .child(
                    field(
                        "Copy",
                        "sessionId",
                        identity.clone().unwrap_or_else(|| "—".into()),
                        theme.text,
                    )
                    .id("metric-copy")
                    .when_some(identity, |el, id| {
                        el.cursor_pointer()
                            .tooltip(theme.tip(id.clone()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.clone()))
                            }))
                    }),
                )
                .child(field(
                    "GitBranch",
                    self.t("分支", "Branch"),
                    branch,
                    magenta(theme),
                ))
                .when_some(conn_row, |el, r| el.child(r)),
        )
        .child(
            row()
                .gap(px(6.))
                .child(chip(
                    self.t("消息数", "Messages"),
                    total.to_string(),
                    theme.accent,
                    theme.text,
                    theme,
                ))
                .child(chip(
                    self.t("会话时长", "Duration"),
                    duration,
                    theme.green,
                    theme.text,
                    theme,
                )),
        )
        .child(
            // `overflow_hidden` 只按矩形裁剪，首尾两段须自带圆角。
            track(theme).children(counts.into_iter().enumerate().map(|(i, count)| {
                gpui::div()
                    .h_full()
                    .bg(rgb(colors[i]))
                    .w(gpui::relative(count as f32 / total.max(1) as f32))
                    .when(Some(i) == first, |el| el.min_w(px(6.)).rounded_l(px(3.)))
                    .when(Some(i) == last, |el| el.min_w(px(6.)).rounded_r(px(3.)))
            })),
        )
        .child(
            row()
                .gap(px(10.))
                .flex_wrap()
                .children(counts.into_iter().enumerate().map(|(i, count)| {
                    row()
                        .gap(px(4.))
                        .child(dot(colors[i]).size(px(6.)))
                        .child(text(format!("{} {count}", labels[i]), 10., theme.muted))
                })),
        )
        .when(
            self.agents.linked_source(tab.id).is_some()
                && self.agents.live_source(tab.id).is_none(),
            |el| {
                el.child(text(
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

    pub(super) fn live_card(&self, id: usize, p: Theme, cx: &Context<Self>) -> Div {
        let report = self.linked_report();
        // 前台是远程标签时只用对方的统计，不能拿本机项目的数字顶替。
        let (today, note) = match id {
            2 => self
                .remote_project_usage()
                .unwrap_or_else(|| (self.project_usage(), None)),
            _ => (None, None),
        };
        let tokens = || report.map_or([0; 4], DailyReport::totals);
        let context = report
            .and_then(|r| r.context)
            .and_then(|(n, m)| context_gauge(n, m?, p));
        let (symbol, tint, badge, ink) = match id {
            0 => ("StatProject", p.accent, self.info_value(0), p.accent),
            1 => (
                "Coins",
                yellow(p),
                compact_tokens(tokens().iter().sum()),
                p.green,
            ),
            2 => (
                "StatCalendar",
                p.green,
                today.as_ref().map_or_else(
                    || "—".into(),
                    |v| {
                        format!(
                            "{} {}",
                            v.sessions,
                            self.t(
                                "会话",
                                if v.sessions == 1 {
                                    "session"
                                } else {
                                    "sessions"
                                }
                            )
                        )
                    },
                ),
                p.green,
            ),
            3 => (
                "Activity",
                p.accent,
                report.filter(|r| !r.trend.is_empty()).map_or_else(
                    || "—".into(),
                    |r| format!("{} {}", r.trend.len(), self.t("条", "samples")),
                ),
                p.accent,
            ),
            4 => (
                "Cpu",
                magenta(p),
                context.map_or_else(|| "—".into(), |(f, _)| format!("{:.1}%", 100. * f)),
                context.map_or(p.muted, |(_, color)| color),
            ),
            8 => (
                "Layers",
                p.blue,
                self.composition_total()
                    .map_or_else(|| "—".into(), compact_tokens),
                p.blue,
            ),
            _ => (
                "StatTools",
                p.blue,
                format!(
                    "{} {}",
                    report.map_or(0, |r| r.activity[2]),
                    self.t("次", "calls")
                ),
                p.blue,
            ),
        };
        let tool = self.active().and_then(|id| self.tab(id)).map(|t| t.tool);
        let pill = row()
            .gap(px(5.))
            .px(px(8.))
            .h(px(22.))
            .min_w_0()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(mix(p.panel, ink, 36)))
            .bg(rgb(mix(p.panel, ink, 9)))
            .when(id == 0 && tool == Some(crate::model::Tool::Codex), |el| {
                el.child(icon("brand/OpenAI/Mono", 10., ink))
            })
            .child(
                text(badge, 10., ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            );
        let link = self.active().filter(|&tab| {
            id == 1
                && report.is_none()
                && self.agents.linked_source(tab).is_none()
                && self.agent_action_label(tab).is_some()
        });
        let body = p
            .panel_card(false)
            .rounded(px(12.))
            .p(px(12.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        row()
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(rgb(mix(p.panel, tint, 10)))
                            .child(icon(symbol, 13., tint)),
                    )
                    .child(
                        text(self.side_title(Group::Stats, id), 12., p.text)
                            .font_weight(FontWeight::BOLD)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when_some(link, |header, tab| {
                        header.child(
                            p.icon_button("stats-link", "Link2")
                                .size(px(22.))
                                .tooltip(p.tip(self.t("关联主会话", "Link parent session")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if ui.active() == Some(tab) {
                                        ui.pick_agent_parent(tab, cx);
                                    }
                                })),
                        )
                    })
                    .child(pill),
            );
        match id {
            0 => self.session_metrics(body, p, cx),
            1 => self.tokens_card(body, p),
            2 => self.project_card(body, today, note, p),
            3 => {
                let trend = report.map_or(&[][..], |r| r.trend.as_slice());
                let peak = trend.iter().copied().max().unwrap_or(0);
                let chart = if trend.is_empty() {
                    row()
                        .h(px(40.))
                        .justify_center()
                        .rounded(px(6.))
                        .bg(rgb(mix(p.panel, p.text, 3)))
                        .child(text(self.t("暂无趋势数据", "No trend data"), 10., p.muted))
                } else {
                    charts::plot(
                        vec![(trend.iter().copied().map(Some).collect(), p.blue)],
                        1,
                        p,
                        charts::PlotStyle::Trend,
                    )
                };
                let label = if tool == Some(crate::model::Tool::Codex) && !trend.is_empty() {
                    self.t("每次请求 Token 增量", "Tokens per request")
                } else {
                    self.t("每条消息 输入+输出", "Input + output per message")
                };
                body.child(chart).child(
                    row()
                        .gap(px(4.))
                        .child(text(label, 10., p.muted).min_w_0().flex_1().truncate())
                        .child(
                            text(
                                format!("{} {}", self.t("峰值", "Peak"), compact_tokens(peak)),
                                10.,
                                p.muted,
                            )
                            .flex_none(),
                        ),
                )
            }
            4 => {
                let window = report.and_then(|r| r.context);
                let value = |n: Option<u64>| n.map_or_else(|| "—".into(), compact_tokens);
                let provider = self.info_value(1);
                body.child(
                    col()
                        .child(pair(
                            self.t("模型", "Model"),
                            report
                                .map(|r| r.active_model.clone())
                                .filter(|m| !m.is_empty())
                                .unwrap_or_else(|| "—".into()),
                            magenta(p),
                            p,
                        ))
                        .child(pair(
                            self.t("思考强度", "Effort"),
                            report
                                .and_then(|r| r.effort.clone())
                                .unwrap_or_else(|| "—".into()),
                            p.muted,
                            p,
                        ))
                        .child(pair(
                            self.t("当前上下文", "Context used"),
                            value(window.map(|v| v.0)),
                            p.text,
                            p,
                        ))
                        .child(pair(
                            self.t("上下文上限", "Context limit"),
                            value(window.and_then(|v| v.1)),
                            p.muted,
                            p,
                        ))
                        .child(pair(
                            self.t("剩余空间", "Remaining"),
                            value(window.and_then(|(n, m)| Some(m?.saturating_sub(n)))),
                            ink,
                            p,
                        ))
                        .when(provider != "—", |el| {
                            el.child(pair(self.labels()[1], provider, p.text, p))
                        }),
                )
                .child(track(p).when_some(context, |el, (fraction, color)| {
                    el.child(
                        gpui::div()
                            .h_full()
                            .w(gpui::relative(fraction))
                            .when(fraction > 0., |el| el.min_w(px(6.)))
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                }))
            }
            8 => self.composition_card(body, p, cx),
            _ => self.tools_card(body, report, p),
        }
    }

    fn token_labels(&self) -> [&'static str; 4] {
        [
            self.t("输入", "Input"),
            self.t("输出", "Output"),
            self.t("缓存命中", "Cache read"),
            self.t("缓存写入", "Cache write"),
        ]
    }

    /// `note` 是远程项目的说明，优先于本机的提示。
    fn project_card(
        &self,
        body: Div,
        usage: Option<ProjectUsage>,
        note: Option<String>,
        p: Theme,
    ) -> Div {
        let colors = [p.green, yellow(p), p.blue, magenta(p)];
        let labels = self.token_labels();
        let amount = |index: Option<usize>| {
            usage.as_ref().map_or_else(
                || "—".into(),
                |data| {
                    compact_tokens(index.map_or_else(
                        || data.tokens.into_iter().fold(0u64, u64::saturating_add),
                        |i| data.tokens[i],
                    ))
                },
            )
        };
        let cost = usage
            .as_ref()
            .map_or_else(|| "—".into(), |data| data.cost.clone());
        let item = |i: usize| chip(labels[i], amount(Some(i)), colors[i], p.text, p);
        let grid = col()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(6.))
                    .child(chip("Token", amount(None), yellow(p), yellow(p), p))
                    .child(chip(self.t("费用", "Cost"), cost, p.green, p.green, p)),
            )
            .child(row().gap(px(6.)).child(item(0)).child(item(1)))
            .child(row().gap(px(6.)).child(item(2)).child(item(3)));
        let tip = match &usage {
            None => Some(self.t(
                "所选历史中暂无当前目录的今日记录",
                "No usage for this directory today in selected sources",
            )),
            Some(data) if data.partial => Some(self.t(
                "统计不完整：部分记录未读取或模型缺价",
                "Partial: some records were not read or models are unpriced",
            )),
            Some(_) => None,
        };
        // 远程项目读不到的原因直接写出来，只放悬停提示里看不到。
        let remote = note.clone();
        let tip = note.or_else(|| tip.map(Into::into));
        body.child(
            grid.id("today-project")
                .when_some(tip, |el, tip| el.tooltip(p.tip(tip))),
        )
        .when_some(remote, |el, why| {
            el.child(text(why, 11., p.muted).w_full().whitespace_normal())
        })
    }

    fn tokens_card(&self, body: Div, p: Theme) -> Div {
        let report = self.linked_usage();
        let totals = report.map_or([0; 4], DailyReport::totals);
        let total = totals.iter().sum();
        let colors = [p.green, yellow(p), p.blue, magenta(p)];
        let labels = self.token_labels();
        let rate = cache_rate(totals);
        let item = |i: usize| {
            let value = compact_tokens(totals[i]);
            if i == 2 {
                chip_content(labels[i], colors[i], p).child(
                    row()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            text(value, 12., p.text)
                                .font_weight(FontWeight::BOLD)
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            text(format!("/{rate}%"), 9., p.muted)
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
            } else {
                chip(labels[i], value, colors[i], p.text, p)
            }
        };
        let cost = report.and_then(|r| self.prefs.pricing.usage_cost(&r.rows).0);
        let estimate = if total == 0 {
            Pricing::format_usd_e14(0)
        } else {
            cost.map_or_else(
                || self.t("未配置单价", "No prices").into(),
                Pricing::format_usd_e14,
            )
        };
        body.child(
            row()
                .gap(px(12.))
                .child(charts::ring(
                    totals.into_iter().zip(colors).collect(),
                    compact_tokens(total),
                    p,
                ))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(row().gap(px(6.)).child(item(0)).child(item(1)))
                        .child(row().gap(px(6.)).child(item(2)).child(item(3))),
                ),
        )
        .child(
            row()
                .pt(px(8.))
                .border_t_1()
                .border_color(rgb(p.line))
                .gap(px(5.))
                .child(
                    text(self.t("估算费用", "Estimated cost"), 11., p.muted)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    text(estimate, 14., p.green)
                        .font_weight(FontWeight::BOLD)
                        .truncate(),
                ),
        )
    }
}

pub(super) fn yellow(theme: Theme) -> u32 {
    if theme.light_surface() {
        0x915b00
    } else {
        0xe7c54e
    }
}
pub(super) fn magenta(theme: Theme) -> u32 {
    if theme.light_surface() {
        0x984581
    } else {
        0xcb80bb
    }
}
pub(super) fn track(p: Theme) -> Div {
    row()
        .h(px(6.))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(mix(p.panel, p.text, 8)))
}

fn pair(label: &str, value: String, color: u32, p: Theme) -> Div {
    row()
        .h(px(20.))
        .min_w_0()
        .gap(px(5.))
        .child(
            text(label, 11., p.muted)
                .max_w(gpui::relative(0.5))
                .truncate(),
        )
        .child(
            text(value, 11., color)
                .min_w_0()
                .flex_1()
                .text_right()
                .truncate(),
        )
}

fn chip_content(label: &str, color: u32, p: Theme) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .h(px(50.))
        .px(px(8.))
        .justify_center()
        .gap(px(3.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(mix(p.panel, p.text, 3)))
        .child(
            row()
                .gap(px(5.))
                .child(dot(color).size(px(6.)))
                .child(text(label, 10., p.muted).min_w_0().truncate()),
        )
}

fn chip(label: &str, value: String, color: u32, ink: u32, p: Theme) -> Div {
    chip_content(label, color, p).child(
        text(value, 12., ink)
            .font_weight(FontWeight::BOLD)
            .truncate(),
    )
}

fn cache_rate([input, _, read, write]: [u64; 4]) -> u64 {
    let total = input as u128 + read as u128 + write as u128;
    if total == 0 {
        0
    } else {
        ((100 * read as u128 + total / 2) / total) as u64
    }
}

#[test]
fn cache_read_share_excludes_output_and_rounds_to_percent() {
    assert_eq!(cache_rate([0; 4]), 0);
    assert_eq!(cache_rate([10, 123, 20, 0]), 67);
    assert_eq!(cache_rate([10, 0, 20, 10]), 50);
    assert_eq!(cache_rate([u64::MAX; 4]), 33);
}
