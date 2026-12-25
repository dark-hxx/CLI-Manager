//! V2 精工分析台原生 GPUI Canvas 图表组件（纯几何 PathBuilder/paint_quad 绘制，自适应浅/深色主题）。
use super::aggregate::{Granularity, HeatmapCell, HourBucket, TrendBucket, compact_count};
use crate::{
    model::Language,
    pricing::Pricing,
    settings::mix,
    style::{Theme, col, row, text},
};
use gpui::{
    BoxShadow, Div, FontWeight, PathBuilder, Rgba, canvas, div, point, prelude::*, px, rgb, rgba,
    size,
};

#[derive(Clone, Copy)]
pub(super) struct ChartPalette {
    pub light: bool,
    pub canvas: u32,
    pub card: u32,
    pub slot: u32,
    pub border: Rgba,
    pub divider: Rgba,
    pub grid: Rgba,
    pub blue: u32,
    pub amber: u32,
    pub teal: u32,
    pub green: u32,
    pub purple: u32,
    pub rose: u32,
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
            Self {
                light,
                canvas: if p.bg >= 0xfafafa { 0xf4f6fa } else { p.bg },
                card: 0xffffff,
                slot: mix(p.bg, p.text, 6),
                border: rgba(0x0f172a14),
                divider: rgba(0x0f172a0f),
                grid: rgba(0x94a3b82e),
                blue: 0x2563eb,
                amber: 0xd97706,
                teal: 0x0d9488,
                green: 0x16a34a,
                purple: 0x7c3aed,
                rose: 0xe11d48,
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
                border: rgba(0xffffff14),
                divider: rgba(0xffffff0f),
                grid: rgba(0x94a3b822),
                blue: 0x3b82f6,
                amber: 0xf59e0b,
                teal: 0x14b8a6,
                green: 0x34d399,
                purple: 0xa855f7,
                rose: 0xfb7185,
                tooltip_bg: mix(p.bg, p.text, 13),
                tooltip_fg: 0xf3f5f8,
                tooltip_sub: 0x9aa4b2,
                bar_idle: mix(p.bg, p.text, 11),
                heat: [
                    mix(p.bg, p.text, 7),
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
    let max = values.iter().copied().fold(0.0_f64, f64::max).max(1.0);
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
                    window.paint_path(path, rgb(color));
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

pub(super) fn trend_chart(
    trend: Vec<TrendBucket>,
    vis: TrendVisibility,
    focus_idx: Option<usize>,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
) -> Div {
    if trend.is_empty() {
        return col()
            .h(px(230.))
            .items_center()
            .justify_center()
            .child(text(
                lang.t("当前范围暂无趋势数据", "No trend data in this range"),
                12.,
                p.muted,
            ));
    }
    let max_tok = trend
        .iter()
        .map(|b| {
            let mut m = 0u64;
            if vis.total {
                m = m.max(b.total_tokens);
            }
            if vis.input {
                m = m.max(b.tokens[0]);
            }
            if vis.output {
                m = m.max(b.tokens[1]);
            }
            if vis.cache_read {
                m = m.max(b.tokens[2]);
            }
            if vis.cache_write {
                m = m.max(b.tokens[3]);
            }
            m
        })
        .max()
        .unwrap_or(0)
        .max(1);
    let max_cost = trend.iter().map(|b| b.cost_e14).max().unwrap_or(0).max(1);
    let ticks_left = [
        compact_count(max_tok),
        compact_count(max_tok * 3 / 4),
        compact_count(max_tok / 2),
        compact_count(max_tok / 4),
        "0".into(),
    ];
    let ticks_right = [
        Pricing::format_usd_e14(max_cost),
        Pricing::format_usd_e14(max_cost / 2),
        "$0".into(),
    ];
    let labels: Vec<String> = {
        let n = trend.len();
        if n <= 8 {
            trend.iter().map(|b| b.axis_label.clone()).collect()
        } else {
            let step = (n / 6).max(1);
            trend
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    (i == 0 || i == n - 1 || i.is_multiple_of(step)).then(|| b.axis_label.clone())
                })
                .collect()
        }
    };
    let focused_bucket = focus_idx.and_then(|i| trend.get(i)).cloned();
    let series_plot = trend.clone();
    let n = series_plot.len();

    let tooltip = focused_bucket.map(|b| {
        let is_peak = focus_idx.is_some();
        col()
            .w(px(210.))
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
                    .when(is_peak, |r| {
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
            .child(tooltip_kv(
                lang.t("总 Token", "Total"),
                compact_count(b.total_tokens),
                cp.tooltip_sub,
                cp.tooltip_fg,
            ))
            .child(tooltip_kv(
                lang.t("输入 / 输出", "In / Out"),
                format!("{} / {}", compact_count(b.tokens[0]), compact_count(b.tokens[1])),
                cp.tooltip_sub,
                cp.tooltip_fg,
            ))
            .child(tooltip_kv(
                lang.t("缓存读 / 写", "Read / Write"),
                format!("{} / {}", compact_count(b.tokens[2]), compact_count(b.tokens[3])),
                cp.tooltip_sub,
                cp.tooltip_fg,
            ))
            .child(div().h(px(1.)).w_full().bg(rgba(0xffffff1a)).my(px(1.)))
            .child(tooltip_kv(
                lang.t("估算费用", "Est. cost"),
                Pricing::format_usd_e14(b.cost_e14),
                cp.tooltip_sub,
                cp.amber,
            ))
    });

    col()
        .w_full()
        .gap(px(6.))
        .child(
            row()
                .w_full()
                .h(px(214.))
                .items_stretch()
                .gap(px(8.))
                .child(
                    col()
                        .w(px(44.))
                        .flex_none()
                        .justify_between()
                        .items_end()
                        .children(ticks_left.into_iter().map(|t| text(t, 10.5, p.muted))),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let w = f32::from(bounds.size.width).max(1.);
                                    let h = (f32::from(bounds.size.height) - 10.).max(1.);
                                    let top = 5.;
                                    for i in 0..5 {
                                        let y = top + h * (i as f32 / 4.);
                                        let mut g = PathBuilder::stroke(px(0.8));
                                        g.move_to(bounds.origin + point(px(0.), px(y)));
                                        g.line_to(bounds.origin + point(px(w), px(y)));
                                        if let Ok(path) = g.build() {
                                            window.paint_path(path, cp.grid);
                                        }
                                    }
                                    if n == 0 {
                                        return;
                                    }
                                    let x_of = |i: usize| {
                                        if n == 1 {
                                            w * 0.5
                                        } else {
                                            w * (i as f32 / (n - 1) as f32)
                                        }
                                    };
                                    let y_tok = |val: u64| {
                                        top + h * (1. - (val as f64 / max_tok as f64).clamp(0., 1.) as f32)
                                    };
                                    let y_cost = |val: u128| {
                                        top + h * (1. - (val as f64 / max_cost as f64).clamp(0., 1.) as f32)
                                    };

                                    // 可选分项曲线
                                    let extras: [(bool, fn(&TrendBucket) -> u64, u32); 4] = [
                                        (vis.input, |b| b.tokens[0], 0x5856d6),
                                        (vis.output, |b| b.tokens[1], cp.green),
                                        (vis.cache_write, |b| b.tokens[3], 0xf97316),
                                        (vis.cache_read, |b| b.tokens[2], cp.teal),
                                    ];
                                    for (on, getter, col_hex) in extras {
                                        if !on {
                                            continue;
                                        }
                                        let mut st = PathBuilder::stroke(px(1.5));
                                        for (i, b) in series_plot.iter().enumerate() {
                                            let pt = bounds.origin
                                                + point(px(x_of(i)), px(y_tok(getter(b))));
                                            if i == 0 {
                                                st.move_to(pt);
                                            } else {
                                                st.line_to(pt);
                                            }
                                        }
                                        if let Ok(path) = st.build() {
                                            window.paint_path(path, rgb(col_hex));
                                        }
                                    }

                                    // 主曲线：总 Token 面积 + 折线
                                    if vis.total {
                                        let mut fill = PathBuilder::fill();
                                        fill.move_to(bounds.origin + point(px(x_of(0)), px(top + h)));
                                        for (i, b) in series_plot.iter().enumerate() {
                                            fill.line_to(
                                                bounds.origin
                                                    + point(px(x_of(i)), px(y_tok(b.total_tokens))),
                                            );
                                        }
                                        fill.line_to(
                                            bounds.origin + point(px(x_of(n - 1)), px(top + h)),
                                        );
                                        fill.close();
                                        if let Ok(path) = fill.build() {
                                            window.paint_path(
                                                path,
                                                color_alpha(cp.blue, if cp.light { 0x1a } else { 0x2c }),
                                            );
                                        }

                                        let mut st = PathBuilder::stroke(px(2.2));
                                        for (i, b) in series_plot.iter().enumerate() {
                                            let pt = bounds.origin
                                                + point(px(x_of(i)), px(y_tok(b.total_tokens)));
                                            if i == 0 {
                                                st.move_to(pt);
                                            } else {
                                                st.line_to(pt);
                                            }
                                        }
                                        if let Ok(path) = st.build() {
                                            window.paint_path(path, rgb(cp.blue));
                                        }
                                    }

                                    // 右轴虚线：估算费用
                                    if vis.cost && n >= 2 {
                                        for i in 0..(n - 1) {
                                            let p0 = bounds.origin
                                                + point(px(x_of(i)), px(y_cost(series_plot[i].cost_e14)));
                                            let p1 = bounds.origin
                                                + point(px(x_of(i + 1)), px(y_cost(series_plot[i + 1].cost_e14)));
                                            let segs = 7;
                                            for s in (0..segs).step_by(2) {
                                                let t0 = s as f32 / segs as f32;
                                                let t1 = ((s + 1) as f32 / segs as f32).min(1.);
                                                let a = point(
                                                    p0.x + (p1.x - p0.x) * t0,
                                                    p0.y + (p1.y - p0.y) * t0,
                                                );
                                                let b = point(
                                                    p0.x + (p1.x - p0.x) * t1,
                                                    p0.y + (p1.y - p0.y) * t1,
                                                );
                                                let mut d = PathBuilder::stroke(px(1.75));
                                                d.move_to(a);
                                                d.line_to(b);
                                                if let Ok(path) = d.build() {
                                                    window.paint_path(path, rgb(cp.amber));
                                                }
                                            }
                                        }
                                    }

                                    // 峰值垂直定位线与高亮圆点
                                    if let Some(fi) = focus_idx
                                        && fi < n
                                    {
                                        let fx = x_of(fi);
                                        let mut vl = PathBuilder::stroke(px(1.));
                                        vl.move_to(bounds.origin + point(px(fx), px(top)));
                                        vl.line_to(bounds.origin + point(px(fx), px(top + h)));
                                        if let Ok(path) = vl.build() {
                                            window.paint_path(path, color_alpha(cp.blue, 0x66));
                                        }
                                        if vis.total {
                                            let fy = y_tok(series_plot[fi].total_tokens);
                                            window.paint_quad(
                                                gpui::fill(
                                                    gpui::Bounds::new(
                                                        bounds.origin + point(px(fx - 7.), px(fy - 7.)),
                                                        size(px(14.), px(14.)),
                                                    ),
                                                    color_alpha(cp.blue, 0x33),
                                                )
                                                .corner_radii(px(7.)),
                                            );
                                            window.paint_quad(
                                                gpui::fill(
                                                    gpui::Bounds::new(
                                                        bounds.origin + point(px(fx - 4.), px(fy - 4.)),
                                                        size(px(8.), px(8.)),
                                                    ),
                                                    rgb(cp.blue),
                                                )
                                                .corner_radii(px(4.)),
                                            );
                                        }
                                    }
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .children(tooltip.map(|card| {
                            div()
                                .absolute()
                                .top(px(8.))
                                .right(px(10.))
                                .child(card)
                        })),
                )
                .when(vis.cost, |r| {
                    r.child(
                        col()
                            .w(px(46.))
                            .flex_none()
                            .justify_between()
                            .items_start()
                            .children(ticks_right.into_iter().map(|t| text(t, 10.5, p.muted))),
                    )
                }),
        )
        .child(
            row()
                .w_full()
                .pl(px(52.))
                .when(vis.cost, |r| r.pr(px(54.)))
                .justify_between()
                .children(labels.into_iter().map(|l| text(l, 10.5, p.muted))),
        )
}

fn tooltip_kv(k: &str, v: impl Into<String>, k_col: u32, v_col: u32) -> Div {
    row()
        .justify_between()
        .gap(px(10.))
        .child(text(k, 10.5, k_col))
        .child(text(v, 10.5, v_col).font_weight(FontWeight::SEMIBOLD))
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
                            let pt = center
                                + point(px(angle.cos() * radius), px(angle.sin() * radius));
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
                .child(
                    text(center_value, 18., p.text)
                        .font_weight(FontWeight::BOLD),
                )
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
    let peak_thresh = (max_val as f64 * 0.55) as u64;

    col()
        .w_full()
        .gap(px(8.))
        .child(
            row()
                .w_full()
                .h(px(124.))
                .items_end()
                .gap(px(4.))
                .children((0..24).map(|i| {
                    let h = hours[i];
                    let val = metric(&h);
                    let ratio = if val == 0 {
                        0.06
                    } else {
                        (val as f32 / max_val as f32).clamp(0.12, 1.0)
                    };
                    let color = if val == 0 {
                        cp.bar_idle
                    } else if peak == Some(i) {
                        cp.blue
                    } else if val >= peak_thresh {
                        mix(cp.blue, cp.card, 18)
                    } else {
                        mix(cp.bar_idle, p.text, 8)
                    };
                    let tip = format!(
                        "{i:02}:00 · {} {} · {} Token",
                        h.messages,
                        lang.t("条消息", "messages"),
                        compact_count(h.tokens)
                    );
                    div()
                        .id(("hour-bar", i))
                        .flex_1()
                        .h_full()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .tooltip(p.tip(tip))
                        .child(
                            div()
                                .w_full()
                                .h(px((ratio * 116.).max(4.)))
                                .rounded_t(px(4.))
                                .bg(rgb(color)),
                        )
                })),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .children(["00", "04", "08", "12", "16", "20", "23"].into_iter().map(|t| {
                    text(t, 10.5, p.muted)
                })),
        )
}

pub(super) fn heatmap_grid(
    cells: &[HeatmapCell],
    granularity: Granularity,
    selected: Option<i64>,
    cp: ChartPalette,
    p: Theme,
    lang: Language,
    on_select: impl Fn(i64, &mut crate::workspace::Workspace, &mut gpui::Context<crate::workspace::Workspace>) + 'static,
) -> Div {
    let on_select = std::rc::Rc::new(on_select);
    if granularity == Granularity::Hour {
        let mut grid = row().flex_wrap().gap(px(5.)).w_full();
        for (idx, cell) in cells.iter().enumerate() {
            let is_sel = selected == Some(cell.start_ms);
            let fill = cp.heat[usize::from(cell.level).min(4)];
            let ms = cell.start_ms;
            let tip = format!(
                "{} · {} {} · {} Token",
                cell.title,
                cell.sessions,
                lang.t("会话", "sessions"),
                compact_count(cell.tokens)
            );
            let cb = on_select.clone();
            grid = grid.child(
                div()
                    .id(("heat-h", idx))
                    .size(px(28.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(fill))
                    .border_1()
                    .border_color(if is_sel {
                        rgb(cp.blue)
                    } else {
                        cp.border
                    })
                    .tooltip(p.tip(tip))
                    .on_click(move |_, _, _| {
                        let _ = &cb;
                    })
                    .child(text(
                        cell.label.clone(),
                        10.,
                        if cell.level >= 3 { 0xffffff } else { p.sub },
                    )),
            );
            let _ = ms;
        }
        return grid;
    }

    // 按星期对齐的 7 行 × N 列矩阵
    let first_offset = cells.first().map_or(0, |c| c.weekday_idx);
    let total_slots = first_offset + cells.len();
    let cols = total_slots.div_ceil(7).max(1);
    let max_cols = 20usize;
    let visible_start_col = cols.saturating_sub(max_cols);
    let shown_cols = cols - visible_start_col;
    let day_labels = if lang == Language::Zh {
        ["一", "", "三", "", "五", "", "日"]
    } else {
        ["Mon", "", "Wed", "", "Fri", "", "Sun"]
    };

    let mut matrix = col().gap(px(4.));
    for r in 0..7 {
        let mut line = row().gap(px(4.)).items_center();
        line = line.child(
            div()
                .w(px(24.))
                .flex_none()
                .flex()
                .justify_end()
                .pr(px(4.))
                .child(text(day_labels[r], 10., p.muted)),
        );
        for c in 0..shown_cols {
            let slot = (visible_start_col + c) * 7 + r;
            if slot < first_offset || slot - first_offset >= cells.len() {
                line = line.child(div().size(px(13.)).flex_none());
                continue;
            }
            let cell = &cells[slot - first_offset];
            let is_sel = selected == Some(cell.start_ms);
            let fill = cp.heat[usize::from(cell.level).min(4)];
            let tip = format!(
                "{} · {} {} · {} Token",
                cell.title,
                cell.sessions,
                lang.t("会话", "sessions"),
                compact_count(cell.tokens)
            );
            line = line.child(
                div()
                    .id(("heat-d", slot))
                    .size(px(13.))
                    .flex_none()
                    .rounded(px(3.))
                    .bg(rgb(fill))
                    .when(is_sel, |d| {
                        d.border_2().border_color(rgb(if cp.light {
                            0x1d4ed8
                        } else {
                            0x93c5fd
                        }))
                    })
                    .tooltip(p.tip(tip)),
            );
        }
        matrix = matrix.child(line);
    }
    matrix
}
