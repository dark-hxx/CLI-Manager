//! The workbench has one status strip, independent of the selected project and dock.
use super::palettes::{mix, ratio};
use crate::model::Tool;
use crate::{
    pricing::Pricing,
    session_history::{DailyReport, Sources, add_usage, today_tokens},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{Div, Window, prelude::*, px, rgb, rgba};
use std::time::{Duration, Instant};

pub(super) const BOLT: &str = "Zap";
pub(super) const CPU: &str = "Cpu";
pub(super) const RAM: &str = "MemoryStick";
pub(super) const APP: &str = "AppWindow";
pub(super) const RATES: [&str; 4] = ["ArrowUp", "ArrowDown", "Download", "Upload"];

pub(super) struct Daily {
    sources: Sources,
    day: jiff::civil::Date,
    checked: Instant,
    counts: Option<DailyReport>,
    stale: bool,
}

impl Daily {
    fn refreshed(
        previous: Option<Self>,
        sources: Sources,
        day: jiff::civil::Date,
        counts: Option<DailyReport>,
    ) -> Self {
        if counts.is_none()
            && let Some(mut last) = previous
            && last.day == day
            && last.sources == sources
            && let Some(report) = last.counts.as_mut()
        {
            report.partial = true;
            last.stale = true;
            last.checked = Instant::now();
            return last;
        }
        Self {
            sources,
            day,
            counts,
            checked: Instant::now(),
            stale: false,
        }
    }
}

pub(crate) struct ProjectUsage {
    pub sessions: usize,
    pub tokens: [u64; 4],
    pub cost: String,
    pub partial: bool,
}

pub(crate) fn compact_tokens(n: u64) -> String {
    for (unit, label) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if n >= unit {
            return format!("{:.1}{label}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}

pub(super) fn rate(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B/s");
    }
    for (unit, label) in [(1 << 30, "GB"), (1 << 20, "MB"), (1024, "KB")] {
        if n >= unit {
            let v = n as f64 / unit as f64;
            return if v < 10. {
                format!("{v:.1} {label}/s")
            } else {
                format!("{v:.0} {label}/s")
            };
        }
    }
    unreachable!()
}

pub(super) fn resource(id: usize) -> bool {
    matches!(id, 6..=8 | 11..=14 | 22 | 23)
}

const HEIGHT: f32 = 28.;

#[derive(Clone, Copy)]
pub(super) struct BarColors {
    pub(super) foreground: u32,
    pub(super) value: u32,
    pub(super) icon: u32,
    accent: u32,
    pub(super) success: u32,
    pub(super) warning: u32,
    danger: u32,
}

impl BarColors {
    pub(super) fn new(background: u32, foreground: u32) -> Self {
        // 原版按终端背景的相对亮度 > 0.55 选择提示色，等价于对黑色的对比度 > 12。
        let (accent, success, warning, danger) = if ratio(background, 0) > 12. {
            (0x0891b2, 0x15803d, 0xb45309, 0xdc2626)
        } else {
            (0x5ac8e0, 0x3dd68c, 0xe5c453, 0xf25e5e)
        };
        Self {
            foreground,
            value: mix(background, foreground, 80),
            icon: mix(background, foreground, 46),
            accent,
            success,
            warning,
            danger,
        }
    }

    pub(super) fn pressure(self, percent: u64) -> Option<u32> {
        match percent {
            95.. => Some(self.danger),
            85.. => Some(self.warning),
            _ => None,
        }
    }
}

impl Workspace {
    pub(crate) fn bar_height(&self) -> f32 {
        if self.page == Page::Desk
            && self.prefs.appearance.info_enabled
            && (self.prefs.appearance.info_items().next().is_some()
                || self
                    .plugins
                    .items
                    .iter()
                    .any(|item| item.has_shortcuts("statusBar")))
        {
            HEIGHT
        } else {
            0.
        }
    }

    fn wants_daily(&self) -> bool {
        (self.page == Page::Desk
            && self.is_stats_open()
            && self.preferences.side_view == super::SideView::Stats
            && self.prefs.appearance.sidebar.shows_today())
            || self.chat_footer_needs_daily()
            || self.bar_height() > 0.
                && self
                    .prefs
                    .appearance
                    .info_items()
                    .any(|id| matches!(id, 15..=18))
    }

    // 每次绘制时调用。刚需要当日用量时立即汇总，不等下一次轮询。
    pub(crate) fn wake_daily_usage(&mut self) {
        let wanted = self.wants_daily();
        if wanted
            && !self.preferences.daily_wanted
            && let Some(sender) = &self.preferences.daily_refresh
        {
            let _ = sender.try_send(());
        }
        self.preferences.daily_wanted = wanted;
        self.wake_quota();
    }

    pub(crate) fn start_daily_usage(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.preferences.daily_refresh = Some(sender);
        cx.spawn_in(window, async move |view, cx| {
            loop {
                let now = jiff::Zoned::now();
                let day = now.date();
                let Ok(job) = view.update_in(cx, |ui, window, cx| {
                    if !window.is_visible() || !ui.wants_daily() {
                        return None;
                    }
                    let sources = &ui.prefs.session_sources;
                    if let Some(ref last) = ui.preferences.daily {
                        if &last.sources != sources || last.day != day {
                            ui.preferences.daily = None;
                            cx.notify();
                        } else if last.checked.elapsed() < Duration::from_secs(60) {
                            return None;
                        }
                    }
                    Some((sources.clone(), ui.workspace_writable()))
                }) else {
                    break;
                };
                if let Some((sources, writable)) = job {
                    let (sources, counts) = cx
                        .background_executor()
                        .spawn(async move {
                            let counts = today_tokens(&sources, &now, writable);
                            (sources, counts)
                        })
                        .await;
                    if view
                        .update_in(cx, |ui, window, cx| {
                            if window.is_visible()
                                && ui.wants_daily()
                                && ui.prefs.session_sources == sources
                                && jiff::Zoned::now().date() == day
                            {
                                ui.preferences.daily = Some(Daily::refreshed(
                                    ui.preferences.daily.take(),
                                    sources,
                                    day,
                                    counts,
                                ));
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Self::wait_for_sample(
                    cx.background_executor().timer(Duration::from_secs(2)),
                    &refresh,
                )
                .await;
            }
        })
        .detach();
    }

    pub(crate) fn project_usage(&self) -> Option<ProjectUsage> {
        let report = self
            .preferences
            .daily
            .as_ref()
            .filter(|d| d.sources == self.prefs.session_sources)?
            .counts
            .as_ref()?;
        let project = self.project()?;
        let mut rows = std::collections::BTreeMap::new();
        let mut sessions = 0;
        for (_, usage) in report
            .projects
            .iter()
            .filter(|(cwd, _)| crate::session_history::same_directory(cwd, &project.path))
        {
            sessions += usage.sessions;
            for (name, counts) in &usage.rows {
                let row = rows.entry(name.clone()).or_insert([0u64; 4]);
                for (slot, n) in row.iter_mut().zip(counts) {
                    *slot = slot.saturating_add(*n);
                }
            }
        }
        if rows.is_empty() {
            return None;
        }
        let mut tokens = [0u64; 4];
        for counts in rows.values() {
            for (slot, n) in tokens.iter_mut().zip(counts) {
                *slot = slot.saturating_add(*n);
            }
        }
        let (cost, missing) = self.prefs.pricing.usage_cost(&rows);
        Some(ProjectUsage {
            sessions,
            tokens,
            cost: cost.map_or_else(|| "—".into(), Pricing::format_usd_e14),
            partial: report.partial || missing > 0,
        })
    }
    fn daily_metric(&self, id: usize) -> (String, String) {
        let daily = self
            .preferences
            .daily
            .as_ref()
            .filter(|d| d.sources == self.prefs.session_sources);
        let Some(report) = daily.and_then(|d| d.counts.as_ref()) else {
            let tip = if !self.wants_daily() {
                self.t(
                    "今日 Token · 请先在历史会话中选择本机来源",
                    "Today's tokens · Choose local sources in Session history",
                )
            } else if daily.is_none() {
                self.t("正在统计今日 Token…", "Counting today's tokens…")
            } else {
                self.t(
                    "今日 Token 暂不可用，请检查来源与时间戳",
                    "Today's tokens unavailable. Check sources and timestamps.",
                )
            };
            return ("—".into(), tip.into());
        };
        let label = self.labels()[id];
        let stale = if daily.is_some_and(|d| d.stale) {
            self.t(
                "（刷新失败，显示上次结果）",
                " (refresh failed, showing previous result)",
            )
        } else {
            ""
        };
        let warning = if report.partial {
            self.t("（部分统计）", " (partial)")
        } else {
            ""
        };
        if id == 16 {
            let (cost, missing) = self.prefs.pricing.usage_cost(&report.rows);
            let amount = match cost {
                Some(cost) => Pricing::format_usd_e14(cost),
                None if report.rows.is_empty() => Pricing::format_usd_e14(0),
                None => self.t("缺价", "Unpriced").into(),
            };
            let note = self.t(
                "按本地价格估算，非账单。缺价模型",
                "Local estimate, not a bill. Unpriced models",
            );
            let tip = format!("{label} · {amount}{warning}{stale}\n{note}: {missing}");
            return (amount, tip);
        }
        let total = if matches!(id, 17 | 18) {
            let tool = if id == 17 { Tool::Claude } else { Tool::Codex };
            if daily.is_none_or(|d| !d.sources.has(tool)) {
                return (
                    "—".into(),
                    self.t(
                        "未选择此工具的本地历史来源",
                        "No local history source for this CLI",
                    )
                    .into(),
                );
            }
            report.by_tool[usize::from(id == 17)]
        } else {
            report.totals().into_iter().sum()
        };
        let note = self.t(
            "仅所选本机历史，按本地日期统计，含缓存。约每分钟更新。",
            "Selected local history only. Includes cached tokens. Updated about once a minute.",
        );
        (
            compact_tokens(total),
            format!("{label} · {total}{warning}{stale}\n{note}"),
        )
    }

    fn system_item(
        &self,
        id: usize,
        compact: bool,
        colors: BarColors,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        if id == 8 {
            return self.app_memory_item(colors, cx);
        }
        let stats = self.preferences.stats;
        let (path, value, percent) = match id {
            6 => (CPU, stats.cpu.map(|n| format!("{n}%")), stats.cpu),
            7 => (
                RAM,
                stats.memory.map(|n| format!("{n}%")),
                stats.memory.map(u64::from),
            ),
            22 => (
                self.info_meta(id).0,
                stats.gpu.map(|n| format!("{n}%")),
                stats.gpu,
            ),
            23 => (
                self.info_meta(id).0,
                stats
                    .vram
                    .map(|n| format!("{:.1} GB", n as f64 / 1_073_741_824.)),
                None,
            ),
            _ => (RATES[id - 11], stats.rates[id - 11].map(rate), None),
        };
        let label = self.labels()[id];
        let hint = match id {
            22 | 23 if !cfg!(windows) => {
                self.t("当前系统不提供该指标", "Unavailable on this system")
            }
            23 => self.t("已使用专用显存", "Dedicated video memory in use"),
            11 | 12 => self.t("本机网络接口合计", "Local network interfaces combined"),
            13 | 14 => self.t("本机磁盘合计", "Local disks combined"),
            _ => self.t("系统使用率", "System usage"),
        };
        let display = value.as_deref().unwrap_or("—");
        let mut title = format!("{label} · {display}\n{hint}");
        let mut pressure = percent.unwrap_or_default();
        if id == 7
            && let Some((used, limit)) = stats.committed
        {
            let name = self.t("系统提交", "Committed");
            title.push_str(&format!("\n{name}: {used} / {limit} MiB"));
            pressure = pressure.max(used.saturating_mul(100) / limit.max(1));
        }
        let tone = colors.pressure(pressure);
        let mut item = row().gap(px(6.)).flex_none().h(px(20.)).child(icon(
            path,
            13.,
            tone.unwrap_or(colors.icon),
        ));
        if !compact && let Some(percent) = percent {
            let fill = tone.map_or_else(|| rgba(colors.foreground << 8 | 0x9e), rgb);
            item = item.child(
                row()
                    .w(px(36.))
                    .h(px(4.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgba(colors.foreground << 8 | 0x24))
                    .child(
                        row()
                            .h_full()
                            .rounded_full()
                            .bg(fill)
                            .w(gpui::relative(percent.min(100) as f32 / 100.)),
                    ),
            );
        }
        row().h_full().flex_none().child(
            item.id(("terminal-resource", id))
                .tooltip(p.tip(title))
                .child(text(display, 11.5, tone.unwrap_or(colors.value)).whitespace_nowrap()),
        )
    }

    fn left_item(&self, id: usize, colors: BarColors, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let mut item = row().flex_none().gap(px(6.)).h(px(20.));
        let mut jump = None;
        let mut tone = None;
        if id == 24 {
            return self.quota_item(colors, p, cx);
        }
        let (value, tip) = match id {
            15..=18 => self.daily_metric(id),
            19 | 20 => {
                let (running, waiting) = self.task_summary();
                let n = if id == 19 { running } else { waiting.len() };
                if n > 0 {
                    tone = Some(if id == 19 {
                        colors.accent
                    } else {
                        colors.warning
                    });
                }
                if id == 20 {
                    jump = waiting.first().copied();
                }
                (
                    n.to_string(),
                    format!("{} · {n}\n{}", self.labels()[id], self.info_meta(id).2),
                )
            }
            21 => {
                let t = self
                    .current()
                    .and_then(|l| l.focus)
                    .and_then(|i| self.tab(i))
                    .filter(|t| Tool::CLIS.contains(&t.tool))?;
                let count = self.linked_agent_count(t.id);
                item = item.child(crate::editor::sized_tool_icon(
                    t.tool,
                    15.,
                    Theme {
                        text: colors.value,
                        ..p
                    },
                ));
                (
                    if count > 0 {
                        format!("{} · {count}", t.tool.label())
                    } else {
                        t.tool.label().to_owned()
                    },
                    if count > 0 {
                        format!(
                            "{} · {} {count}",
                            t.tool.label(),
                            self.t("子代理", "Subagents")
                        )
                    } else {
                        t.tool.label().to_owned()
                    },
                )
            }
            _ => {
                if id == 5 {
                    item = item.child(icon(BRANCH, 13., colors.icon));
                }
                let raw = self.info(id);
                let tip = format!("{} · {raw}", self.labels()[id]);
                (raw, tip)
            }
        };
        if (15..=20).contains(&id) {
            let glyph = if id == 16 {
                "Coins"
            } else {
                self.info_meta(id).0
            };
            item = item.child(if glyph.starts_with("brand/") {
                crate::artwork::brand(glyph, 15., colors.value)
            } else {
                icon(glyph, 13., tone.unwrap_or(colors.icon)).into_any_element()
            });
        }
        let entry = row().h_full().flex_none().child(
            item.id(("terminal-value", id))
                .when_some(jump, |s, (project, tab)| {
                    s.cursor_pointer()
                        .rounded(px(4.))
                        .mx(px(-4.))
                        .px(px(4.))
                        .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.confirm.is_none()
                                && ui.editor.is_none()
                                && ui.task_summary().1.contains(&(project, tab))
                            {
                                ui.choose(project, cx);
                                ui.focus_tab(tab, cx);
                            }
                        }))
                })
                .tooltip(p.tip(tip))
                .child(
                    text(value, 11.5, tone.unwrap_or(colors.value))
                        .max_w(px(145.))
                        .truncate(),
                ),
        );
        Some(entry)
    }

    fn plugin_status_item(
        &self,
        shortcut: crate::plugins::Shortcut,
        limit: f32,
        colors: BarColors,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let active_op = self.plugins.active_component_for(&shortcut.plugin);
        let enabled =
            self.workspace_writable() && !self.plugins.busy && self.plugins.preview.is_none();
        let clickable = enabled || (self.workspace_writable() && active_op.is_some());
        let owner = shortcut.plugin.clone();
        let (label, label_color, tip, max_width) = if let Some(op) = active_op {
            let stats = op.progress.stats();
            let stage = op.progress.stage();
            let cancelled = op.progress.is_cancelled();
            let short = if cancelled {
                format!("{} · {}", shortcut.title, self.t("取消中", "Cancelling"))
            } else if stage == "download" {
                if let Some(total) = stats.total.filter(|&t| t > 0) {
                    let pct = (stats.downloaded.saturating_mul(100) / total).min(100);
                    format!("{} · {pct}%", shortcut.title)
                } else if stats.downloaded > 0 {
                    format!(
                        "{} · {:.1}M",
                        shortcut.title,
                        stats.downloaded as f64 / 1_048_576.
                    )
                } else {
                    format!("{} · {}", shortcut.title, self.t("下载中", "Downloading"))
                }
            } else {
                let stage_short = match stage {
                    "check_update" => self.t("检查中", "Checking"),
                    "install" => self.t("安装中", "Installing"),
                    "update" => self.t("更新中", "Updating"),
                    "uninstall" => self.t("卸载中", "Removing"),
                    "start" => self.t("启动中", "Starting"),
                    "stop" => self.t("停止中", "Stopping"),
                    "restart" => self.t("重启中", "Restarting"),
                    _ => self.t("处理中", "Working"),
                };
                format!("{} · {stage_short}", shortcut.title)
            };
            let stage_full = if cancelled {
                self.t("正在取消下载…", "Cancelling download…")
            } else {
                match stage {
                    "check_update" => self.t("检查组件版本", "Checking for updates"),
                    "download" => self.t("下载组件", "Downloading component"),
                    "install" => self.t("校验并安装组件", "Verifying and installing component"),
                    "update" => self.t("校验并更新组件", "Verifying and updating component"),
                    "uninstall" => self.t("卸载组件 · 保留数据", "Removing component · Keeping data"),
                    "start" => self.t("启动并检查监听", "Starting and checking listener"),
                    "stop" => self.t("停止服务", "Stopping service"),
                    "restart" => self.t("重启服务并核对会话", "Restarting and checking sessions"),
                    _ => self.t("核对配置与会话", "Checking settings and sessions"),
                }
            };
            let elapsed = op.started.elapsed().as_secs();
            let mut detail = format!("{} · {stage_full} ({elapsed} s)", shortcut.title);
            if stage == "download" && !cancelled && (stats.downloaded > 0 || stats.total.is_some()) {
                let dl_mb = stats.downloaded as f64 / 1_048_576.;
                if let Some(total) = stats.total.filter(|&t| t > 0) {
                    let tot_mb = total as f64 / 1_048_576.;
                    let pct = (stats.downloaded.saturating_mul(100) / total).min(100);
                    detail.push_str(&format!("\n{dl_mb:.1} / {tot_mb:.1} MiB ({pct}%)"));
                } else {
                    detail.push_str(&format!("\n{dl_mb:.1} MiB"));
                }
                if stats.speed_bps > 0 {
                    detail.push_str(&format!(" · {}", rate(stats.speed_bps)));
                }
            }
            detail.push('\n');
            detail.push_str(self.t(
                "点击查看进度或取消",
                "Click to view progress or cancel",
            ));
            (short, colors.accent, detail, limit.min(184.))
        } else {
            (
                shortcut.title.clone(),
                colors.value,
                shortcut.status_tooltip(self.lang(), enabled),
                limit.min(154.),
            )
        };
        let has_active_op = active_op.is_some();
        row()
            .id(format!("plugin-status-{}", shortcut.plugin))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !has_active_op {
                        ui.open_plugin_menu(&owner, e.position, cx);
                    }
                }),
            )
            .flex_none()
            .h(px(20.))
            .max_w(px(max_width))
            .px(px(4.))
            .gap(px(5.))
            .rounded(px(4.))
            .when(self.plugins.popup.is_none(), |el| el.tooltip(p.tip(tip)))
            .child(p.home(shortcut.glyph, 13., colors.accent))
            .child(text(label, 11.5, label_color).min_w_0().truncate())
            .when(!clickable, |e| e.opacity(0.55))
            .when(clickable, |e| {
                e.cursor_pointer()
                    .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.invoke_plugin(shortcut.clone(), cx);
                    }))
            })
    }

    pub(crate) fn info_bar(&self, width: f32, cx: &Context<Self>) -> Div {
        // 提示卡与条目同属工作台外框，颜色一致。
        let p = self.frame_theme();
        let (background, foreground) = self.frame_colors();
        let colors = BarColors::new(background, foreground);
        let order = &self.prefs.appearance;
        let compact = width < 755.;
        let shortcuts = self.plugins.commands_at("statusBar", self.lang());
        let has_plugins = !shortcuts.is_empty();
        let mut left = row()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .gap(px(if compact { 8. } else { 18. }))
            .when(has_plugins, |el| {
                let limit = (width * 0.24).clamp(56., 300.);
                el.child(
                    row()
                        .id("plugin-status-strip")
                        .flex_none()
                        .max_w(px(limit))
                        .h_full()
                        .gap(px(5.))
                        .track_scroll(&self.plugins.status_scroll)
                        .overflow_x_scroll()
                        .on_scroll(cx.listener(|ui, e: &gpui::ScrollEvent, _, cx| {
                            let delta = e.delta.pixel_delta(px(28.));
                            if delta.y.abs() > delta.x.abs() {
                                let scroll = &ui.plugins.status_scroll;
                                scroll.set_offset(gpui::point(scroll.offset().x + delta.y, px(0.)));
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .children(
                            shortcuts.into_iter().map(|s| {
                                self.plugin_status_item(s, limit, colors, p, cx)
                            }),
                        ),
                )
            })
            .children(
                order
                    .info_items()
                    .filter(|&id| !resource(id))
                    .filter_map(|id| self.left_item(id, colors, p, cx)),
            );
        if self.page == Page::Desk
            && let Some(usage) = self.linked_usage()
        {
            let agents = self.linked_agent_usage();
            let mut rows = usage.rows.clone();
            let mut partial = usage.partial;
            if let Some(Some(agents)) = agents {
                partial |= agents.partial;
                for (model, &tokens) in &agents.rows {
                    partial |= !add_usage(rows.entry(model.clone()).or_default(), tokens);
                }
            }
            let price = |rows| {
                self.prefs.pricing.usage_cost(rows).0.map_or_else(
                    || self.t("缺价", "Unpriced").to_owned(),
                    Pricing::format_usd_e14,
                )
            };
            let (cost, missing) = self.prefs.pricing.usage_cost(&rows);
            let value = cost.map_or_else(
                || self.t("缺价", "Unpriced").to_owned(),
                Pricing::format_usd_e14,
            );
            let warning = if partial {
                self.t("（部分统计）", " (partial)")
            } else {
                ""
            };
            let scope = match agents {
                None => self
                    .t(
                        "累计估算，不含子代理",
                        "Running estimate, excludes subagents",
                    )
                    .to_owned(),
                Some(None) => self
                    .t(
                        "累计估算，正在统计子代理",
                        "Running estimate, counting subagents",
                    )
                    .to_owned(),
                Some(Some(agents)) => {
                    let mut scope = self
                        .t("累计估算，含子代理", "Running estimate, includes subagents")
                        .to_owned();
                    if agents.count > 0 {
                        scope.push_str(&format!(
                            "\n{}: {}\n{} × {}: {}",
                            self.t("主会话", "Main session"),
                            price(&usage.rows),
                            self.t("子代理", "Subagents"),
                            agents.count,
                            price(&agents.rows),
                        ));
                    }
                    scope
                }
            };
            let mut tip = format!(
                "{} · {value}{warning}\n{scope}",
                self.t("会话费用", "Session cost"),
            );
            if missing > 0 {
                tip.push_str(&format!(
                    "\n{}: {missing}",
                    self.t("缺价模型", "Unpriced models")
                ));
            }
            left = left.child(
                row()
                    .id("linked-parent-cost")
                    .flex_none()
                    .h(px(20.))
                    .gap(px(6.))
                    .tooltip(p.tip(tip))
                    .child(icon("CircleDollarSign", 13., colors.icon))
                    .child(text(value, 11.5, colors.value).whitespace_nowrap()),
            );
        }
        // Keep the token count visible even at minimum width with a wide project tree.
        let max_metrics = if has_plugins && width < 557. {
            ((width - 178.).max(0.) / 76.).floor() as usize
        } else if width < 485. {
            5
        } else if width < 557. {
            6
        } else {
            7 + ((width - 755.).max(0.) / 112.).min(2.) as usize
        };
        let right = row()
            .flex_none()
            .h_full()
            .gap(px(if compact { 7. } else { 18. }))
            .children(
                order
                    .info_items()
                    .filter(|&id| resource(id))
                    .take(max_metrics)
                    .map(|id| self.system_item(id, compact, colors, p, cx)),
            );
        row()
            .w_full()
            .min_w_0()
            .h(px(HEIGHT))
            .flex_none()
            .overflow_hidden()
            .px(px(if compact { 8. } else { 14. }))
            .gap(px(if compact { 8. } else { 24. }))
            .bg(rgb(background))
            .child(left)
            .child(right)
    }
}

#[test]
fn daily_failure_retains_only_same_source_and_day() {
    let sources = Sources::default();
    let day = jiff::civil::date(2026, 12, 23);
    let success = || {
        Daily::refreshed(
            None,
            sources.clone(),
            day,
            Some(DailyReport {
                by_tool: [42, 0],
                ..Default::default()
            }),
        )
    };
    let retained = Daily::refreshed(Some(success()), sources.clone(), day, None);
    assert!(retained.stale);
    assert_eq!(retained.counts.unwrap().by_tool, [42, 0]);
    assert!(
        Daily::refreshed(
            Some(success()),
            sources.clone(),
            day.tomorrow().unwrap(),
            None
        )
        .counts
        .is_none()
    );
    let changed = serde_json::from_value(serde_json::json!({"codex":"other"})).unwrap();
    assert!(
        Daily::refreshed(Some(success()), changed, day, None)
            .counts
            .is_none()
    );
}

#[test]
fn resource_alerts_follow_terminal_background_and_usage_thresholds() {
    let dark = BarColors::new(0, 0xffffff);
    let light = BarColors::new(0xffffff, 0);
    assert_eq!((dark.value, dark.icon), (0xcccccc, 0x757575));
    assert_eq!((light.value, light.icon), (0x333333, 0x8a8a8a));
    for colors in [dark, light] {
        assert_eq!(colors.pressure(84), None);
        assert_eq!(colors.pressure(85), Some(colors.warning));
        assert_eq!(colors.pressure(94), Some(colors.warning));
        assert_eq!(colors.pressure(95), Some(colors.danger));
        assert_ne!(colors.warning, colors.danger);
    }
    assert_ne!(dark.warning, light.warning);
    assert_ne!(dark.danger, light.danger);
}

#[test]
fn bytes_per_second_and_tokens_do_not_turn_missing_values_into_zero() {
    assert_eq!(rate(0), "0 B/s");
    assert_eq!(rate(3 * 1024), "3.0 KB/s");
    assert_eq!(rate(1536 * 1024), "1.5 MB/s");
    assert_eq!(compact_tokens(225_345_101), "225.3M");
}
