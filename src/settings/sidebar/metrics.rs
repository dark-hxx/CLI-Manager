use super::{charts::*, *};
use crate::model::Tool;
use crate::settings::app_memory::bytes;
mod details;
use crate::settings::{mix, status_bar::rate};

fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = seconds / 3_600 % 24;
    let minutes = seconds / 60 % 60;
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {minutes}m"),
        (_, 0) => format!("{days}d {minutes}m"),
        _ => format!("{days}d {hours}h {minutes}m"),
    }
}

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
    /// 不含操作按钮，面板与统计长图共用。
    pub(super) fn metrics_header(&self, view: SideView, theme: Theme) -> Div {
        let stats = view == SideView::Stats;
        let tab = self.active().and_then(|id| self.tab(id));
        // 手动关联的历史只提供用量，不能把它的来源当成正在运行的 CLI。
        let cli = tab
            .filter(|_| stats)
            .map(|tab| self.agents.live_source(tab.id).map_or(tab.tool, |s| s.tool))
            .filter(|tool| Tool::CLIS.contains(tool));
        let sampled = self.preferences.sampled_at.as_ref();
        let freshness = match sampled {
            Some((_, time)) if !stats => time.as_str(),
            Some((at, _)) if at.elapsed().as_secs() < 60 => self.t("刚刚", "Just now"),
            Some((_, time)) => time.as_str(),
            None => "—",
        };
        let live = !stats || tab.is_some_and(|tab| tab.live());
        let indicator = if live { theme.green } else { theme.muted };
        row()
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
                        self.t("实时统计", "Live stats")
                    } else {
                        self.t("系统资源 · 本机", "Local resources")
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
    }

    pub(super) fn with_metrics_header(&self, body: Div, theme: Theme, cx: &Context<Self>) -> Div {
        let view = self.preferences.side_view;
        let stats = view == SideView::Stats;
        let standalone = !self.prefs.appearance.sidebar.merged;
        let header = self.metrics_header(view, theme).when(stats, |header| {
            header.child(
                header_button("stats-usage", icon("Coins", HEADER_ICON, theme.sub), theme)
                    .tooltip(theme.tip(self.t("查看会话用量与费用", "Session usage and costs")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.open_session_usage(ui.project_id(), cx);
                    })),
            )
        });
        #[cfg(windows)]
        let (body, header) = if stats {
            self.with_stats_screenshot(body, header, theme, cx)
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

    pub(super) fn resource_metrics(
        &self,
        body: Div,
        id: usize,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Div {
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
                    body.child(
                        field(
                            "IPv4",
                            snapshot.ip.clone().unwrap_or_else(|| "—".into()),
                            theme.accent,
                            theme,
                        )
                        .id("resource-ip")
                        .when_some(snapshot.ip.clone(), |el, ip| {
                            el.cursor_pointer()
                                .hover(|e| e.bg(rgb(theme.hover)))
                                .tooltip(theme.tip(self.t("复制 IP 地址", "Copy IP address")))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        ip.clone(),
                                    ))
                                })
                        }),
                    )
                    .child(field(
                        self.t("操作系统", "OS"),
                        snapshot.os.clone(),
                        theme.text,
                        theme,
                    ))
                    .child(field("CPU", processors, theme.text, theme))
                    .child(
                        field(
                            self.t("主机", "Host"),
                            snapshot.host.clone(),
                            theme.text,
                            theme,
                        )
                        .id("resource-host")
                        .tooltip(theme.tip(snapshot.host.clone())),
                    )
                    .child(field(
                        self.t("运行时间", "Uptime"),
                        format_uptime(snapshot.uptime),
                        theme.green,
                        theme,
                    ))
                })
                .when(machine.is_none(), |body| {
                    body.child(text(
                        self.t("等待本机采样", "Waiting for local sample"),
                        12.,
                        theme.muted,
                    ))
                }),
            1 => body
                .child(plot(
                    vec![(
                        prefs.samples.iter().map(|sample| sample.cpu).collect(),
                        theme.green,
                    )],
                    100,
                    theme,
                    PlotStyle::Resource,
                ))
                .when_some(machine, |body, m| {
                    self.thread_details(body, &m.threads, theme, cx)
                }),
            2 => body
                .when_some(stats.physical, |body, (used, total)| {
                    body.when_some(machine, |body, m| {
                        let yellow = mix(
                            0xffbf32,
                            theme.text,
                            if theme.light_surface() { 45 } else { 15 },
                        );
                        let rows = [
                            (self.t("已用", "Used"), Some(used), theme.red),
                            (self.t("缓存", "Cache"), m.cache, yellow),
                            (self.t("空闲", "Free"), Some(m.free), theme.green),
                            (self.t("可用", "Available"), Some(m.available), theme.muted),
                        ];
                        body.child(
                            row()
                                .gap(px(10.))
                                .child(ring(
                                    // Available includes free pages. Draw only the unassigned remainder.
                                    memory_segments(
                                        used,
                                        total,
                                        m.free,
                                        m.cache.unwrap_or(0),
                                        yellow,
                                        theme,
                                    ),
                                    format!("{}%", stats.memory.unwrap_or_default()),
                                    theme,
                                ))
                                .child(col().flex_1().min_w_0().gap(px(4.)).children(rows.map(
                                    |(label, value, color)| {
                                        field(
                                            label,
                                            value.map(bytes).unwrap_or_else(|| "—".into()),
                                            color,
                                            theme,
                                        )
                                    },
                                ))),
                        )
                        .child(field(
                            storage_labels[2],
                            capacity(total),
                            theme.text,
                            theme,
                        ))
                    })
                })
                .child(field(labels[8], self.info_value(8), theme.text, theme)),
            3 => body
                .child(plot(
                    vec![(series(0), theme.green), (series(1), theme.blue)],
                    1,
                    theme,
                    PlotStyle::Resource,
                ))
                .child(field(
                    self.t("实时速率", "Current rate"),
                    self.t("今日累计", "Today").into(),
                    theme.muted,
                    theme,
                ))
                .children(
                    [theme.green, theme.blue]
                        .into_iter()
                        .enumerate()
                        .map(|(i, color)| {
                            row().gap(px(6.)).child(speed(i, color).flex_1()).child(
                                text(
                                    machine
                                        .map(|m| bytes(m.today[i]))
                                        .unwrap_or_else(|| "—".into()),
                                    11.,
                                    theme.text,
                                )
                                .w(px(62.))
                                .text_right(),
                            )
                        }),
                ),
            4 => body
                .when_some(
                    machine.and_then(|machine| machine.disk.as_ref()),
                    |body, (drive, used, total)| {
                        body.child(field(
                            self.t("文件系统", "File system"),
                            if drive.is_empty() {
                                "—".into()
                            } else {
                                drive.clone()
                            },
                            theme.text,
                            theme,
                        ))
                        .child(storage(
                            *used,
                            *total,
                            match *used as f64 / *total as f64 {
                                n if n >= 0.94 => theme.red,
                                n if n >= 0.86 => mix(theme.panel, 0xffcf49, 90),
                                _ => theme.accent,
                            },
                            theme,
                            storage_labels,
                        ))
                    },
                )
                .when(machine.is_some_and(|m| m.disk.is_none()), |el| {
                    el.child(text(
                        self.t("磁盘信息不可用", "Disk data unavailable"),
                        11.,
                        theme.muted,
                    ))
                })
                .child(speed(2, theme.sub))
                .child(speed(3, theme.sub)),
            5 => self.gpu_details(body, theme),
            6 => self.process_details(body, theme),
            _ => body,
        }
    }
}

fn memory_segments(
    used: u64,
    total: u64,
    free: u64,
    cache: u64,
    yellow: u32,
    p: Theme,
) -> Vec<(u64, u32)> {
    let remaining = total.saturating_sub(used);
    let free = free.min(remaining);
    let cache = cache.min(remaining - free);
    vec![
        (used, p.red),
        (cache, yellow),
        (free, p.green),
        (remaining - free - cache, p.muted),
    ]
}

#[test]
fn uptime_omits_zero_days_and_hours() {
    assert_eq!(format_uptime(59), "0m");
    assert_eq!(format_uptime(33 * 60), "33m");
    assert_eq!(format_uptime(3_600), "1h 0m");
    assert_eq!(format_uptime(20 * 3_600 + 33 * 60), "20h 33m");
    assert_eq!(format_uptime(86_400), "1d 0m");
    assert_eq!(format_uptime(90_060), "1d 1h 1m");
}

#[test]
fn memory_chart_never_counts_available_pages_twice() {
    for (free, cache) in [(12, 9), (48, 50), (0, 0)] {
        let parts = memory_segments(42, 100, free, cache, 0, Theme::new(false));
        assert_eq!(parts.iter().map(|(amount, _)| amount).sum::<u64>(), 100);
        assert_eq!(parts[0].0, 42);
    }
}
