use super::{charts::*, *};
use crate::model::Tool;
use crate::settings::{mix, status_bar::rate};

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

/// 标题栏操作统一图标尺寸和颜色，点击区域仍为 20px。
const HEADER_ICON: f32 = 12.;

pub(super) fn header_button(
    id: impl Into<gpui::ElementId>,
    glyph: impl IntoElement,
    theme: Theme,
) -> gpui::Stateful<Div> {
    row()
        .id(id)
        .size(px(20.))
        .flex_none()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(theme.hover)))
        .active(move |style| style.bg(rgb(theme.pressed)))
        .child(glyph)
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
        let standalone = !self.prefs.appearance.sidebar.merged;
        let sampled = self.preferences.sampled_at.as_ref();
        let freshness = match sampled {
            Some((at, _)) if at.elapsed().as_secs() < 60 => self.t("刚刚", "Just now"),
            Some((_, time)) => time.as_str(),
            None => "—",
        };
        let live = !stats || tab.is_some_and(|tab| tab.live());
        let indicator = if live { theme.green } else { theme.muted };
        let header = row()
            .flex_none()
            .h(px(36.))
            .px(px(8.))
            .gap(px(if stats { 3. } else { 6. }))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(sheen(theme.raised, theme.bg))
            .child(
                row()
                    .size(px(24.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(mix(theme.bg, theme.accent, 35)))
                    .bg(rgb(mix(theme.bg, theme.accent, 6)))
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
                text(freshness, 10., theme.muted)
                    .id("stats-time")
                    .flex_1()
                    .text_right()
                    .min_w_0()
                    .truncate()
                    .when_some(sampled, |el, (_, time)| el.tooltip(theme.tip(time.clone()))),
            )
            .when(stats, |header| {
                header.child(
                    header_button("stats-usage", icon("Coins", HEADER_ICON, theme.sub), theme)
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
            header
                .child(
                    header_button(
                        "stats-refresh",
                        icon(REFRESH, HEADER_ICON, theme.sub),
                        theme,
                    )
                    .tooltip(theme.tip(self.t("刷新采样", "Refresh samples")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if stats {
                            ui.refresh_linked_estimate();
                        }
                        ui.refresh_stats();
                        cx.notify();
                    })),
                )
                .when(standalone, |header| {
                    header.child(
                        header_button(
                            ("close-dock", Panel::Stats as usize),
                            icon(CROSS, HEADER_ICON, theme.sub),
                            theme,
                        )
                        .tooltip(theme.tip(self.t("关闭", "Close")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.toggle_panel(Panel::Stats, cx))),
                    )
                }),
        )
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
                PlotStyle::Resource,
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
                    PlotStyle::Resource,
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
