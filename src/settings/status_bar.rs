//! The workbench has one status strip, independent of the selected project and dock.
use super::palettes::{mix, ratio};
use crate::model::{Language, Tool};
use crate::{
    session_history::{DailyReport, Sources, today_tokens},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{Div, Window, prelude::*, px, rgb, rgba};
use std::time::{Duration, Instant};

pub(super) const BOLT: &str = "Zap";
pub(super) const CPU: &str = "Cpu";
pub(super) const RAM: &str = "MemoryStick";
pub(super) const APP: &str = "PanelsTopLeft";
pub(super) const RATES: [&str; 4] = ["ArrowUp", "ArrowDown", "Download", "Upload"];

#[derive(Default, Clone, Copy, PartialEq)]
struct AppUsage {
    ram_mib: Option<usize>,
    gpu: crate::platform::resources::AppGpu,
    terminals: usize,
}

impl AppUsage {
    fn snapshot(ui: &Workspace) -> Self {
        Self {
            ram_mib: ui.preferences.stats.app_mib,
            gpu: ui.preferences.stats.app_gpu,
            terminals: ui.tabs.iter().filter(|t| t.live()).count(),
        }
    }
}

struct MemoryTip {
    p: Theme,
    lang: Language,
    usage: AppUsage,
    _watch: Option<gpui::Subscription>,
}

impl MemoryTip {
    fn new(
        workspace: &gpui::WeakEntity<Workspace>,
        p: Theme,
        lang: Language,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut usage = AppUsage::default();
        // The tooltip is a separate entity. Subscribe only while it is open;
        // reuse the workspace sampler rather than running another timer.
        let watch = workspace.upgrade().map(|view| {
            usage = AppUsage::snapshot(view.read(cx));
            cx.observe(&view, |tip, view, cx| {
                let next = AppUsage::snapshot(view.read(cx));
                if next != tip.usage {
                    tip.usage = next;
                    cx.notify();
                }
            })
        });
        Self {
            p,
            lang,
            usage,
            _watch: watch,
        }
    }
}

fn gpu_memory(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || "—".into(),
        |n| format!("{:.2} MB", n as f64 / 1_048_576.),
    )
}

impl gpui::Render for MemoryTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let lang = self.lang;
        let gpu = self.usage.gpu;
        let amount = self
            .usage
            .ram_mib
            .map_or_else(|| "—".into(), |n| format!("{n} MB"));
        let busy = gpu
            .busiest_percent
            .map_or_else(|| "—".into(), |n| format!("{n:.2}%"));
        let metric = |label: &'static str, value: String| {
            row()
                .gap(px(10.))
                .child(text(label, 12., p.sub).flex_1())
                .child(text(value, 12., p.text).whitespace_nowrap())
        };
        let hint = lang.t(
            "GPU 按主进程最忙的引擎统计。点击仅修剪 CLI-Manager 的物理工作集，不清理显存或终端进程。内存可能回升。",
            "GPU shows the busiest engine for this process. Click to trim CLI-Manager’s working set only. GPU memory and terminals are unaffected. RAM use may rise again.",
        );
        col()
            .w(px(296.))
            .p(px(12.))
            .gap(px(6.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .shadow_md()
            .child(
                row()
                    .gap(px(7.))
                    .mb(px(5.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(icon(APP, 15., p.text))
                    .child(text(lang.t("应用资源", "App resources"), 14., p.text).flex_1())
                    .child(text(&amount, 14., p.text)),
            )
            .child(metric(lang.t("主进程内存", "Main process RAM"), amount))
            .child(metric(lang.t("GPU 使用率", "GPU utilization"), busy))
            .child(metric(
                lang.t("专用显存", "Dedicated GPU memory"),
                gpu_memory(gpu.dedicated_bytes),
            ))
            .child(metric(
                lang.t("共享 GPU 内存", "Shared GPU memory"),
                gpu_memory(gpu.shared_bytes),
            ))
            .child(
                row()
                    .child(
                        text(
                            format!(
                                "{} · {}",
                                lang.t("运行中终端", "Live terminals"),
                                self.usage.terminals
                            ),
                            12.,
                            p.sub,
                        )
                        .flex_1(),
                    )
                    .child(text(lang.t("不计入、不清理", "Excluded"), 12., p.muted)),
            )
            .child(
                text(hint, 12., p.sub)
                    .line_height(px(18.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(rgb(p.line)),
            )
    }
}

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

fn short_cost(usd: &str) -> String {
    match usd.parse::<f64>() {
        Ok(n) if n > 0. && n < 1. => format!("${n:.4}"),
        Ok(n) => format!("${n:.2}"),
        Err(_) => format!("${usd}"),
    }
}

pub(super) fn compact_tokens(n: u64) -> String {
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
struct BarColors {
    foreground: u32,
    value: u32,
    icon: u32,
    accent: u32,
    warning: u32,
    danger: u32,
}

impl BarColors {
    fn new(background: u32, foreground: u32) -> Self {
        // 原版按终端背景的相对亮度 > 0.55 选择提示色，等价于对黑色的对比度 > 12。
        let (accent, warning, danger) = if ratio(background, 0) > 12. {
            (0x0891b2, 0xb45309, 0xdc2626)
        } else {
            (0x5ac8e0, 0xe5c453, 0xf25e5e)
        };
        Self {
            foreground,
            value: mix(background, foreground, 80),
            icon: mix(background, foreground, 46),
            accent,
            warning,
            danger,
        }
    }

    fn pressure(self, percent: u64) -> Option<u32> {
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
                    .any(|item| item.active() && item.manifest.contributes.status_bar.is_some()))
        {
            HEIGHT
        } else {
            0.
        }
    }

    fn wants_daily(&self) -> bool {
        ((self.page == Page::Desk
            && self.is_stats_open()
            && self.preferences.side_view == super::SideView::Stats
            && self.prefs.appearance.sidebar.shows_today())
            || self.bar_height() > 0.
                && self
                    .prefs
                    .appearance
                    .info_items()
                    .any(|id| matches!(id, 15..=18)))
            && !self.prefs.session_sources.empty()
    }

    pub(crate) fn start_daily_usage(&self, window: &Window, cx: &mut Context<Self>) {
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
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
    }

    pub(super) fn project_usage(&self) -> Option<(String, String)> {
        let report = self
            .preferences
            .daily
            .as_ref()
            .filter(|d| d.sources == self.prefs.session_sources)?
            .counts
            .as_ref()?;
        let project = self.project()?;
        let mut rows = std::collections::BTreeMap::new();
        for (_, models) in report
            .projects
            .iter()
            .filter(|(cwd, _)| crate::session_history::same_directory(cwd, &project.path))
        {
            for (name, counts) in models {
                let row = rows.entry(name.clone()).or_insert([0u64; 4]);
                for (slot, n) in row.iter_mut().zip(counts) {
                    *slot = slot.saturating_add(*n);
                }
            }
        }
        if rows.is_empty() {
            return None;
        }
        let total = rows
            .values()
            .flatten()
            .copied()
            .fold(0u64, u64::saturating_add);
        let (cost, missing) = self.prefs.pricing.usage_cost(&rows);
        let marker = if report.partial || missing > 0 {
            "*"
        } else {
            ""
        };
        Some((
            compact_tokens(total),
            format!(
                "{}{marker}",
                cost.as_deref().map_or_else(|| "—".into(), short_cost)
            ),
        ))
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
        if id == 16 {
            let (cost, missing) = self.prefs.pricing.usage_cost(&report.rows);
            let amount = match cost {
                Some(cost) => short_cost(&cost),
                None if report.rows.is_empty() => "$0.00".into(),
                None => self.t("缺价", "Unpriced").into(),
            };
            let partial = missing > 0 || report.partial;
            let marker = if partial { "*" } else { "" };
            let note = self.t(
                "按本地价格估算，非账单。缺价模型",
                "Local estimate, not a bill. Unpriced models",
            );
            return (
                format!("{amount}{marker}"),
                format!("{label} · {amount}{marker}{stale}\n{note}: {missing}"),
            );
        }
        let total = if matches!(id, 17 | 18) {
            let tool = if id == 17 { Tool::Claude } else { Tool::Codex };
            if daily.is_none_or(|d| d.sources.get(tool).is_none()) {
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
        let partial = report.partial;
        let note = self.t(
            "仅所选本机历史，按本地日期统计，含缓存。约每分钟更新。",
            "Selected local history only. Includes cached tokens. Updated about once a minute.",
        );
        let marker = if partial { "*" } else { "" };
        let warning = if partial {
            self.t("（部分统计）", " (partial)")
        } else {
            ""
        };
        (
            format!("{}{marker}", compact_tokens(total)),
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
        let stats = self.preferences.stats;
        let (path, value, percent) = match id {
            6 => (CPU, stats.cpu.map(|n| format!("{n}%")), stats.cpu),
            7 => (
                RAM,
                stats.memory.map(|n| format!("{n}%")),
                stats.memory.map(u64::from),
            ),
            8 => (APP, stats.app_mib.map(|n| format!("{n} MB")), None),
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
            8 if !cfg!(windows) => self.t(
                "CLI-Manager 主进程驻留内存，不含终端子进程。",
                "CLI-Manager resident memory, excluding terminal processes.",
            ),
            23 => self.t("已使用专用显存", "Dedicated video memory in use"),
            8 => self.t(
                "CLI-Manager 主进程物理工作集 · 不含终端子进程。",
                "CLI-Manager working set · excludes terminal processes.",
            ),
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
                .when(id == 8 && cfg!(windows), |e| {
                    let workspace = cx.weak_entity();
                    let lang = self.lang();
                    e.cursor_pointer()
                        .rounded(px(4.))
                        .mx(px(-4.))
                        .px(px(4.))
                        .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                        .on_click(cx.listener(|ui, _, _, cx| ui.trim_memory(cx)))
                        .tooltip(move |_, cx| {
                            cx.new(|cx| MemoryTip::new(&workspace, p, lang, cx)).into()
                        })
                })
                .when(id != 8 || !cfg!(windows), |e| e.tooltip(p.tip(title)))
                .child(text(display, 11.5, tone.unwrap_or(colors.value)).whitespace_nowrap()),
        )
    }

    fn left_item(&self, id: usize, colors: BarColors, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let mut item = row().flex_none().gap(px(6.)).h(px(20.));
        let mut jump = None;
        let mut tone = None;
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
                    self.info_meta(id).2.to_owned(),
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
        let enabled =
            self.workspace_writable() && !self.plugins.busy && self.plugins.preview.is_none();
        let owner = shortcut.plugin.clone();
        row()
            .id(format!("plugin-status-{}", shortcut.plugin))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.open_plugin_menu(&owner, e.position, cx);
                }),
            )
            .flex_none()
            .h(px(20.))
            .max_w(px(limit))
            .px(px(4.))
            .gap(px(5.))
            .rounded(px(4.))
            .tooltip(p.tip(format!(
                "{} · {}\n{}",
                shortcut.name, shortcut.plugin, shortcut.title
            )))
            .child(p.home(shortcut.glyph, 13., colors.accent))
            .child(
                text(&shortcut.title, 11.5, colors.value)
                    .min_w_0()
                    .truncate(),
            )
            .when(!enabled, |e| e.opacity(0.55))
            .when(enabled, |e| {
                e.cursor_pointer()
                    .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.invoke_plugin(shortcut.clone(), cx);
                    }))
            })
    }

    pub(crate) fn info_bar(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let background = palette.background;
        let colors = BarColors::new(background, palette.foreground);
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
                                self.plugin_status_item(s, limit.min(154.), colors, p, cx)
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
            let (cost, missing) = self.prefs.pricing.usage_cost(&usage.rows);
            let partial = usage.partial || missing != 0;
            let mut value = cost.map_or_else(
                || self.t("缺价", "Unpriced").to_owned(),
                |usd| format!("${usd}"),
            );
            if partial && missing < usage.rows.len() {
                value.push('*');
            }
            let note=self.t("关联主会话累计估算，含续聊前记录，不含子会话。非今日费用或账单。","Linked parent estimate including previous turns. Excludes subagents. Not today's cost or a bill.");
            let label = self.t("主会话估算", "Parent estimate");
            left = left.child(
                text(format!("{label} {value}"), 11.5, colors.value)
                    .id("linked-parent-cost")
                    .flex_none()
                    .tooltip(p.tip(format!(
                        "{label} {value} · {} {missing}\n{note}",
                        self.t("缺价模型", "Unpriced models")
                    ))),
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
fn gpu_memory_distinguishes_unavailable_idle_and_allocated() {
    assert_eq!(gpu_memory(None), "—");
    assert_eq!(gpu_memory(Some(0)), "0.00 MB");
    assert_eq!(gpu_memory(Some(1_572_864)), "1.50 MB");
}

#[test]
fn bytes_per_second_and_tokens_do_not_turn_missing_values_into_zero() {
    assert_eq!(short_cost("3.445625125"), "$3.45");
    assert_eq!(short_cost("0.018061"), "$0.0181");
    assert_eq!(rate(0), "0 B/s");
    assert_eq!(rate(3 * 1024), "3.0 KB/s");
    assert_eq!(rate(1536 * 1024), "1.5 MB/s");
    assert_eq!(compact_tokens(225_345_101), "225.3M");
}
