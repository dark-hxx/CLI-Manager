//! V2 精工分析台原生 GPUI Canvas 图表组件（纯几何 PathBuilder/paint_quad 绘制，自适应浅/深色主题）。
use super::aggregate::{
    Granularity, HeatmapCell, HourBucket, TrendBucket, compact_count, cost_label,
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
    pub teal: u32,
    pub green: u32,
    pub purple: u32,
    pub rose: u32,
    pub pink: u32,
    pub tooltip_bg: u32,
    pub tooltip_fg: u32,
    pub tooltip_sub: u32,
    pub bar_idle: u32,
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
                teal: 0x0d9488,
                green: 0x16a34a,
                purple: 0x7c3aed,
                rose: 0xe11d48,
                pink: 0xdb2777,
                tooltip_bg: 0x0f172a,
                tooltip_fg: 0xf8fafc,
                tooltip_sub: 0x94a3b8,
                bar_idle: 0xdde4ee,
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
                teal: 0x14b8a6,
                green: 0x34d399,
                purple: 0xa855f7,
                rose: 0xfb7185,
                pink: 0xf472b6,
                tooltip_bg: mix(p.bg, p.text, 13),
                tooltip_fg: 0xf3f5f8,
                tooltip_sub: 0x9aa4b2,
                bar_idle: mix(p.bg, p.text, 11),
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

    /// Token 分项配色，顺序与 `tokens` 一致：输入、输出、缓存读、缓存写。
    /// 蓝色保留给总量，琥珀色保留给费用。
    pub(super) fn parts(self) -> [u32; 4] {
        [self.purple, self.green, self.teal, self.pink]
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

pub(super) fn sparkline(values: Vec<f64>, color: u32) -> Div {
    let peak = values.iter().copied().fold(0.0_f64, f64::max);
    let max = peak.max(1.0);
    // 没有数据时只画淡色基线。
    let ink = if peak > 0. { 0xff } else { 0x40 };
    div().relative().h(px(28.)).w_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if values.len() < 2 {
                    return;
                }
                let w = f32::from(bounds.size.width);
                let h = (f32::from(bounds.size.height) - 4.).max(1.);
                let step = w / (values.len() - 1) as f32;
                let pts: Vec<_> = values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let y = h * (1. - (*v / max).clamp(0., 1.) as f32) + 2.;
                        bounds.origin + point(px(i as f32 * step), px(y))
                    })
                    .collect();

                let mut fill = PathBuilder::fill();
                fill.move_to(bounds.origin + point(px(0.), px(h + 2.)));
                for &pt in &pts {
                    fill.line_to(pt);
                }
                fill.line_to(bounds.origin + point(px(w), px(h + 2.)));
                fill.close();
                if let Ok(path) = fill.build() {
                    window.paint_path(path, color_alpha(color, 0x26));
                }

                let mut stroke = PathBuilder::stroke(px(1.75));
                for (i, &pt) in pts.iter().enumerate() {
                    if i == 0 {
                        stroke.move_to(pt);
                    } else {
                        stroke.line_to(pt);
                    }
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, color_alpha(color, ink));
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

#[derive(Clone, Copy)]
pub(super) struct TrendVisibility {
    pub total: bool,
    pub cost: bool,
    pub input: bool,
    pub output: bool,
    pub cache_write: bool,
    pub cache_read: bool,
}

impl Default for TrendVisibility {
    fn default() -> Self {
        Self {
            total: true,
            cost: true,
            input: false,
            output: false,
            cache_write: false,
            cache_read: false,
        }
    }
}

/// 取整刻度上限：四等分后的步长取 1/1.5/2/2.5/3/4/5/6/7.5/8 × 10^k。
fn nice_ceiling(max: f64, min_step: f64) -> f64 {
    let raw = (max / 4.).max(min_step);
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1., 1.5, 2., 2.5, 3., 4., 5., 6., 7.5, 8., 10.]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw * (1. - 1e-9))
        .unwrap_or(raw);
    // Token 是整数，小数步长向上取整。
    let step = if min_step >= 1. { step.ceil() } else { step };
    step * 4.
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

const PLOT_HEIGHT: f32 = 236.;
const PLOT_PAD: f32 = 7.;
const E14: f64 = 1e14;

fn axis_ticks(labels: [String; 5], right_align: bool, width: f32, color: u32) -> Div {
    let h = PLOT_HEIGHT - PLOT_PAD * 2.;
    div()
        .relative()
        .w(px(width))
        .h_full()
        .flex_none()
        .children(labels.into_iter().enumerate().map(move |(i, label)| {
            row()
                .absolute()
                .left_0()
                .right_0()
                .top(px(PLOT_PAD + h * i as f32 / 4. - 8.))
                .h(px(16.))
                .when(right_align, |d| d.justify_end())
                .child(text(label, 10.5, color).whitespace_nowrap())
        }))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn trend_chart(
    trend: Vec<TrendBucket>,
    vis: TrendVisibility,
    focus_idx: Option<usize>,
    peak_idx: Option<usize>,
    unpriced_tokens: u64,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
    cx: &gpui::Context<crate::workspace::Workspace>,
) -> Div {
    if trend.is_empty() {
        return col()
            .h(px(PLOT_HEIGHT))
            .items_center()
            .justify_center()
            .child(text(
                lang.t("当前范围暂无趋势数据", "No trend data in this range"),
                12.,
                p.muted,
            ));
    }
    let n = trend.len();
    let part = cp.parts();
    // 绘制顺序：分项在下，总量在上。
    let series: Vec<(fn(&TrendBucket) -> u64, u32, f32)> = [
        (
            vis.input,
            (|b| b.tokens[0]) as fn(&TrendBucket) -> u64,
            part[0],
            1.5,
        ),
        (vis.output, |b| b.tokens[1], part[1], 1.5),
        (vis.cache_write, |b| b.tokens[3], part[3], 1.5),
        (vis.cache_read, |b| b.tokens[2], part[2], 1.5),
        (vis.total, |b| b.total_tokens, cp.blue, 2.2),
    ]
    .into_iter()
    .filter(|s| s.0)
    .map(|(_, get, color, width)| (get, color, width))
    .collect();
    let max_tok = series
        .iter()
        .flat_map(|(get, _, _)| trend.iter().map(get))
        .max()
        .unwrap_or(0);
    let top_tok = nice_ceiling(max_tok as f64, 1.);
    let max_cost = trend.iter().map(|b| b.cost_e14).max().unwrap_or(0) as f64 / E14;
    // 全部未定价时没有费用曲线可画，右轴一并隐藏。
    let show_cost = vis.cost && max_cost > 0.;
    let top_cost = nice_ceiling(max_cost, 1e-6);
    let ticks_left = std::array::from_fn(|i| {
        if series.is_empty() {
            String::new()
        } else {
            axis_count(top_tok * (4 - i) as f64 / 4.)
        }
    });
    let ticks_right =
        std::array::from_fn(|i| axis_usd(top_cost * (4 - i) as f64 / 4., top_cost / 4.));
    let frac = move |i: usize| {
        if n == 1 {
            0.5
        } else {
            i as f32 / (n - 1) as f32
        }
    };
    let labels: Vec<_> = axis_indices(n)
        .into_iter()
        .map(|i| (frac(i), trend[i].axis_label.clone()))
        .collect();
    let focus_idx = focus_idx.filter(|i| *i < n);
    let peak_idx = peak_idx.filter(|i| *i < n);

    let tooltip = focus_idx.map(|i| {
        let b = &trend[i];
        let at = frac(i);
        let kv = |color: Option<u32>, k: &str, v: String| {
            row()
                .gap(px(6.))
                .when_some(color, |r, c| {
                    r.child(div().size(px(6.)).rounded_full().bg(rgb(c)).flex_none())
                })
                .child(text(k, 10.5, cp.tooltip_sub).flex_1())
                .child(text(v, 10.5, cp.tooltip_fg).font_weight(FontWeight::SEMIBOLD))
        };
        let card = col()
            .w(px(178.))
            .p(px(10.))
            .rounded(px(10.))
            .bg(rgb(cp.tooltip_bg))
            .border_1()
            .border_color(if cp.light {
                rgba(0x33415555)
            } else {
                rgba(0xffffff24)
            })
            .shadow_md()
            .gap(px(4.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(b.title.clone(), 11.5, cp.tooltip_fg)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(peak_idx == Some(i), |r| {
                        r.child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(color_alpha(cp.blue, 0x38))
                                .child(
                                    text(lang.t("峰值", "Peak"), 10., 0x93c5fd)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        )
                    }),
            )
            .child(kv(
                Some(cp.blue),
                lang.t("总 Token", "Total"),
                compact_count(b.total_tokens),
            ))
            .children(
                [
                    (0, lang.t("输入", "Input")),
                    (1, lang.t("输出", "Output")),
                    (3, lang.t("缓存写", "Cache write")),
                    (2, lang.t("缓存读", "Cache read")),
                ]
                .into_iter()
                .map(|(k, label)| kv(Some(part[k]), label, compact_count(b.tokens[k]))),
            )
            .child(div().h(px(1.)).w_full().bg(rgba(0xffffff1a)).my(px(1.)))
            .child(kv(
                Some(cp.amber),
                lang.t("估算费用", "Est. cost"),
                cost_label(b.cost_e14, b.total_tokens, unpriced_tokens),
            ))
            .child(kv(None, lang.t("会话", "Sessions"), b.sessions.to_string()));
        // 提示框放在取值点的内侧，不遮挡当前数据。
        div()
            .absolute()
            .top(px(8.))
            .map(|d| {
                if at < 0.5 {
                    d.left(gpui::relative(at)).ml(px(14.))
                } else {
                    d.right(gpui::relative(1. - at)).mr(px(14.))
                }
            })
            .child(card)
    });

    let hits = (0..n).map(|i| {
        let half = if n == 1 { 0.5 } else { 0.5 / (n - 1) as f32 };
        let left = (frac(i) - half).max(0.);
        let right = (frac(i) + half).min(1.);
        div()
            .id(("trend-hit", i))
            .absolute()
            .top_0()
            .bottom_0()
            .left(gpui::relative(left))
            .w(gpui::relative(right - left))
            .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                ui.hover_usage_trend(i, *over, cx);
            }))
    });

    let plot = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width).max(1.);
            let h = (f32::from(bounds.size.height) - PLOT_PAD * 2.).max(1.);
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let x_of = |i: usize| w * frac(i);
            let y_of = |ratio: f64| PLOT_PAD + h * (1. - ratio.clamp(0., 1.) as f32);
            let dot = |window: &mut gpui::Window, x: f32, y: f32, r: f32, color: Rgba| {
                window.paint_quad(
                    gpui::fill(
                        gpui::Bounds::new(at(x - r, y - r), size(px(r * 2.), px(r * 2.))),
                        color,
                    )
                    .corner_radii(px(r)),
                );
            };
            let mark = |window: &mut gpui::Window, i: usize, y: f32, color: u32| {
                dot(window, x_of(i), y, 7., color_alpha(color, 0x33));
                dot(window, x_of(i), y, 4., rgb(color));
            };
            for i in 0..5 {
                let y = PLOT_PAD + h * (i as f32 / 4.);
                let mut g = PathBuilder::stroke(px(0.8));
                g.move_to(at(0., y));
                g.line_to(at(w, y));
                if let Ok(path) = g.build() {
                    window.paint_path(path, cp.grid);
                }
            }
            let y_tok = |v: u64| y_of(v as f64 / top_tok);
            let y_cost = |v: u128| y_of(v as f64 / E14 / top_cost);

            if vis.total && n > 1 {
                let mut fill = PathBuilder::fill();
                fill.move_to(at(0., PLOT_PAD + h));
                for (i, b) in trend.iter().enumerate() {
                    fill.line_to(at(x_of(i), y_tok(b.total_tokens)));
                }
                fill.line_to(at(w, PLOT_PAD + h));
                fill.close();
                if let Ok(path) = fill.build() {
                    let alpha = if cp.light { 0x1a } else { 0x2c };
                    window.paint_path(path, color_alpha(cp.blue, alpha));
                }
            }
            for &(get, color, width) in &series {
                if n == 1 {
                    mark(window, 0, y_tok(get(&trend[0])), color);
                    continue;
                }
                let mut line = PathBuilder::stroke(px(width));
                for (i, b) in trend.iter().enumerate() {
                    let pt = at(x_of(i), y_tok(get(b)));
                    if i == 0 {
                        line.move_to(pt);
                    } else {
                        line.line_to(pt);
                    }
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, rgb(color));
                }
            }

            // 右轴虚线：估算费用。
            if show_cost {
                let pts: Vec<_> = trend
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (x_of(i), y_cost(b.cost_e14)))
                    .collect();
                for (a, b) in dash_segments(&pts, 5., 4.) {
                    let mut dash = PathBuilder::stroke(px(1.75));
                    dash.move_to(at(a.0, a.1));
                    dash.line_to(at(b.0, b.1));
                    if let Ok(path) = dash.build() {
                        window.paint_path(path, rgb(cp.amber));
                    }
                }
            }

            if let Some(i) = focus_idx {
                let mut line = PathBuilder::stroke(px(1.));
                line.move_to(at(x_of(i), PLOT_PAD));
                line.line_to(at(x_of(i), PLOT_PAD + h));
                if let Ok(path) = line.build() {
                    window.paint_path(path, color_alpha(cp.blue, 0x66));
                }
                for &(get, color, _) in &series {
                    mark(window, i, y_tok(get(&trend[i])), color);
                }
                if show_cost {
                    mark(window, i, y_cost(trend[i].cost_e14), cp.amber);
                }
            } else if let Some(i) = peak_idx.filter(|_| vis.total) {
                mark(window, i, y_tok(trend[i].total_tokens), cp.blue);
            }
        },
    );

    col()
        .w_full()
        .gap(px(4.))
        .child(
            row()
                .w_full()
                .h(px(PLOT_HEIGHT))
                .items_stretch()
                .gap(px(8.))
                .child(axis_ticks(ticks_left, true, 40., p.muted))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(plot.absolute().inset_0())
                        .children(hits)
                        .children(tooltip),
                )
                // 没有费用轴时留出末端日期的半个宽度。
                .child(if show_cost {
                    axis_ticks(ticks_right, false, 46., p.muted)
                } else {
                    div().w(px(8.)).flex_none()
                }),
        )
        .child(
            div()
                .relative()
                .h(px(16.))
                .ml(px(48.))
                .mr(px(if show_cost { 54. } else { 16. }))
                .children(labels.into_iter().map(|(at, label)| {
                    row()
                        .absolute()
                        .top_0()
                        .left(gpui::relative(at))
                        .ml(px(-30.))
                        .w(px(60.))
                        .justify_center()
                        .child(text(label, 10.5, p.muted).whitespace_nowrap())
                })),
        )
}

type Pt = (f32, f32);

/// 沿整条折线按固定长度切虚线，点距很小或很大时线段长度都一致。
fn dash_segments(pts: &[Pt], on: f32, off: f32) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    let mut drawing = true;
    let mut left = on;
    for pair in pts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let point = |d: f32| (a.0 + (b.0 - a.0) * d / len, a.1 + (b.1 - a.1) * d / len);
        let mut done = 0.;
        while len - done > 0.01 {
            let take = left.min(len - done);
            if drawing {
                out.push((point(done), point(done + take)));
            }
            done += take;
            left -= take;
            if left <= 0.01 {
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    out
}

pub(super) fn donut_chart(
    parts: Vec<(u64, u32)>,
    center_value: String,
    center_label: String,
    cp: ChartPalette,
    p: Theme,
) -> Div {
    let total = parts.iter().map(|(n, _)| *n as f64).sum::<f64>();
    let parts = if total <= 0.0 {
        vec![(1, mix(cp.card, p.text, 10))]
    } else {
        parts
    };
    let total = parts.iter().map(|(n, _)| *n as f64).sum::<f64>();

    row()
        .relative()
        .size(px(142.))
        .flex_none()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let center = bounds.center();
                    let radius = 58.0_f32;
                    let gap = if parts.iter().filter(|(n, _)| *n > 0).count() > 1 {
                        0.06_f32
                    } else {
                        0.0
                    };
                    let mut start = -std::f32::consts::FRAC_PI_2;
                    for &(amount, color) in &parts {
                        if amount == 0 {
                            continue;
                        }
                        let full = std::f32::consts::TAU * (amount as f64 / total) as f32;
                        let sweep = (full - gap).max(0.03);
                        let steps = (sweep * 24.).ceil().max(4.) as usize;
                        let mut path = PathBuilder::stroke(px(12.));
                        for s in 0..=steps {
                            let angle = start + sweep * (s as f32 / steps as f32);
                            let pt =
                                center + point(px(angle.cos() * radius), px(angle.sin() * radius));
                            if s == 0 {
                                path.move_to(pt);
                            } else {
                                path.line_to(pt);
                            }
                        }
                        if let Ok(arc) = path.build() {
                            window.paint_path(arc, rgb(color));
                        }
                        start += full;
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(
            col()
                .items_center()
                .gap(px(2.))
                .child(text(center_value, 18., p.text).font_weight(FontWeight::BOLD))
                .child(text(center_label, 10.5, p.muted)),
        )
}

pub(super) fn hourly_bars(
    hours: &[HourBucket; 24],
    peak: Option<usize>,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
) -> Div {
    let metric = |h: &HourBucket| h.messages.max(usize::from(h.tokens > 0)) as u64;
    let max_val = hours.iter().map(metric).max().unwrap_or(0).max(1);

    col()
        .w_full()
        .flex_1()
        .gap(px(6.))
        .child(
            row()
                .w_full()
                .flex_1()
                .min_h(px(128.))
                .items_stretch()
                .gap(px(4.))
                .children((0..24).map(|i| {
                    let h = hours[i];
                    let val = metric(&h);
                    let tip = format!(
                        "{i:02}:00 · {} {} · {} Token",
                        h.messages,
                        lang.t("条消息", "messages"),
                        compact_count(h.tokens)
                    );
                    let bar = div().w_full().rounded_t(px(4.)).map(|b| {
                        if val == 0 {
                            // 零值只留一条基线，与真实数据区分。
                            b.h(px(3.)).rounded(px(1.5)).bg(rgb(cp.bar_idle))
                        } else {
                            let ratio = (val as f32 / max_val as f32).clamp(0.06, 1.0);
                            b.h(gpui::relative(ratio)).bg(rgb(if peak == Some(i) {
                                cp.blue
                            } else {
                                mix(cp.card, cp.blue, if cp.light { 45 } else { 55 })
                            }))
                        }
                    });
                    col()
                        .id(("hour-bar", i))
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .tooltip(p.tip(tip))
                        .child(bar)
                })),
        )
        .child(
            row()
                .w_full()
                .h(px(16.))
                .gap(px(4.))
                .children((0..24).map(|i| {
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
                })),
        )
}

/// 日粒度热力图的列数（按周一对齐）；超过此宽度时需要独占一行。
pub(super) fn heatmap_weeks(cells: &[HeatmapCell]) -> usize {
    (cells.first().map_or(0, |c| c.weekday_idx) + cells.len())
        .div_ceil(7)
        .max(1)
}

pub(super) fn heatmap_grid(
    cells: &[HeatmapCell],
    granularity: Granularity,
    selected: Option<i64>,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
    cx: &gpui::Context<crate::workspace::Workspace>,
) -> Div {
    let block = |idx: usize, radius: f32| {
        let cell = &cells[idx];
        let ms = cell.start_ms;
        let tip = format!(
            "{} · {} {} · {} {} · {} Token",
            cell.title,
            cell.sessions,
            lang.t("会话", "sessions"),
            cell.messages,
            lang.t("消息", "msgs"),
            compact_count(cell.tokens)
        );
        col()
            .id(("heat", idx))
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .cursor_pointer()
            .bg(rgb(cp.heat[usize::from(cell.level).min(4)]))
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.border_color(color_alpha(cp.blue, 0x99)))
            .when(selected == Some(ms), |d| {
                d.border_2()
                    .border_color(rgb(if cp.light { 0x0f172a } else { 0xf8fafc }))
            })
            .tooltip(p.tip(tip))
            .on_click(cx.listener(move |ui, _, _, cx| ui.select_heatmap_bucket(ms, cx)))
    };
    let ink = |idx: usize| {
        if cells[idx].level >= 3 {
            0xffffff
        } else if cp.light {
            0x334155
        } else {
            p.sub
        }
    };

    if granularity == Granularity::Hour {
        return col()
            .w_full()
            .flex_1()
            .gap(px(5.))
            .children((0..cells.len()).step_by(12).map(|start| {
                row()
                    .w_full()
                    .flex_1()
                    .min_h(px(52.))
                    .items_stretch()
                    .gap(px(5.))
                    .children(
                        (start..(start + 12).min(cells.len())).map(|i| {
                            block(i, 6.).child(text(cells[i].label.clone(), 10.5, ink(i)))
                        }),
                    )
            }));
    }

    if cells.len() <= 7 {
        return row()
            .w_full()
            .flex_1()
            .min_h(px(110.))
            .items_stretch()
            .gap(px(6.))
            .children((0..cells.len()).map(|i| {
                let day = cells[i].title.rsplit(' ').next().unwrap_or_default();
                block(i, 9.)
                    .gap(px(3.))
                    .child(text(day, 11.5, ink(i)).font_weight(FontWeight::SEMIBOLD))
                    .child(text(cells[i].label.clone(), 10., ink(i)))
            }));
    }

    let offset = cells[0].weekday_idx;
    let weeks = heatmap_weeks(cells);
    let at = |slot: usize| slot.checked_sub(offset).filter(|i| *i < cells.len());
    let names = if lang == Language::Chinese {
        ["一", "二", "三", "四", "五", "六", "日"]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    };

    // 一个月左右：日历排布，横向为星期，格内直接标日期。
    if weeks <= 6 {
        return col()
            .w_full()
            .flex_1()
            .gap(px(4.))
            .child(row().w_full().gap(px(4.)).children(names.map(|n| {
                row()
                    .flex_1()
                    .min_w_0()
                    .justify_center()
                    .child(text(n, 10., p.muted))
            })))
            .children((0..weeks).map(|week| {
                row()
                    .w_full()
                    .flex_1()
                    .min_h(px(20.))
                    .items_stretch()
                    .gap(px(4.))
                    .children((0..7).map(|day| match at(week * 7 + day) {
                        Some(i) => {
                            let label = cells[i].label.rsplit('/').next().unwrap_or_default();
                            block(i, 5.)
                                .child(text(label, 10., ink(i)))
                                .into_any_element()
                        }
                        None => div().flex_1().min_w_0().into_any_element(),
                    }))
            }));
    }

    // 更长的范围：7 行 × N 周，列宽随卡片均分，显示全部周。
    const LABEL: f32 = 30.;
    let gap = if weeks > 30 { 3. } else { 4. };
    let months: Vec<(usize, String)> = (0..weeks)
        .filter_map(|week| {
            (0..7)
                .filter_map(|day| at(week * 7 + day))
                .find_map(|i| cells[i].month_label.clone())
                .map(|label| (week, label))
        })
        .collect();
    // 首月只剩一两周时，标签会与下个月重叠，省略首个。
    let crowded = matches!(months.as_slice(), [a, b, ..] if (b.0 - a.0) * 40 < weeks * 3);
    let width = (weeks as f32 * 30.).max(200.);
    col()
        .w_full()
        .max_w(px(LABEL + width))
        .gap(px(gap))
        .children((0..7).map(|day| {
            row()
                .w_full()
                .h(px(15.))
                .items_stretch()
                .gap(px(gap))
                .child(
                    row()
                        .w(px(LABEL - gap))
                        .flex_none()
                        .when(day % 2 == 0, |d| d.child(text(names[day], 10., p.muted))),
                )
                .children((0..weeks).map(|week| match at(week * 7 + day) {
                    Some(i) => block(i, 3.).into_any_element(),
                    None => div().flex_1().min_w_0().into_any_element(),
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
        assert_eq!(nice_ceiling(357_300_000., 1.), 400_000_000.);
        assert_eq!(nice_ceiling(0., 1.), 4.);
        assert_eq!(nice_ceiling(5., 1.), 8.);
        assert_eq!(axis_count(150_000_000.), "150M");
        assert_eq!(axis_count(1_500.), "1.5K");
        let top = nice_ceiling(0.031, 1e-6);
        assert!((top - 0.032).abs() < 1e-9);
        assert_eq!(axis_usd(top, top / 4.), "$0.032");
        assert_eq!(axis_usd(top / 4., top / 4.), "$0.008");
        assert_eq!(axis_usd(0., top / 4.), "$0");
        assert_eq!(axis_indices(7), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(axis_indices(24), [0, 4, 8, 12, 16, 20, 23]);
        assert_eq!(axis_indices(31), [0, 5, 10, 15, 20, 25, 30]);
        assert_eq!(axis_indices(14), [0, 3, 6, 9, 12]);
    }

    #[test]
    fn dashes_keep_their_length_across_points() {
        let pts: Vec<_> = (0..=100).map(|x| (x as f32, 0.)).collect();
        let total: f32 = dash_segments(&pts, 5., 5.)
            .iter()
            .map(|(a, b)| b.0 - a.0)
            .sum();
        assert!((total - 50.).abs() < 0.1);
        assert!(dash_segments(&[(1., 1.)], 5., 5.).is_empty());
    }
}
