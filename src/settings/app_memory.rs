//! 信息栏的「应用内存」条目、悬浮卡与点击优化，交互和配色对齐原版 TerminalStatusBar。
use super::{
    palettes::mix,
    status_bar::{APP, BarColors},
};
use crate::{
    platform::app_memory::{Group, Optimized, optimize},
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    Anchor, Animation, AnimationExt, Bounds, BoxShadow, Div, FontWeight, Pixels, Svg, Task,
    Transformation, anchored, canvas, deferred, percentage, point, prelude::*, px, rgb, rgba,
};
use std::time::{Duration, Instant};

const ITEM: usize = 8;
const FLASH: Duration = Duration::from_secs(3);
/// 修剪后的页面会逐步换回，过于频繁的优化只会增加缺页开销。
const COOLDOWN: Duration = Duration::from_secs(30);
const MEGABYTE: u64 = 1024 * 1024;
const WIDTH: f32 = 260.;
const GAP: f32 = 8.;

struct Last {
    at: Instant,
    clock: String,
    freed: u64,
    killed: usize,
}

#[derive(Default)]
pub(crate) struct AppMemory {
    pub(super) optimizing: bool,
    last: Option<Last>,
    hover: Hover,
    anchor: Option<Bounds<Pixels>>,
}

#[derive(Default)]
struct Hover {
    shown: bool,
    over_card: bool,
    timer: Option<Task<()>>,
}

impl AppMemory {
    pub(super) fn optimized_at(&self) -> Option<Instant> {
        self.last.as_ref().map(|last| last.at)
    }

    fn within(&self, period: Duration) -> Option<&Last> {
        self.last
            .as_ref()
            .filter(|last| !self.optimizing && last.at.elapsed() < period)
    }

    pub(crate) fn close(&mut self) {
        self.hover = Hover::default();
    }
}

pub(super) fn bytes(n: u64) -> String {
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024. && unit < 4 {
        value /= 1024.;
        unit += 1;
    }
    let digits = usize::from(value < 10. && unit > 0);
    format!("{value:.digits$} {}", ["B", "KB", "MB", "GB", "TB"][unit])
}

fn glyph(id: &'static str, busy: bool, size: f32, color: gpui::Rgba) -> gpui::AnyElement {
    let mark = |path| -> Svg { icon(path, size, 0).text_color(color) };
    if !busy {
        return mark(APP).into_any_element();
    }
    mark("LoaderCircle")
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat(),
            |svg, turn| svg.with_transformation(Transformation::rotate(percentage(turn))),
        )
        .into_any_element()
}

impl Workspace {
    fn optimize_memory(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.preferences.app_memory;
        if !cfg!(windows) || state.optimizing || state.within(COOLDOWN).is_some() {
            return;
        }
        state.optimizing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async { optimize() }).await;
            let done = this.update(cx, |ui, cx| {
                ui.preferences.app_memory.optimizing = false;
                let Some(result) = result else {
                    let failed = ui.t("内存优化失败", "Memory optimization failed");
                    ui.show(failed, cx);
                    return false;
                };
                ui.preferences.stats.app = Some(result.after);
                ui.preferences.app_memory.last = Some(Last {
                    at: Instant::now(),
                    clock: jiff::Zoned::now().strftime("%H:%M").to_string(),
                    freed: result.freed,
                    killed: result.killed,
                });
                let message = ui.optimized_message(&result);
                ui.show(message, cx);
                true
            });
            if !matches!(done, Ok(true)) {
                return;
            }
            // 只在高亮与冷却结束时各重绘一次，不挂常驻计时器。
            for wait in [FLASH, COOLDOWN - FLASH] {
                cx.background_executor()
                    .timer(wait + Duration::from_millis(20))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn killed_text(&self, count: usize) -> String {
        self.t("结束 {n} 个孤儿进程", "Ended {n} orphan processes")
            .replace("{n}", &count.to_string())
    }

    fn optimized_message(&self, result: &Optimized) -> String {
        let mut parts = vec![
            if result.freed >= MEGABYTE {
                self.t("已回收 {n} 物理内存", "Reclaimed {n} of physical memory")
                    .replace("{n}", &bytes(result.freed))
            } else {
                self.t("内存占用已处于较低水平", "Memory usage is already low")
                    .to_owned()
            },
            format!(
                "{} {} → {}",
                self.t("物理内存", "Physical memory"),
                bytes(result.before.main.bytes),
                bytes(result.after.main.bytes)
            ),
        ];
        if result.killed > 0 {
            parts.push(self.killed_text(result.killed));
        }
        // 终端进程不在清理范围内，也如实说明。
        if result.after.terminal.count > 0 {
            parts.push(
                self.t(
                    "终端进程 {n} 未清理",
                    "Terminal processes ({n}) not cleaned",
                )
                .replace("{n}", &bytes(result.after.terminal.bytes)),
            );
        }
        parts.join(" · ")
    }

    /// 条目与卡片标题共用的数值，以及孤儿警示或回收高亮色。
    fn memory_value(&self, colors: BarColors) -> (String, Option<u32>) {
        let state = &self.preferences.app_memory;
        let usage = self.preferences.stats.app;
        let orphaned = usage
            .is_some_and(|usage| usage.orphan.count > 0)
            .then_some(colors.warning);
        if state.optimizing {
            return (self.t("优化中…", "Optimizing…").into(), orphaned);
        }
        if let Some(last) = state.within(FLASH).filter(|last| last.freed >= MEGABYTE) {
            return (format!("−{}", bytes(last.freed)), Some(colors.success));
        }
        let value = usage.map_or_else(|| "—".into(), |usage| bytes(usage.main.bytes));
        (value, orphaned)
    }

    fn hover_memory(&mut self, inside: bool, card: bool, cx: &mut Context<Self>) {
        let hover = &mut self.preferences.app_memory.hover;
        if inside {
            hover.over_card = card;
            if hover.shown {
                hover.timer = None;
                return;
            }
        } else if hover.over_card != card {
            // 指针已经移到另一侧，迟到的离开事件不关闭卡片。
            return;
        }
        let delay = Duration::from_millis(if inside { 280 } else { 120 });
        hover.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.app_memory.hover.shown = inside;
                cx.notify();
            });
        }));
    }

    pub(super) fn app_memory_item(&self, colors: BarColors, cx: &Context<Self>) -> Div {
        let state = &self.preferences.app_memory;
        let (value, tone) = self.memory_value(colors);
        let clickable = cfg!(windows) && !state.optimizing && state.within(COOLDOWN).is_none();
        let view = cx.entity();
        row().h_full().flex_none().child(
            row()
                .id(("terminal-resource", ITEM))
                .relative()
                .flex_none()
                .h(px(20.))
                .gap(px(6.))
                .rounded(px(4.))
                .mx(px(-4.))
                .px(px(4.))
                .aria_label(self.labels()[ITEM])
                .on_hover(cx.listener(|ui, inside, _, cx| ui.hover_memory(*inside, false, cx)))
                .when(clickable, |item| {
                    item.cursor_pointer()
                        .hover(move |s| s.bg(rgba(colors.foreground << 8 | 0x14)))
                        .on_click(cx.listener(|ui, _, _, cx| ui.optimize_memory(cx)))
                })
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            view.update(cx, |ui, _| ui.preferences.app_memory.anchor = Some(bounds))
                        },
                        |_, _, _, _| (),
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(glyph(
                    "app-memory-busy",
                    state.optimizing,
                    13.,
                    rgb(tone.unwrap_or(colors.icon)),
                ))
                .child(text(value, 11.5, tone.unwrap_or(colors.value)).whitespace_nowrap()),
        )
    }

    fn memory_hint(&self, orphans: usize) -> String {
        if !cfg!(windows) {
            return self
                .t(
                    "数值为主进程驻留内存，不含终端进程。",
                    "Main process resident memory, excluding terminal processes.",
                )
                .into();
        }
        let state = &self.preferences.app_memory;
        let mut hints = vec![
            if state.optimizing {
                self.t("优化中…", "Optimizing…")
            } else if state.within(COOLDOWN).is_some() {
                self.t(
                    "刚刚优化过，稍后可再次优化。",
                    "Optimized just now. You can optimize again shortly.",
                )
            } else {
                self.t(
                    "点击优化：修剪应用进程的空闲物理内存并清理孤儿进程，不影响当前终端中运行的程序。",
                    "Click to optimize: trims idle physical memory of the app process and cleans up orphan processes. Programs running in current terminals are not touched.",
                )
            }
            .to_owned(),
        ];
        if orphans > 0 && !state.optimizing {
            hints.push(
                self.t(
                    "发现 {n} 个孤儿进程（失去父进程的本应用辅助进程），优化时将一并结束。",
                    "Found {n} orphan processes (this app's helper processes whose parent exited). They will be ended during optimization.",
                )
                .replace("{n}", &orphans.to_string()),
            );
        }
        hints.push(
            self.t(
                "数值为物理内存（工作集），对应任务管理器“内存”列。",
                "Values are physical memory (working set), matching the Memory column in Task Manager.",
            )
            .into(),
        );
        hints.join(self.t("", " "))
    }

    pub(crate) fn app_memory_card(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let state = &self.preferences.app_memory;
        if !state.hover.shown
            || self.page != Page::Desk
            || self.bar_height() == 0.
            || !self.prefs.appearance.info_items().any(|id| id == ITEM)
            || self.tree_edit.is_some()
            || self.editor.is_some()
            || self.confirm.is_some()
            || self.menu.is_some()
            || cx.has_active_drag()
        {
            return None;
        }
        let item = state.anchor?;
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let (base, fg) = (palette.background, palette.foreground);
        let colors = BarColors::new(base, fg);
        let bg = mix(base, fg, 4);
        let label = mix(bg, fg, 62);
        let (value, tone) = self.memory_value(colors);
        let line = |name: String, amount: Option<String>, name_ink: u32, ink: u32| {
            row()
                .gap(px(12.))
                .child(text(name, 11., name_ink).flex_1().min_w_0().truncate())
                .when_some(amount, |row, amount| {
                    row.child(
                        text(amount, 11., ink)
                            .flex_none()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                })
        };
        let mut rows = Vec::new();
        let usage = self.preferences.stats.app.unwrap_or_default();
        let counted = |name: &str, group: Group, ink: u32| {
            let name = name.replace("{n}", &group.count.to_string());
            line(name, Some(bytes(group.bytes)), label, ink)
        };
        if usage.main.count > 0 {
            rows.push(counted(self.t("主进程", "Main process"), usage.main, fg));
        }
        if usage.terminal.count > 0 {
            let name = self.t(
                "终端进程 · {n} 个（不计入、不清理）",
                "Terminal processes · {n} (excluded, not cleaned)",
            );
            rows.push(counted(name, usage.terminal, fg));
        }
        if usage.orphan.count > 0 {
            let name = self.t(
                "孤儿进程 · {n} 个（不计入）",
                "Orphan processes · {n} (excluded)",
            );
            rows.push(counted(name, usage.orphan, colors.warning));
        }
        if let Some(last) = &state.last {
            let mut name = format!(
                "{} {} · {} {}",
                self.t("上次优化", "Last optimized"),
                last.clock,
                self.t("回收", "reclaimed"),
                bytes(last.freed)
            );
            if last.killed > 0 {
                name = format!("{name} · {}", self.killed_text(last.killed));
            }
            rows.push(line(name, None, colors.success, fg));
        }
        let line_height = gpui::relative(1.4);
        let card = col()
            .id("app-memory-card")
            .occlude()
            .relative()
            .w(px(WIDTH))
            .px(px(12.))
            .py(px(10.))
            .line_height(line_height)
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(mix(base, fg, 18)))
            .bg(rgb(bg))
            .shadow(vec![BoxShadow {
                color: rgba(base << 8 | 0x94).into(),
                offset: point(px(0.), px(12.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .on_hover(cx.listener(|ui, inside, _, cx| ui.hover_memory(*inside, true, cx)))
            .child(
                row()
                    .gap(px(12.))
                    .font_weight(FontWeight(650.))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(glyph(
                                "app-memory-card-busy",
                                state.optimizing,
                                14.,
                                rgb(label),
                            ))
                            .child(text(self.labels()[ITEM], 12., fg).min_w_0().truncate()),
                    )
                    .child(
                        text(value, 13., tone.unwrap_or(fg))
                            .flex_none()
                            .whitespace_nowrap(),
                    ),
            )
            .when(!rows.is_empty(), |card| {
                card.child(col().mt(px(8.)).gap(px(3.)).children(rows))
            })
            .child(
                text(self.memory_hint(usage.orphan.count), 11., mix(bg, fg, 55))
                    .line_height(line_height)
                    .mt(px(8.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(rgb(mix(bg, fg, 10))),
            )
            .with_animation(
                "app-memory-card-in",
                Animation::new(Duration::from_millis(120)),
                |card, t| card.opacity(t).top(px(4. * (1. - t))),
            );
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomCenter)
                    .position(point(item.center().x, item.top() - px(GAP)))
                    .snap_to_window_with_margin(px(GAP))
                    .child(card),
            )
            .into_any_element(),
        )
    }
}

#[test]
fn byte_labels_match_the_original_precision() {
    for (n, label) in [
        (0, "0 B"),
        (1023, "1023 B"),
        (1536, "1.5 KB"),
        (9 * MEGABYTE + MEGABYTE / 2, "9.5 MB"),
        (34 * MEGABYTE, "34 MB"),
        (1024 * MEGABYTE, "1.0 GB"),
    ] {
        assert_eq!(bytes(n), label);
    }
}

#[test]
fn flash_and_cooldown_end_and_pause_while_optimizing() {
    let mut state = AppMemory::default();
    assert!(state.within(COOLDOWN).is_none());
    state.last = Some(Last {
        at: Instant::now(),
        clock: "09:30".into(),
        freed: MEGABYTE,
        killed: 0,
    });
    assert!(state.within(FLASH).is_some() && state.within(COOLDOWN).is_some());
    assert!(state.within(Duration::ZERO).is_none());
    state.optimizing = true;
    assert!(state.within(COOLDOWN).is_none());
}
