//! TerminalToolbarControls / CliCat: 48 × 34 viewBox, 26 × 20 logical pixels.
use super::*;
use crate::settings::mix;
use gpui::{Animation, AnimationExt, Bounds, PathBuilder, canvas, fill, point, size};
use std::time::Duration;

fn cycle(usage: u64) -> Duration {
    let load = usage.min(100) as f32;
    let urgency = 1. - 0.35 * (load - 45.).max(0.) / 55.;
    let seconds = urgency / (0.6 + 2.6 * load / 100.);
    Duration::from_millis((seconds * 100.).round() as u64 * 10)
}

fn tint(usage: u64, p: Theme) -> u32 {
    match usage {
        75.. => p.red,
        45.. => {
            if p.light_surface() {
                0xa26a00
            } else {
                0xe5c453
            }
        }
        _ => p.green,
    }
}

impl Workspace {
    pub(crate) fn cpu_cat(&self, p: Theme) -> gpui::Stateful<Div> {
        let cpu = self.preferences.stats.cpu;
        let load = cpu.unwrap_or_default();
        let color = tint(load, p);
        let bg = rgb(mix(p.panel, color, 10));
        let edge = rgb(mix(p.bg, color, 18));
        let fps = if self.prefs.appearance.low_memory {
            30.
        } else {
            60.
        };
        row()
            .id("cpu-cat")
            .size(px(30.))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .rounded(px(9.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(self.resources_open(), |e| e.bg(bg).border_color(edge))
            .hover(move |e| e.bg(bg).border_color(edge))
            .tooltip(p.tip(cpu.map_or_else(|| "CPU —".into(), |n| format!("CPU {n}%"))))
            .child(gpui::div().w(px(26.)).h(px(20.)).with_animation(
                "cpu-cat-run",
                Animation::new(cycle(load)).repeat().with_max_fps(fps),
                move |el, t| el.child(cat_frame(t, color, p)),
            ))
    }
}

fn cat_frame(t: f32, color: u32, p: Theme) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // CSS steps(2, end) on each half-cycle, with opposite leg movements.
            let stride = [0., 0.5, 1., 0.5][(t * 4.) as usize % 4];
            let scale = bounds.size.width / 48.;
            let x0 = bounds.origin.x;
            let y0 = bounds.center().y - scale * (17. + 2. * stride);
            let at = |x: f32, y: f32| point(x0 + scale * x, y0 + scale * y);
            let round = |window: &mut Window, x: f32, y: f32, r: f32, h: f32, c: u32| {
                let rect = Bounds::new(
                    at(x - r, y - r),
                    size(scale * (2. * r), scale * (2. * r + h)),
                );
                window.paint_quad(fill(rect, rgb(c)).corner_radii(scale * r));
            };

            // SVG transforms rotate the tail about the viewBox origin.
            let angle = (-5. * (1. - (std::f32::consts::TAU * t).cos())).to_radians();
            let (sin, cos) = angle.sin_cos();
            let rotate = |x: f32, y: f32| (x * cos - y * sin, x * sin + y * cos);
            let tail = |x, y| {
                let (x, y) = rotate(x, y);
                at(x, y)
            };
            let mut path = PathBuilder::stroke(scale * 3.);
            path.move_to(tail(37., 18.));
            path.cubic_bezier_to(tail(39., 8.), tail(43., 17.), tail(44., 10.));
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
            let (x, y) = rotate(39., 8.);
            round(window, x, y, 1.5, 0., color);

            let fur = rgb(mix(color, p.text, 28));
            let mut body = PathBuilder::fill();
            body.move_to(at(13., 14.));
            body.line_to(at(32., 14.));
            body.cubic_bezier_to(at(39., 21.), at(36., 14.), at(39., 17.));
            body.line_to(at(39., 22.));
            body.cubic_bezier_to(at(33., 27.), at(39., 25.), at(36., 27.));
            body.line_to(at(14., 27.));
            body.cubic_bezier_to(at(7., 20.), at(10., 27.), at(7., 24.));
            body.cubic_bezier_to(at(13., 14.), at(7., 16.), at(10., 14.));
            body.close();
            if let Ok(path) = body.build() {
                window.paint_path(path, fur);
            }
            let mut head = PathBuilder::fill();
            head.move_to(at(10., 9.));
            for (x, y) in [
                (14., 3.),
                (18., 9.),
                (25., 9.),
                (29., 3.),
                (33., 9.),
                (33., 20.),
                (10., 20.),
            ] {
                head.line_to(at(x, y));
            }
            head.close();
            if let Ok(path) = head.build() {
                window.paint_path(path, fur);
            }
            for x in [17., 26.] {
                round(window, x, 13., 1.3, 0., p.bg);
            }
            for x in [15. + 3. * stride, 31. - 3. * stride] {
                round(window, x, 27., 1.5, 5., color);
            }
        },
    )
    .size_full()
}

#[test]
fn cat_matches_toolbar_thresholds_and_speed() {
    let p = Theme::new(false);
    assert_eq!(tint(44, p), p.green);
    assert_eq!(tint(45, p), 0xe5c453);
    assert_eq!(tint(74, p), 0xe5c453);
    assert_eq!(tint(75, p), p.red);
    assert_eq!(cycle(0).as_millis(), 1670);
    assert_eq!(cycle(45).as_millis(), 560);
    assert_eq!(cycle(100).as_millis(), 200);
    assert!((1..=100).all(|n| cycle(n) <= cycle(n - 1)));
}
