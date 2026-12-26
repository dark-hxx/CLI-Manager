//! 统计页图表：单轴趋势图、24 小时分布与逐日热力图，自适应浅/深色主题。
use super::aggregate::{
    HourBucket, Metric, Span, Totals, TrendBucket, TrendUnit, calc_heat_level, compact_count,
    cost_label, format_pct, month_short,
};
use crate::{
    model::Language,
    settings::mix,
    style::{Theme, col, icon, row, text},
};
use gpui::{
    BoxShadow, Div, ElementId, FontWeight, PathBuilder, Rgba, Stateful, canvas, div, point,
    prelude::*, px, rgb, rgba, size,
};

#[derive(Clone, Copy)]
pub(super) struct ChartPalette {
    pub light: bool,
    pub canvas: u32,
    pub card: u32,
    pub slot: u32,
    pub hover: u32,
    /// 分段控件的选中底色，需明显亮于 `slot`。
    pub pill: u32,
    pub border: Rgba,
    pub divider: Rgba,
    pub grid: Rgba,
    pub blue: u32,
    pub amber: u32,
    pub rose: u32,
    /// Token 分项配色，顺序与 `tokens` 一致：输入、输出、缓存读、缓存写。
    /// 按构成条的相邻顺序校验过色弱区分度和底色对比度，蓝色留给主指标。
    pub parts: [u32; 4],
    pub tooltip_bg: u32,
    pub heat: [u32; 5],
}

impl ChartPalette {
    pub(super) fn from_theme(p: Theme) -> Self {
        let light = p.light_surface();
        if light {
            let canvas = if p.bg >= 0xfafafa { 0xf4f6fa } else { p.bg };
            Self {
                light,
                canvas,
                card: 0xffffff,
                slot: mix(canvas, 0x0f172a, 5),
                hover: mix(0xffffff, 0x2563eb, 5),
                pill: 0xffffff,
                border: rgba(0x0f172a14),
                divider: rgba(0x0f172a0f),
                grid: rgba(0x94a3b82e),
                blue: 0x2563eb,
                amber: 0xd97706,
                rose: 0xe11d48,
                parts: [0x7c3aed, 0xdb2777, 0x0d9488, 0xd97706],
                tooltip_bg: 0xffffff,
                heat: [0xedf1f7, 0xdbeafe, 0x93c5fd, 0x3b82f6, 0x1d4ed8],
            }
        } else {
            Self {
                light,
                canvas: p.bg,
                card: mix(p.bg, p.text, 5),
                slot: mix(p.bg, p.text, 9),
                hover: mix(p.bg, p.text, 8),
                pill: mix(p.bg, p.text, 20),
                border: rgba(0xffffff14),
                divider: rgba(0xffffff0f),
                grid: rgba(0x94a3b822),
                blue: 0x3b82f6,
                amber: 0xf59e0b,
                rose: 0xfb7185,
                parts: [0x9887ef, 0xe24d8b, 0x00a888, 0xd28e05],
                tooltip_bg: mix(p.bg, p.text, 13),
                heat: [
                    mix(p.bg, p.text, 11),
                    0x1e3a5f,
                    0x1d4ed8,
                    0x2563eb,
                    0x60a5fa,
                ],
            }
        }
    }

    pub(super) fn card_shadows(self) -> Vec<BoxShadow> {
        if self.light {
            vec![
                BoxShadow {
                    color: rgba(0x0f172a0a).into(),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                },
                BoxShadow {
                    color: rgba(0x0f172a0a).into(),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(16.),
                    spread_radius: px(-4.),
                    inset: false,
                },
            ]
        } else {
            vec![BoxShadow {
                color: rgba(0xffffff0a).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            }]
        }
    }

    /// 行内次要操作：单色图标，悬停时才出现底色。
    pub(super) fn ghost(
        self,
        id: impl Into<ElementId>,
        path: &'static str,
        side: f32,
        p: Theme,
    ) -> Stateful<Div> {
        row()
            .id(id)
            .size(px(side))
            .flex_none()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(self.slot)))
            .active(move |s| s.bg(rgb(mix(self.slot, p.text, 8))))
            .child(icon(path, (side * 0.55).round(), p.muted))
    }

    pub(super) fn card(self) -> Div {
        col()
            .min_w_0()
            .rounded(px(14.))
            .bg(rgb(self.card))
            .border_1()
            .border_color(self.border)
            .shadow(self.card_shadows())
    }
}

pub(super) fn color_alpha(hex: u32, alpha: u8) -> Rgba {
    rgba((hex << 8) | u32::from(alpha))
}

/// 指标在图表、提示框和指标格里的名称。
pub(super) fn metric_name(metric: Metric, lang: Language) -> &'static str {
    match metric {
        Metric::Cost => lang.t("估算费用", "Est. cost"),
        Metric::Tokens => lang.t("总 Token", "Total tokens"),
        Metric::Sessions => lang.t("会话数", "Sessions"),
        Metric::CacheHit => lang.t("缓存命中率", "Cache hit rate"),
    }
}

/// 指标的显示值；没有上下文 Token 时命中率显示「—」。
pub(super) fn metric_label(totals: &Totals, metric: Metric, unpriced_tokens: u64) -> String {
    match metric {
        Metric::Cost => cost_label(totals.cost_e14, totals.total_tokens(), unpriced_tokens),
        Metric::Tokens => compact_count(totals.total_tokens()),
        Metric::Sessions => totals.sessions.to_string(),
        Metric::CacheHit => totals.value(metric).map_or_else(|| "—".into(), format_pct),
    }
}

/// 坐标轴顶值与分段数：步长只取 1、2、2.5、5 的整十倍，最多五段。
fn nice_scale(max: f64, min_step: f64) -> (f64, usize) {
    let raw = (max / 5.).max(min_step);
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|m| m * mag)
        // Token 与会话数是整数，不用小数步长。
        .filter(|s| min_step < 1. || s.fract() == 0.)
        .find(|s| *s >= raw * (1. - 1e-9))
        .unwrap_or(raw);
    let parts = ((max / step - 1e-9).ceil() as usize).clamp(2, 5);
    (step * parts as f64, parts)
}

fn trim_zeros(value: String) -> String {
    if value.contains('.') {
        value.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        value
    }
}

fn axis_count(value: f64) -> String {
    let (n, unit) = if value >= 1e9 {
        (value / 1e9, "B")
    } else if value >= 1e6 {
        (value / 1e6, "M")
    } else if value >= 1e3 {
        (value / 1e3, "K")
    } else {
        (value, "")
    };
    format!("{}{unit}", trim_zeros(format!("{n:.2}")))
}

/// 同一条费用轴使用一致的小数位数。
fn axis_usd(value: f64, step: f64) -> String {
    if value <= 0. {
        return "$0".into();
    }
    if step >= 1000. {
        return format!("${}", axis_count(value));
    }
    let digits = (0..6)
        .find(|d| {
            let scaled = step * 10f64.powi(*d);
            (scaled - scaled.round()).abs() < 1e-6
        })
        .unwrap_or(6) as usize;
    format!("${value:.digits$}")
}

/// 横轴标签位置：首项必有，间距相等；末项离前一项过近时省略。
fn axis_indices(n: usize) -> Vec<usize> {
    if n <= 8 {
        return (0..n).collect();
    }
    let step = (n - 1).div_ceil(6);
    let mut out: Vec<_> = (0..n).step_by(step).collect();
    let gap = n - 1 - out.last().copied().unwrap_or(0);
    if gap * 10 >= step * 6 {
        out.push(n - 1);
    }
    out
}

const PLOT_HEIGHT: f32 = 190.;
const PLOT_PAD: f32 = 7.;
const AXIS_WIDTH: f32 = 44.;

fn axis_ticks(labels: Vec<String>, color: u32) -> Div {
    let h = PLOT_HEIGHT - PLOT_PAD * 2.;
    let parts = labels.len().saturating_sub(1).max(1) as f32;
    div()
        .relative()
        .w(px(AXIS_WIDTH))
        .h_full()
        .flex_none()
        .children(labels.into_iter().enumerate().map(move |(i, label)| {
            row()
                .absolute()
                .left_0()
                .right_0()
                .top(px(PLOT_PAD + h * i as f32 / parts - 8.))
                .h(px(16.))
                .justify_end()
                .child(text(label, 10.5, color).whitespace_nowrap())
        }))
}

/// 趋势图只画当前指标：费用、Token、会话用柱，命中率用折线，始终一条纵轴。
#[allow(clippy::too_many_arguments)]
pub(super) fn trend_chart(
    trend: &[TrendBucket],
    unit: TrendUnit,
    metric: Metric,
    focus: Option<usize>,
    selected: Option<Span>,
    unpriced_tokens: u64,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
    cx: &gpui::Context<crate::workspace::Workspace>,
) -> Div {
    let n = trend.len();
    let values: Vec<Option<f64>> = trend.iter().map(|b| b.totals.value(metric)).collect();
    let peak = values.iter().flatten().copied().fold(0., f64::max);
    let (top, parts) = match metric {
        Metric::Cost => nice_scale(peak, 1e-6),
        Metric::Tokens | Metric::Sessions => nice_scale(peak, 1.),
        Metric::CacheHit => (100., 4),
    };
    let step = top / parts as f64;
    let ticks = (0..=parts)
        .rev()
        .map(|i| match metric {
            Metric::Cost => axis_usd(step * i as f64, step),
            Metric::Tokens | Metric::Sessions => axis_count(step * i as f64),
            Metric::CacheHit => format!("{:.0}%", step * i as f64),
        })
        .collect();
    let focus = focus.filter(|i| *i < n);
    // 从热力图选中某一天时，趋势图上没有同样的时段，标出它所在的那根柱子。
    let picked = selected.and_then(|(from, _)| {
        trend
            .iter()
            .position(|b| (b.span.0..b.span.1).contains(&from))
    });
    let center = move |i: usize| (i as f32 + 0.5) / n.max(1) as f32;
    let line = metric == Metric::CacheHit;

    let columns = trend
        .iter()
        .zip(&values)
        .enumerate()
        .map(|(i, (b, value))| {
            let span = b.span;
            let ratio = (value.unwrap_or(0.) / top).clamp(0., 1.) as f32;
            let bright = picked.is_none_or(|at| at == i);
            let color = if bright {
                cp.blue
            } else {
                mix(cp.card, cp.blue, if cp.light { 34 } else { 40 })
            };
            col()
                .id(("trend-col", i))
                .flex_1()
                .min_w_0()
                .h_full()
                .py(px(PLOT_PAD))
                .justify_end()
                .items_center()
                .cursor_pointer()
                .when(focus == Some(i) || line && picked == Some(i), |d| {
                    d.bg(color_alpha(p.text, 0x0c))
                })
                .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                    ui.hover_usage_trend(i, *over, cx);
                }))
                .on_click(cx.listener(move |ui, _, _, cx| ui.select_usage_span(span, cx)))
                .when(!line && ratio > 0., |d| {
                    d.child(
                        div()
                            .w(gpui::relative(0.64))
                            .max_w(px(24.))
                            .h(gpui::relative(ratio))
                            .min_h(px(2.))
                            .rounded_t(px(if ratio * PLOT_HEIGHT > 8. { 4. } else { 1. }))
                            .bg(rgb(color)),
                    )
                })
        });

    let marks = values.clone();
    let grid = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let h = f32::from(bounds.size.height) - PLOT_PAD * 2.;
            for i in 0..=parts {
                let y = (PLOT_PAD + h * i as f32 / parts as f32).round();
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        bounds.origin + point(px(0.), px(y)),
                        size(bounds.size.width, px(1.)),
                    ),
                    cp.grid,
                ));
            }
        },
    );
    let curve = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height) - PLOT_PAD * 2.;
            let at = |i: usize, v: f64| {
                let y = PLOT_PAD + h * (1. - (v / top).clamp(0., 1.) as f32);
                bounds.origin + point(px(w * center(i)), px(y))
            };
            // 没有数据的时段断开，不把空闲画成 0%。
            let mut path = PathBuilder::stroke(px(2.));
            for (i, value) in marks.iter().enumerate() {
                let Some(v) = *value else { continue };
                if i > 0 && marks[i - 1].is_some() {
                    path.line_to(at(i, v));
                } else {
                    path.move_to(at(i, v));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(cp.blue));
            }
            for (i, value) in marks.iter().enumerate() {
                let Some(v) = *value else { continue };
                let lonely = (i == 0 || marks[i - 1].is_none())
                    && marks.get(i + 1).is_none_or(Option::is_none);
                let strong = focus == Some(i) || picked == Some(i);
                if !(lonely || strong || marks.len() <= 31) {
                    continue;
                }
                // 数据点外留一圈卡片底色，与折线分开。
                for (r, color) in [
                    (if strong { 6. } else { 4.5 }, cp.card),
                    (if strong { 4.5 } else { 3. }, cp.blue),
                ] {
                    let origin = at(i, v) - point(px(r), px(r));
                    window.paint_quad(
                        gpui::fill(
                            gpui::Bounds::new(origin, size(px(r * 2.), px(r * 2.))),
                            rgb(color),
                        )
                        .corner_radii(px(r)),
                    );
                }
            }
        },
    );

    let tooltip = focus.map(|i| {
        let b = &trend[i];
        let at = center(i);
        let rest = [
            Metric::Cost,
            Metric::Tokens,
            Metric::Sessions,
            Metric::CacheHit,
        ]
        .into_iter()
        .filter(|m| *m != metric);
        let card = col()
            .w(px(158.))
            .px(px(11.))
            .py(px(9.))
            .rounded(px(10.))
            .bg(rgb(cp.tooltip_bg))
            .border_1()
            .border_color(color_alpha(p.text, 0x24))
            .shadow_lg()
            .gap(px(3.))
            .child(text(b.title.clone(), 11., p.sub))
            .child(
                text(
                    metric_label(&b.totals, metric, unpriced_tokens),
                    17.,
                    p.text,
                )
                .font_weight(FontWeight::BOLD),
            )
            .child(div().h(px(1.)).w_full().bg(cp.divider).my(px(2.)))
            .children(rest.map(|m| {
                row()
                    .gap(px(6.))
                    .child(text(metric_name(m, lang), 10.5, p.sub).flex_1())
                    .child(
                        text(metric_label(&b.totals, m, unpriced_tokens), 11., p.text)
                            .font_weight(FontWeight::MEDIUM),
                    )
            }));
        // 提示框放在取值点的内侧，不遮挡当前数据。
        div()
            .absolute()
            .top(px(4.))
            .map(|d| {
                if at < 0.5 {
                    d.left(gpui::relative(at)).ml(px(18.))
                } else {
                    d.right(gpui::relative(1. - at)).mr(px(18.))
                }
            })
            .child(card)
    });

    let labels = axis_indices(n).into_iter().map(|i| {
        // 小时刻度每 4 小时一个，不为末尾的 23 点破例。
        let skip = unit == TrendUnit::Hour && i % 4 != 0;
        row()
            .absolute()
            .top_0()
            .left(gpui::relative(center(i)))
            .ml(px(-30.))
            .w(px(60.))
            .justify_center()
            .when(!skip, |d| {
                d.child(text(trend[i].axis_label.clone(), 10.5, p.muted).whitespace_nowrap())
            })
    });

    col()
        .w_full()
        .gap(px(4.))
        .child(
            row()
                .w_full()
                .h(px(PLOT_HEIGHT))
                .items_stretch()
                .gap(px(8.))
                .child(axis_ticks(ticks, p.muted))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(grid.absolute().inset_0())
                        .child(row().absolute().inset_0().items_stretch().children(columns))
                        .when(line, |d| d.child(curve.absolute().inset_0()))
                        .children(tooltip),
                ),
        )
        .child(
            div()
                .relative()
                .h(px(16.))
                .ml(px(AXIS_WIDTH + 8.))
                .children(labels),
        )
}

/// 24 小时活跃度：按请求次数，来源没有逐次记录时退回会话数。
pub(super) fn hourly_bars(
    hours: &[HourBucket; 24],
    peak: Option<usize>,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
) -> Div {
    let measured = hours.iter().any(|h| h.requests > 0);
    let metric = |h: &HourBucket| if measured { h.requests } else { h.sessions };
    let max = hours.iter().map(metric).max().unwrap_or(0).max(1);

    col()
        .w_full()
        .gap(px(6.))
        .child(
            row()
                .w_full()
                .h(px(84.))
                .items_stretch()
                .border_b_1()
                .border_color(cp.divider)
                .children((0..24).map(|i| {
                    let h = hours[i];
                    let val = metric(&h);
                    let tip = format!(
                        "{i:02}:00–{:02}:00\n{} {} · {} {} · {} Token",
                        i + 1,
                        h.requests,
                        lang.t("次请求", "requests"),
                        h.sessions,
                        lang.t("个会话", "sessions"),
                        compact_count(h.tokens)
                    );
                    col()
                        .id(("hour-bar", i))
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .items_center()
                        .hover(move |s| s.bg(color_alpha(p.text, 0x0c)))
                        .tooltip(p.tip(tip))
                        .when(val > 0, |d| {
                            d.child(
                                div()
                                    .w(gpui::relative(0.64))
                                    .max_w(px(24.))
                                    .min_h(px(3.))
                                    .h(gpui::relative(val as f32 / max as f32))
                                    .rounded_t(px(3.))
                                    .bg(rgb(if peak == Some(i) {
                                        cp.blue
                                    } else {
                                        mix(cp.card, cp.blue, if cp.light { 45 } else { 55 })
                                    })),
                            )
                        })
                })),
        )
        .child(row().w_full().h(px(16.)).children((0..24).map(|i| {
            row()
                .flex_1()
                .min_w_0()
                .justify_center()
                .when(i % 4 == 0, |d| {
                    d.child(
                        text(format!("{i:02}"), 10.5, p.muted)
                            .flex_none()
                            .whitespace_nowrap(),
                    )
                })
        })))
}

/// 逐日热力图：7 行 × N 周，周一对齐，列宽随卡片均分。
#[allow(clippy::too_many_arguments)]
pub(super) fn heatmap_grid(
    days: &[TrendBucket],
    metric: Metric,
    selected: Option<Span>,
    unpriced_tokens: u64,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
    cx: &gpui::Context<crate::workspace::Workspace>,
) -> Div {
    let Some(first) = days.first() else {
        return col();
    };
    let offset = first.date.weekday().to_monday_zero_offset() as usize;
    let weeks = (offset + days.len()).div_ceil(7);
    let at = |slot: usize| slot.checked_sub(offset).filter(|i| *i < days.len());
    let value = |b: &TrendBucket| b.totals.value(metric).unwrap_or(0.);
    let max = days.iter().map(value).fold(0., f64::max);
    // 边框会垫高弹性基准，统一基准后空位、普通格和选中格才等宽。
    let basis = px(4.);
    let cell = |i: usize| {
        let day = &days[i];
        let span = day.span;
        let level = calc_heat_level(value(day), max);
        let tip = format!(
            "{}\n{} · {} Token · {} {}",
            day.title,
            metric_label(&day.totals, Metric::Cost, unpriced_tokens),
            metric_label(&day.totals, Metric::Tokens, unpriced_tokens),
            day.totals.sessions,
            lang.t("个会话", "sessions"),
        );
        div()
            .id(("heat", i))
            .flex_1()
            .flex_basis(basis)
            .min_w_0()
            .rounded(px(3.))
            .cursor_pointer()
            .bg(rgb(cp.heat[usize::from(level).min(4)]))
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.border_color(color_alpha(cp.blue, 0x99)))
            .when(selected == Some(span), |d| {
                d.border_2()
                    .border_color(rgb(if cp.light { 0x0f172a } else { 0xf8fafc }))
            })
            .tooltip(p.tip(tip))
            .on_click(cx.listener(move |ui, _, _, cx| ui.select_usage_span(span, cx)))
    };
    let names = if lang == Language::Chinese {
        ["一", "二", "三", "四", "五", "六", "日"]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    };
    const LABEL: f32 = 30.;
    let dense = weeks > 30;
    let gap = if dense { 3. } else { 4. };
    let months: Vec<(usize, String)> = days
        .iter()
        .enumerate()
        .filter(|(i, d)| *i == 0 || d.date.day() == 1)
        .map(|(i, d)| ((offset + i) / 7, month_short(d.date, lang)))
        .collect();
    // 首月只剩一两周时，标签会与下个月重叠，省略首个。
    let crowded = matches!(months.as_slice(), [a, b, ..] if (b.0 - a.0) * 40 < weeks * 3);
    col()
        .w_full()
        .max_w(px(LABEL + (weeks as f32 * 30.).max(200.)))
        .gap(px(gap))
        .children((0..7).map(|day| {
            row()
                .w_full()
                .h(px(if dense { 12. } else { 15. }))
                .items_stretch()
                .gap(px(gap))
                .child(
                    row()
                        .w(px(LABEL - gap))
                        .flex_none()
                        .when(day % 2 == 0, |d| d.child(text(names[day], 10., p.muted))),
                )
                .children((0..weeks).map(|week| {
                    match at(week * 7 + day) {
                        Some(i) => cell(i).into_any_element(),
                        None => div()
                            .flex_1()
                            .flex_basis(basis)
                            .min_w_0()
                            .into_any_element(),
                    }
                }))
        }))
        .child(
            div().relative().h(px(14.)).ml(px(LABEL)).children(
                months
                    .into_iter()
                    .skip(usize::from(crowded))
                    .map(|(week, label)| {
                        div()
                            .absolute()
                            .top_0()
                            .left(gpui::relative(week as f32 / weeks as f32))
                            .child(text(label, 10., p.muted).whitespace_nowrap())
                    }),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_uses_round_steps_and_even_labels() {
        assert_eq!(nice_scale(357_300_000., 1.), (400_000_000., 4));
        assert_eq!(nice_scale(28.35, 1e-6), (30., 3));
        assert_eq!(nice_scale(30., 1e-6), (30., 3));
        assert_eq!(nice_scale(11.9, 1e-6), (12.5, 5));
        // 整数指标不出现 2.5 这样的刻度。
        assert_eq!(nice_scale(12., 1.), (15., 3));
        assert_eq!(nice_scale(5., 1.), (5., 5));
        assert_eq!(nice_scale(0., 1.), (2., 2));
        assert_eq!(axis_count(150_000_000.), "150M");
        assert_eq!(axis_count(1_500.), "1.5K");
        let (top, parts) = nice_scale(0.031, 1e-6);
        assert!((top - 0.04).abs() < 1e-9 && parts == 4);
        assert_eq!(axis_usd(0.04, 0.01), "$0.04");
        assert_eq!(axis_usd(7.5, 2.5), "$7.5");
        assert_eq!(axis_usd(0., 0.01), "$0");
        assert_eq!(axis_indices(7), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(axis_indices(24), [0, 4, 8, 12, 16, 20, 23]);
        assert_eq!(axis_indices(31), [0, 5, 10, 15, 20, 25, 30]);
        assert_eq!(axis_indices(14), [0, 3, 6, 9, 12]);
    }
}
