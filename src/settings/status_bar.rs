//! The workbench has one status strip, independent of the selected project and dock.
use super::{Section, palettes::mix};
use crate::{
    session_history::{Sources, today_tokens},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{Div, Window, prelude::*, px, rgb, rgba};
use std::time::{Duration, Instant};

const BOLT: &str = "M14 2 3 14h8l-1 8 11-12h-8z";
const CPU: &str =
    "M5 5h14v14H5z M9 9h6v6H9z M9 2v3 M15 2v3 M9 19v3 M15 19v3 M2 9h3 M2 15h3 M19 9h3 M19 15h3";
const RAM: &str =
    "M2 6h20v10H2z M5 16v3 M9 16v3 M15 16v3 M19 16v3 M6 10v2 M10 10v2 M14 10v2 M18 10v2";
const APP: &str = "M3 4h18v16H3z M3 9h18 M8 4v5";
const RATES: [&str; 4] = [
    "M12 20V4 M5 11l7-7 7 7",
    "M12 4v16 M5 13l7 7 7-7",
    "M12 3v12 M6 9l6 6 6-6 M3 16v4h18v-4",
    "M12 15V3 M6 9l6-6 6 6 M3 16v4h18v-4",
];

pub(super) struct Daily {
    sources: Sources,
    day: jiff::civil::Date,
    checked: Instant,
    counts: Option<(u64, bool)>,
}

fn compact_tokens(n: u64) -> String {
    for (unit, label) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if n >= unit {
            return format!("{:.1}{label}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}

fn rate(n: u64) -> String {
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
    matches!(id, 6..=8 | 11..=14)
}

const HEIGHT: f32 = 34.;

impl Workspace {
    pub(crate) fn bar_height(&self) -> f32 {
        if self.page == Page::Desk && self.prefs.appearance.info_enabled {
            HEIGHT
        } else {
            0.
        }
    }

    fn wants_daily(&self) -> bool {
        let preview = self.page == Page::Settings && self.section == Section::InfoBar;
        (self.bar_height() > 0. || preview)
            && self.prefs.appearance.info_items().any(|id| id == 15)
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
                    Some(sources.clone())
                }) else {
                    break;
                };
                if let Some(sources) = job {
                    let (sources, counts) = cx
                        .background_executor()
                        .spawn(async move {
                            let counts = today_tokens(&sources, &now);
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
                                ui.preferences.daily = Some(Daily {
                                    sources,
                                    day,
                                    counts,
                                    checked: Instant::now(),
                                });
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

    fn daily_label(&self) -> (String, String) {
        let daily = self
            .preferences
            .daily
            .as_ref()
            .filter(|d| d.sources == self.prefs.session_sources);
        let Some((total, partial)) = daily.and_then(|d| d.counts) else {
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
        let label = self.t("今日 Token", "Today's tokens");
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
            format!("{label} · {total}{warning}\n{note}"),
        )
    }

    fn system_item(&self, id: usize, compact: bool, fg: u32, sub: u32, p: Theme) -> Div {
        let stats = self.preferences.stats;
        let (path, value, percent) = match id {
            6 => (CPU, stats.cpu.map(|n| format!("{n}%")), stats.cpu),
            7 => (
                RAM,
                stats.memory.map(|n| format!("{n}%")),
                stats.memory.map(u64::from),
            ),
            8 => (APP, stats.app_mib.map(|n| format!("{n} MB")), None),
            _ => (RATES[id - 11], stats.rates[id - 11].map(rate), None),
        };
        let label = self.labels()[id];
        let hint = match id {
            8 => self.t("当前应用物理工作集", "Application working set"),
            11 | 12 => self.t("本机网络接口合计", "Local network interfaces combined"),
            13 | 14 => self.t("所有物理磁盘合计", "All physical disks combined"),
            _ => self.t("系统使用率", "System usage"),
        };
        let display = value.as_deref().unwrap_or("—");
        let title = format!("{label} · {display}\n{hint}");
        let mut item = row()
            .gap(px(5.))
            .flex_none()
            .h_full()
            .child(icon(path, 14., sub));
        if !compact && let Some(percent) = percent {
            let color = match percent {
                90.. => p.red,
                75.. => p.accent,
                _ => fg,
            };
            item = item.child(
                row()
                    .w(px(40.))
                    .h(px(5.))
                    .rounded_full()
                    .bg(rgba((fg << 8) | 0x32))
                    .child(
                        row()
                            .h_full()
                            .rounded_full()
                            .bg(rgba((color << 8) | 0xca))
                            .w(gpui::relative(percent.min(100) as f32 / 100.)),
                    ),
            );
        }
        row().h_full().child(
            item.id(("terminal-resource", id))
                .tooltip(p.tip(title))
                .child(text(display, 12., fg).whitespace_nowrap()),
        )
    }

    fn left_item(&self, id: usize, fg: u32, sub: u32, p: Theme) -> Div {
        let mut item = row().flex_none().gap(px(5.)).h_full();
        let (value, tip) = if id == 15 {
            item = item.child(icon(BOLT, 15., sub));
            self.daily_label()
        } else {
            if id == 5 {
                item = item.child(icon(BRANCH, 13., sub));
            }
            let raw = self.info(id);
            let tip = format!("{} · {raw}", self.labels()[id]);
            (raw, tip)
        };
        row().h_full().child(
            item.id(("terminal-value", id))
                .tooltip(p.tip(tip))
                .child(text(value, 12., fg).max_w(px(145.)).truncate()),
        )
    }

    pub(crate) fn info_bar(&self, width: f32, p: Theme) -> Div {
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let background = palette.background;
        let fg = mix(background, palette.foreground, 90);
        let sub = mix(background, fg, 56);
        let order = &self.prefs.appearance;
        let compact = width < 755.;
        let mut left = row()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .gap(px(12.))
            .children(
                order
                    .info_items()
                    .filter(|&id| !resource(id))
                    .map(|id| self.left_item(id, fg, sub, p)),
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
                text(format!("{label} {value}"), 12., fg)
                    .id("linked-parent-cost")
                    .flex_none()
                    .tooltip(p.tip(format!(
                        "{label} {value} · {} {missing}\n{note}",
                        self.t("缺价模型", "Unpriced models")
                    ))),
            );
        }
        // Keep the token count visible even at minimum width with a wide project tree.
        let max_metrics = if width < 485. {
            5
        } else if width < 557. {
            6
        } else {
            7
        };
        let right = row()
            .flex_none()
            .h_full()
            .gap(px(if compact { 7. } else { 14. }))
            .children(
                order
                    .info_items()
                    .filter(|&id| resource(id))
                    .take(max_metrics)
                    .map(|id| self.system_item(id, compact, fg, sub, p)),
            );
        row()
            .w_full()
            .min_w_0()
            .h(px(HEIGHT))
            .flex_none()
            .overflow_hidden()
            .px(px(if compact { 8. } else { 16. }))
            .gap(px(8.))
            .bg(rgb(background))
            .child(left)
            .child(right)
    }
}

#[test]
fn bytes_per_second_and_tokens_do_not_turn_missing_values_into_zero() {
    assert_eq!(rate(0), "0 B/s");
    assert_eq!(rate(3 * 1024), "3.0 KB/s");
    assert_eq!(rate(1536 * 1024), "1.5 MB/s");
    assert_eq!(compact_tokens(225_345_101), "225.3M");
}
