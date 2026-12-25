use super::*;
use crate::settings::mix;
use gpui::{PathBuilder, canvas, point};

pub(super) fn ring(parts: Vec<(u64, u32)>, label: String, theme: Theme) -> Div {
    // 没有用量时保留环形底轨，避免零值看起来像图表缺失。
    let parts = if parts.iter().all(|(n, _)| *n == 0) {
        vec![(1, mix(theme.panel, theme.text, 8))]
    } else {
        parts
    };
    let total = parts.iter().map(|(amount, _)| *amount as f64).sum::<f64>();
    row()
        .relative()
        .size(px(68.))
        .flex_none()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    if total <= 0. {
                        return;
                    }
                    let mut start = -std::f32::consts::FRAC_PI_2;
                    let center = bounds.center();
                    for &(amount, color) in &parts {
                        if amount == 0 {
                            continue;
                        }
                        let sweep = std::f32::consts::TAU * (amount as f64 / total) as f32;
                        let steps = (sweep * 18.).ceil() as usize;
                        let mut path = PathBuilder::stroke(px(9.));
                        for step in 0..=steps {
                            let angle = start + sweep * step as f32 / steps as f32;
                            let vertex =
                                center + point(px(angle.cos() * 29.5), px(angle.sin() * 29.5));
                            if step == 0 {
                                path.move_to(vertex);
                            } else {
                                path.line_to(vertex);
                            }
                        }
                        if let Ok(arc) = path.build() {
                            window.paint_path(arc, rgb(color));
                        }
                        start += sweep;
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(text(label, 10., theme.text).font_weight(FontWeight::BOLD))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PlotStyle {
    Trend,
    Resource,
}

pub(super) fn plot(
    series: Vec<(Vec<Option<u64>>, u32)>,
    floor: u64,
    theme: Theme,
    style: PlotStyle,
) -> Div {
    let peak = series
        .iter()
        .flat_map(|(values, _)| values.iter().flatten())
        .copied()
        .max()
        .unwrap_or(0)
        .max(floor)
        .max(1);
    let base = mix(theme.panel, theme.text, 3);
    col()
        .relative()
        .h(px(if style == PlotStyle::Trend { 40. } else { 66. }))
        .flex_none()
        .when(style == PlotStyle::Resource, |el| {
            el.rounded_lg()
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(base))
        })
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let height = (f32::from(bounds.size.height) - 6.).max(1.);
                    let width = f32::from(bounds.size.width);
                    if style == PlotStyle::Resource {
                        let mut grid = PathBuilder::stroke(px(0.6));
                        for index in 1..4 {
                            let start =
                                bounds.origin + point(px(0.), px(3. + height * index as f32 / 4.));
                            grid.move_to(start);
                            grid.line_to(start + point(px(width), px(0.)));
                        }
                        if let Ok(path) = grid.build() {
                            window.paint_path(path, rgb(theme.line));
                        }
                    }
                    for (values, color) in &series {
                        let spacing = width / values.len().saturating_sub(1).max(1) as f32;
                        let mut offset = 0;
                        for run in values.split(Option::is_none) {
                            let mut stroke = PathBuilder::stroke(px(1.7));
                            let mut fill = PathBuilder::fill();
                            for (index, sample) in run.iter().enumerate() {
                                let horizontal = (offset + index) as f32 * spacing;
                                let vertical =
                                    height * (1. - sample.unwrap_or_default() as f32 / peak as f32);
                                let vertex =
                                    bounds.origin + point(px(horizontal), px(vertical + 3.));
                                if index == 0 {
                                    stroke.move_to(vertex);
                                    fill.move_to(point(vertex.x, bounds.bottom()));
                                }
                                stroke.line_to(vertex);
                                fill.line_to(vertex);
                                if index + 1 == run.len() {
                                    if index == 0 {
                                        stroke.line_to(vertex + point(px(3.), px(0.)));
                                    }
                                    fill.line_to(point(vertex.x, bounds.bottom()));
                                    fill.close();
                                }
                            }
                            if run.len() > 1
                                && let Ok(path) = fill.build()
                            {
                                let shade = ((color << 8) | 0x40, (color << 8) | 0x02);
                                window.paint_path(
                                    path,
                                    gpui::linear_gradient(
                                        180.,
                                        gpui::linear_color_stop(gpui::rgba(shade.0), 0.),
                                        gpui::linear_color_stop(gpui::rgba(shade.1), 1.),
                                    ),
                                );
                            }
                            if !run.is_empty()
                                && let Ok(path) = stroke.build()
                            {
                                window.paint_path(path, rgb(*color));
                            }
                            offset += run.len() + 1;
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
}

pub(super) fn tile(label: &str, value: String, color: u32, theme: Theme) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .gap(px(3.))
        .rounded_lg()
        .p(px(6.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(mix(theme.panel, theme.text, 4)))
        .child(
            row()
                .gap(px(5.))
                .child(dot(color))
                .child(text(label, 11., theme.muted).truncate()),
        )
        .child(
            text(value, 12., theme.text)
                .font_weight(FontWeight::BOLD)
                .truncate(),
        )
}

pub(super) fn field(label: &str, value: String, color: u32, theme: Theme) -> Div {
    row()
        .min_w_0()
        .gap(px(6.))
        .child(text(label, 11., theme.muted).flex_none())
        .child(
            text(value, 12., color)
                .flex_1()
                .min_w_0()
                .text_right()
                .truncate()
                .font_weight(FontWeight::MEDIUM),
        )
}
