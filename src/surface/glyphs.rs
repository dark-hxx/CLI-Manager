//! 终端几何字形矢量绘制（制表符、方块符与 Powerline 分隔符），对齐 xterm.js customGlyphs 观感。
use gpui::{Bounds, ContentMask, Path, PathBuilder, Pixels, Window, fill, point, px, rgb, rgba, size};

/// 判断字符是否由终端几何绘制接管，避免回退字体的 side-bearing 产生裂缝或溢出。
pub(super) fn is_custom(ch: char) -> bool {
    matches!(
        ch,
        '\u{2500}'..='\u{257f}'
            | '\u{2580}'..='\u{259f}'
            | '\u{e0b0}'..='\u{e0bf}'
            | '\u{e0d6}'
            | '\u{e0d7}'
    )
}

fn snap(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

fn quad(x0: f32, y0: f32, x1: f32, y1: f32, scale: f32) -> Bounds<Pixels> {
    let sx0 = snap(x0, scale);
    let sy0 = snap(y0, scale);
    let sx1 = snap(x1, scale).max(sx0 + 1. / scale);
    let sy1 = snap(y1, scale).max(sy0 + 1. / scale);
    Bounds::new(point(px(sx0), px(sy0)), size(px(sx1 - sx0), px(sy1 - sy0)))
}

fn paint_rect(x0: f32, y0: f32, x1: f32, y1: f32, color: u32, scale: f32, window: &mut Window) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    window.paint_quad(fill(quad(x0, y0, x1, y1, scale), rgb(color)));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arm {
    None,
    Light,
    Heavy,
    Double,
}

#[derive(Clone, Copy)]
struct BoxSpec {
    l: Arm,
    r: Arm,
    u: Arm,
    d: Arm,
}

const fn b(l: Arm, r: Arm, u: Arm, d: Arm) -> BoxSpec {
    BoxSpec { l, r, u, d }
}

fn build_powerline_path(ch: char, rect: Bounds<Pixels>, stroke_w: f32) -> Option<(Path, bool)> {
    const KAPPA: f32 = 0.5522848;
    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width).max(1.);
    let h = f32::from(rect.size.height).max(1.);
    let x1 = x0 + w;
    let y1 = y0 + h;
    let ym = y0 + h * 0.5;
    let ry = h * 0.5;
    let half_s = stroke_w * 0.5;

    match ch {
        '\u{e0b0}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(ym)));
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0b1}' => {
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1 - half_s), px(ym)));
            pb.line_to(point(px(x0), px(y1)));
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0b2}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x0), px(ym)));
            pb.line_to(point(px(x1), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0b3}' => {
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x0 + half_s), px(ym)));
            pb.line_to(point(px(x1), px(y1)));
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0b4}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.cubic_bezier_to(
                point(px(x1), px(ym)),
                point(px(x0 + KAPPA * w), px(y0)),
                point(px(x1), px(ym - KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x0), px(y1)),
                point(px(x1), px(ym + KAPPA * ry)),
                point(px(x0 + KAPPA * w), px(y1)),
            );
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0b5}' => {
            let tip = (x1 - half_s).max(x0);
            let rw = (tip - x0).max(0.5);
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x0), px(y0)));
            pb.cubic_bezier_to(
                point(px(tip), px(ym)),
                point(px(x0 + KAPPA * rw), px(y0)),
                point(px(tip), px(ym - KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x0), px(y1)),
                point(px(tip), px(ym + KAPPA * ry)),
                point(px(x0 + KAPPA * rw), px(y1)),
            );
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0b6}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            pb.cubic_bezier_to(
                point(px(x0), px(ym)),
                point(px(x1 - KAPPA * w), px(y0)),
                point(px(x0), px(ym - KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x1), px(y1)),
                point(px(x0), px(ym + KAPPA * ry)),
                point(px(x1 - KAPPA * w), px(y1)),
            );
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0b7}' => {
            let tip = (x0 + half_s).min(x1);
            let rw = (x1 - tip).max(0.5);
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x1), px(y0)));
            pb.cubic_bezier_to(
                point(px(tip), px(ym)),
                point(px(x1 - KAPPA * rw), px(y0)),
                point(px(tip), px(ym - KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x1), px(y1)),
                point(px(tip), px(ym + KAPPA * ry)),
                point(px(x1 - KAPPA * rw), px(y1)),
            );
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0b8}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0b9}' | '\u{e0bf}' => {
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0ba}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0bb}' | '\u{e0bd}' => {
            let mut pb = PathBuilder::stroke(px(stroke_w));
            pb.move_to(point(px(x0), px(y1)));
            pb.line_to(point(px(x1), px(y0)));
            pb.build().ok().map(|p| (p, true))
        }
        '\u{e0bc}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x0), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0be}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0d6}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x0), px(y1)));
            pb.line_to(point(px(x1), px(y1)));
            pb.cubic_bezier_to(
                point(px(x0), px(ym)),
                point(px(x1 - KAPPA * w), px(y1)),
                point(px(x0), px(ym + KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x1), px(y0)),
                point(px(x0), px(ym - KAPPA * ry)),
                point(px(x1 - KAPPA * w), px(y0)),
            );
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        '\u{e0d7}' => {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.line_to(point(px(x0), px(y1)));
            pb.cubic_bezier_to(
                point(px(x1), px(ym)),
                point(px(x0 + KAPPA * w), px(y1)),
                point(px(x1), px(ym + KAPPA * ry)),
            );
            pb.cubic_bezier_to(
                point(px(x0), px(y0)),
                point(px(x1), px(ym - KAPPA * ry)),
                point(px(x0 + KAPPA * w), px(y0)),
            );
            pb.close();
            pb.build().ok().map(|p| (p, false))
        }
        _ => None,
    }
}

fn paint_block(ch: char, rect: Bounds<Pixels>, fg: u32, scale: f32, window: &mut Window) -> bool {
    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let x1 = x0 + w;
    let y1 = y0 + h;
    let xm = x0 + w * 0.5;
    let ym = y0 + h * 0.5;

    match ch {
        '\u{2580}' => paint_rect(x0, y0, x1, ym, fg, scale, window),
        '\u{2581}'..='\u{2588}' => {
            let frac = (ch as u32 - 0x2580) as f32 / 8.;
            paint_rect(x0, y1 - h * frac, x1, y1, fg, scale, window);
        }
        '\u{2589}'..='\u{258f}' => {
            let frac = (0x2590 - ch as u32) as f32 / 8.;
            paint_rect(x0, y0, x0 + w * frac, y1, fg, scale, window);
        }
        '\u{2590}' => paint_rect(xm, y0, x1, y1, fg, scale, window),
        '\u{2591}' => window.paint_quad(fill(rect, rgba((fg << 8) | 0x40))),
        '\u{2592}' => window.paint_quad(fill(rect, rgba((fg << 8) | 0x80))),
        '\u{2593}' => window.paint_quad(fill(rect, rgba((fg << 8) | 0xbf))),
        '\u{2594}' => paint_rect(x0, y0, x1, y0 + h / 8., fg, scale, window),
        '\u{2595}' => paint_rect(x1 - w / 8., y0, x1, y1, fg, scale, window),
        '\u{2596}'..='\u{259f}' => {
            // bit 0=UL, 1=UR, 2=LL, 3=LR
            let mask: u8 = match ch {
                '\u{2596}' => 0b0100,
                '\u{2597}' => 0b1000,
                '\u{2598}' => 0b0001,
                '\u{2599}' => 0b1101,
                '\u{259a}' => 0b1001,
                '\u{259b}' => 0b0111,
                '\u{259c}' => 0b1011,
                '\u{259d}' => 0b0010,
                '\u{259e}' => 0b0110,
                '\u{259f}' => 0b1110,
                _ => 0,
            };
            if mask & 0b0001 != 0 {
                paint_rect(x0, y0, xm, ym, fg, scale, window);
            }
            if mask & 0b0010 != 0 {
                paint_rect(xm, y0, x1, ym, fg, scale, window);
            }
            if mask & 0b0100 != 0 {
                paint_rect(x0, ym, xm, y1, fg, scale, window);
            }
            if mask & 0b1000 != 0 {
                paint_rect(xm, ym, x1, y1, fg, scale, window);
            }
        }
        _ => return false,
    }
    true
}

fn box_arms(ch: char) -> Option<BoxSpec> {
    use Arm::{Double as D, Heavy as H, Light as L, None as N};
    Some(match ch {
        '\u{2500}' => b(L, L, N, N),
        '\u{2501}' => b(H, H, N, N),
        '\u{2502}' => b(N, N, L, L),
        '\u{2503}' => b(N, N, H, H),
        '\u{250c}' => b(N, L, N, L),
        '\u{250d}' => b(N, H, N, L),
        '\u{250e}' => b(N, L, N, H),
        '\u{250f}' => b(N, H, N, H),
        '\u{2510}' => b(L, N, N, L),
        '\u{2511}' => b(H, N, N, L),
        '\u{2512}' => b(L, N, N, H),
        '\u{2513}' => b(H, N, N, H),
        '\u{2514}' => b(N, L, L, N),
        '\u{2515}' => b(N, H, L, N),
        '\u{2516}' => b(N, L, H, N),
        '\u{2517}' => b(N, H, H, N),
        '\u{2518}' => b(L, N, L, N),
        '\u{2519}' => b(H, N, L, N),
        '\u{251a}' => b(L, N, H, N),
        '\u{251b}' => b(H, N, H, N),
        '\u{251c}' => b(N, L, L, L),
        '\u{251d}' => b(N, H, L, L),
        '\u{251e}' => b(N, L, H, L),
        '\u{251f}' => b(N, L, L, H),
        '\u{2520}' => b(N, L, H, H),
        '\u{2521}' => b(N, H, H, L),
        '\u{2522}' => b(N, H, L, H),
        '\u{2523}' => b(N, H, H, H),
        '\u{2524}' => b(L, N, L, L),
        '\u{2525}' => b(H, N, L, L),
        '\u{2526}' => b(L, N, H, L),
        '\u{2527}' => b(L, N, L, H),
        '\u{2528}' => b(L, N, H, H),
        '\u{2529}' => b(H, N, H, L),
        '\u{252a}' => b(H, N, L, H),
        '\u{252b}' => b(H, N, H, H),
        '\u{252c}' => b(L, L, N, L),
        '\u{252d}' => b(H, L, N, L),
        '\u{252e}' => b(L, H, N, L),
        '\u{252f}' => b(H, H, N, L),
        '\u{2530}' => b(L, L, N, H),
        '\u{2531}' => b(H, L, N, H),
        '\u{2532}' => b(L, H, N, H),
        '\u{2533}' => b(H, H, N, H),
        '\u{2534}' => b(L, L, L, N),
        '\u{2535}' => b(H, L, L, N),
        '\u{2536}' => b(L, H, L, N),
        '\u{2537}' => b(H, H, L, N),
        '\u{2538}' => b(L, L, H, N),
        '\u{2539}' => b(H, L, H, N),
        '\u{253a}' => b(L, H, H, N),
        '\u{253b}' => b(H, H, H, N),
        '\u{253c}' => b(L, L, L, L),
        '\u{253d}' => b(H, L, L, L),
        '\u{253e}' => b(L, H, L, L),
        '\u{253f}' => b(H, H, L, L),
        '\u{2540}' => b(L, L, H, L),
        '\u{2541}' => b(L, L, L, H),
        '\u{2542}' => b(L, L, H, H),
        '\u{2543}' => b(H, L, H, L),
        '\u{2544}' => b(L, H, H, L),
        '\u{2545}' => b(H, L, L, H),
        '\u{2546}' => b(L, H, L, H),
        '\u{2547}' => b(H, H, H, L),
        '\u{2548}' => b(H, H, L, H),
        '\u{2549}' => b(H, L, H, H),
        '\u{254a}' => b(L, H, H, H),
        '\u{254b}' => b(H, H, H, H),
        '\u{2550}' => b(D, D, N, N),
        '\u{2551}' => b(N, N, D, D),
        '\u{2552}' => b(N, D, N, L),
        '\u{2553}' => b(N, L, N, D),
        '\u{2554}' => b(N, D, N, D),
        '\u{2555}' => b(D, N, N, L),
        '\u{2556}' => b(L, N, N, D),
        '\u{2557}' => b(D, N, N, D),
        '\u{2558}' => b(N, D, L, N),
        '\u{2559}' => b(N, L, D, N),
        '\u{255a}' => b(N, D, D, N),
        '\u{255b}' => b(D, N, L, N),
        '\u{255c}' => b(L, N, D, N),
        '\u{255d}' => b(D, N, D, N),
        '\u{255e}' => b(N, D, L, L),
        '\u{255f}' => b(N, L, D, D),
        '\u{2560}' => b(N, D, D, D),
        '\u{2561}' => b(D, N, L, L),
        '\u{2562}' => b(L, N, D, D),
        '\u{2563}' => b(D, N, D, D),
        '\u{2564}' => b(D, D, N, L),
        '\u{2565}' => b(L, L, N, D),
        '\u{2566}' => b(D, D, N, D),
        '\u{2567}' => b(D, D, L, N),
        '\u{2568}' => b(L, L, D, N),
        '\u{2569}' => b(D, D, D, N),
        '\u{256a}' => b(D, D, L, L),
        '\u{256b}' => b(L, L, D, D),
        '\u{256c}' => b(D, D, D, D),
        '\u{2574}' => b(L, N, N, N),
        '\u{2575}' => b(N, N, L, N),
        '\u{2576}' => b(N, L, N, N),
        '\u{2577}' => b(N, N, N, L),
        '\u{2578}' => b(H, N, N, N),
        '\u{2579}' => b(N, N, H, N),
        '\u{257a}' => b(N, H, N, N),
        '\u{257b}' => b(N, N, N, H),
        '\u{257c}' => b(L, H, N, N),
        '\u{257d}' => b(N, N, L, H),
        '\u{257e}' => b(H, L, N, N),
        '\u{257f}' => b(N, N, H, L),
        _ => return None,
    })
}

fn arm_thickness(arm: Arm, lt: f32, hv: f32) -> f32 {
    match arm {
        Arm::None => 0.,
        Arm::Light | Arm::Double => lt,
        Arm::Heavy => hv,
    }
}

fn paint_box_spec(
    spec: BoxSpec,
    rect: Bounds<Pixels>,
    fg: u32,
    lt: f32,
    hv: f32,
    scale: f32,
    window: &mut Window,
) {
    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let x1 = x0 + w;
    let y1 = y0 + h;
    let cx = snap(x0 + w * 0.5, scale);
    let cy = snap(y0 + h * 0.5, scale);

    let max_v = arm_thickness(spec.u, lt, hv).max(arm_thickness(spec.d, lt, hv));
    let max_h = arm_thickness(spec.l, lt, hv).max(arm_thickness(spec.r, lt, hv));
    let half_v = (max_v * 0.5).max(0.5 / scale);
    let half_h = (max_h * 0.5).max(0.5 / scale);

    // 单重（含粗细混合）中心偏移与双线平行间距。
    let v_center = (arm_thickness(spec.u, lt, hv).max(arm_thickness(spec.d, lt, hv))).max(lt);
    let dx = (lt * 1.1).clamp(1. / scale, (w * 0.25).max(1. / scale));
    let dy = (lt * 1.1).clamp(1. / scale, (h * 0.25).max(1. / scale));
    let hl_t = snap(cy - dy - lt * 0.5, scale);
    let hl_b = hl_t + lt;
    let hb_t = snap(cy + dy - lt * 0.5, scale);
    let hb_b = hb_t + lt;
    let vl_l = snap(cx - dx - lt * 0.5, scale);
    let vl_r = vl_l + lt;
    let vr_l = snap(cx + dx - lt * 0.5, scale);
    let vr_r = vr_l + lt;
    let vc_l = snap(cx - v_center * 0.5, scale);
    let vc_r = vc_l + v_center;
    let hc_t = snap(cy - max_h.max(lt) * 0.5, scale);
    let hc_b = hc_t + max_h.max(lt);

    match spec.l {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = arm_thickness(spec.l, lt, hv);
            let yt = snap(cy - t * 0.5, scale);
            let right_end = if spec.r != Arm::None {
                cx
            } else if spec.u == Arm::Double && spec.d == Arm::Double {
                vl_r
            } else if spec.u == Arm::Double || spec.d == Arm::Double {
                vr_r
            } else {
                snap(cx + half_v, scale)
            };
            paint_rect(x0, yt, right_end, yt + t, fg, scale, window);
        }
        Arm::Double => {
            let top_end = if spec.u == Arm::Double {
                vl_r
            } else if spec.r == Arm::Double {
                cx
            } else {
                vc_r
            };
            let bot_end = if spec.d == Arm::Double {
                vl_r
            } else if spec.r == Arm::Double {
                cx
            } else {
                vc_r
            };
            let top_outer = if spec.u == Arm::None && spec.d == Arm::Double {
                vr_r
            } else {
                top_end
            };
            let bot_outer = if spec.d == Arm::None && spec.u == Arm::Double {
                vr_r
            } else {
                bot_end
            };
            paint_rect(x0, hl_t, top_outer, hl_b, fg, scale, window);
            paint_rect(x0, hb_t, bot_outer, hb_b, fg, scale, window);
        }
    }

    match spec.r {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = arm_thickness(spec.r, lt, hv);
            let yt = snap(cy - t * 0.5, scale);
            let left_start = if spec.l != Arm::None {
                cx
            } else if spec.u == Arm::Double && spec.d == Arm::Double {
                vr_l
            } else if spec.u == Arm::Double || spec.d == Arm::Double {
                vl_l
            } else {
                snap(cx - half_v, scale)
            };
            paint_rect(left_start, yt, x1, yt + t, fg, scale, window);
        }
        Arm::Double => {
            let top_start = if spec.u == Arm::Double {
                vr_l
            } else if spec.l == Arm::Double {
                cx
            } else {
                vc_l
            };
            let bot_start = if spec.d == Arm::Double {
                vr_l
            } else if spec.l == Arm::Double {
                cx
            } else {
                vc_l
            };
            let top_outer = if spec.u == Arm::None && spec.d == Arm::Double {
                vl_l
            } else {
                top_start
            };
            let bot_outer = if spec.d == Arm::None && spec.u == Arm::Double {
                vl_l
            } else {
                bot_start
            };
            paint_rect(top_outer, hl_t, x1, hl_b, fg, scale, window);
            paint_rect(bot_outer, hb_t, x1, hb_b, fg, scale, window);
        }
    }

    match spec.u {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = arm_thickness(spec.u, lt, hv);
            let xl = snap(cx - t * 0.5, scale);
            let bot_end = if spec.d != Arm::None {
                cy
            } else if spec.l == Arm::Double && spec.r == Arm::Double {
                hl_b
            } else if spec.l == Arm::Double || spec.r == Arm::Double {
                hb_b
            } else {
                snap(cy + half_h, scale)
            };
            paint_rect(xl, y0, xl + t, bot_end, fg, scale, window);
        }
        Arm::Double => {
            let left_outer = if spec.l == Arm::None && spec.r == Arm::Double {
                hb_b
            } else if spec.l == Arm::Double {
                hl_b
            } else if spec.d == Arm::Double {
                cy
            } else {
                hc_b
            };
            let right_outer = if spec.r == Arm::None && spec.l == Arm::Double {
                hb_b
            } else if spec.r == Arm::Double {
                hl_b
            } else if spec.d == Arm::Double {
                cy
            } else {
                hc_b
            };
            paint_rect(vl_l, y0, vl_r, left_outer, fg, scale, window);
            paint_rect(vr_l, y0, vr_r, right_outer, fg, scale, window);
        }
    }

    match spec.d {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = arm_thickness(spec.d, lt, hv);
            let xl = snap(cx - t * 0.5, scale);
            let top_start = if spec.u != Arm::None {
                cy
            } else if spec.l == Arm::Double && spec.r == Arm::Double {
                hb_t
            } else if spec.l == Arm::Double || spec.r == Arm::Double {
                hl_t
            } else {
                snap(cy - half_h, scale)
            };
            paint_rect(xl, top_start, xl + t, y1, fg, scale, window);
        }
        Arm::Double => {
            let left_outer = if spec.l == Arm::None && spec.r == Arm::Double {
                hl_t
            } else if spec.l == Arm::Double {
                hb_t
            } else if spec.u == Arm::Double {
                cy
            } else {
                hc_t
            };
            let right_outer = if spec.r == Arm::None && spec.l == Arm::Double {
                hl_t
            } else if spec.r == Arm::Double {
                hb_t
            } else if spec.u == Arm::Double {
                cy
            } else {
                hc_t
            };
            paint_rect(vl_l, left_outer, vl_r, y1, fg, scale, window);
            paint_rect(vr_l, right_outer, vr_r, y1, fg, scale, window);
        }
    }
}

fn paint_dashed(
    ch: char,
    rect: Bounds<Pixels>,
    fg: u32,
    lt: f32,
    hv: f32,
    scale: f32,
    window: &mut Window,
) -> bool {
    let (horiz, heavy, count) = match ch {
        '\u{2504}' => (true, false, 3),
        '\u{2505}' => (true, true, 3),
        '\u{2506}' => (false, false, 3),
        '\u{2507}' => (false, true, 3),
        '\u{2508}' => (true, false, 4),
        '\u{2509}' => (true, true, 4),
        '\u{250a}' => (false, false, 4),
        '\u{250b}' => (false, true, 4),
        '\u{254c}' => (true, false, 2),
        '\u{254d}' => (true, true, 2),
        '\u{254e}' => (false, false, 2),
        '\u{254f}' => (false, true, 2),
        _ => return false,
    };
    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let thick = if heavy { hv } else { lt };
    if horiz {
        let yt = snap(y0 + (h - thick) * 0.5, scale);
        let seg = w / (count as f32 * 2. - 0.5).max(1.);
        let dash = (seg * 1.35).max(1. / scale);
        let step = w / count as f32;
        for i in 0..count {
            let sx = x0 + i as f32 * step;
            paint_rect(sx, yt, (sx + dash).min(x0 + w), yt + thick, fg, scale, window);
        }
    } else {
        let xl = snap(x0 + (w - thick) * 0.5, scale);
        let seg = h / (count as f32 * 2. - 0.5).max(1.);
        let dash = (seg * 1.35).max(1. / scale);
        let step = h / count as f32;
        for i in 0..count {
            let sy = y0 + i as f32 * step;
            paint_rect(xl, sy, xl + thick, (sy + dash).min(y0 + h), fg, scale, window);
        }
    }
    true
}

fn build_box_curve_path(ch: char, rect: Bounds<Pixels>, stroke_w: f32) -> Option<Path> {
    let x0 = f32::from(rect.origin.x);
    let y0 = f32::from(rect.origin.y);
    let w = f32::from(rect.size.width).max(1.);
    let h = f32::from(rect.size.height).max(1.);
    let x1 = x0 + w;
    let y1 = y0 + h;
    let cx = x0 + w * 0.5;
    let cy = y0 + h * 0.5;

    let mut pb = PathBuilder::stroke(px(stroke_w));
    match ch {
        '\u{256d}' => {
            pb.move_to(point(px(cx), px(y1)));
            pb.curve_to(point(px(x1), px(cy)), point(px(cx), px(cy)));
        }
        '\u{256e}' => {
            pb.move_to(point(px(x0), px(cy)));
            pb.curve_to(point(px(cx), px(y1)), point(px(cx), px(cy)));
        }
        '\u{256f}' => {
            pb.move_to(point(px(x0), px(cy)));
            pb.curve_to(point(px(cx), px(y0)), point(px(cx), px(cy)));
        }
        '\u{2570}' => {
            pb.move_to(point(px(cx), px(y0)));
            pb.curve_to(point(px(x1), px(cy)), point(px(cx), px(cy)));
        }
        '\u{2571}' => {
            pb.move_to(point(px(x0), px(y1)));
            pb.line_to(point(px(x1), px(y0)));
        }
        '\u{2572}' => {
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
        }
        '\u{2573}' => {
            pb.move_to(point(px(x0), px(y0)));
            pb.line_to(point(px(x1), px(y1)));
            pb.move_to(point(px(x0), px(y1)));
            pb.line_to(point(px(x1), px(y0)));
        }
        _ => return None,
    }
    pb.build().ok()
}

fn paint_box(
    ch: char,
    rect: Bounds<Pixels>,
    fg: u32,
    lt: f32,
    hv: f32,
    scale: f32,
    window: &mut Window,
) -> bool {
    if let Some(spec) = box_arms(ch) {
        paint_box_spec(spec, rect, fg, lt, hv, scale, window);
        return true;
    }
    if paint_dashed(ch, rect, fg, lt, hv, scale, window) {
        return true;
    }
    if let Some(path) = build_box_curve_path(ch, rect, lt) {
        let _ = window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
            window.paint_path(path, rgb(fg));
        });
        return true;
    }
    false
}

/// 将 Box Drawing、Block Elements 与 Powerline 字符直接矢量绘制到对齐后的单元矩形内。
pub(super) fn paint(
    ch: char,
    rect: Bounds<Pixels>,
    fg: u32,
    font_size: f32,
    scale: f32,
    underline: bool,
    window: &mut Window,
) -> bool {
    let scale = scale.max(1.);
    let lt = ((font_size / 14.).round().max(1.) * scale).round() / scale;
    let hv = (lt * 2.).max(2. / scale);

    let drawn = if ('\u{2500}'..='\u{257f}').contains(&ch) {
        paint_box(ch, rect, fg, lt, hv, scale, window)
    } else if ('\u{2580}'..='\u{259f}').contains(&ch) {
        paint_block(ch, rect, fg, scale, window)
    } else if let Some((path, masked)) = build_powerline_path(ch, rect, lt) {
        if masked {
            let _ = window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                window.paint_path(path, rgb(fg));
            });
        } else {
            window.paint_path(path, rgb(fg));
        }
        true
    } else {
        false
    };

    if drawn && underline {
        let x0 = f32::from(rect.origin.x);
        let x1 = x0 + f32::from(rect.size.width);
        let y1 = f32::from(rect.bottom());
        paint_rect(x0, y1 - lt, x1, y1, fg, scale, window);
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_glyph_coverage_matches_box_block_and_powerline_ranges() {
        for ch in ['─', '│', '╭', '╳', '▀', '█', '░', '▟', '\u{e0b0}', '\u{e0b4}', '\u{e0b6}', '\u{e0d7}'] {
            assert!(is_custom(ch), "expected {ch:?} to be custom");
        }
        for ch in [' ', 'A', '中', '\u{e0a0}', '\u{e0d5}'] {
            assert!(!is_custom(ch), "expected {ch:?} not to be custom");
        }
    }

    #[test]
    fn all_box_drawing_and_powerline_entries_are_handled_without_gaps() {
        let rect = Bounds::new(point(px(10.), px(20.)), size(px(8.), px(15.)));
        for code in 0x2500u32..=0x257fu32 {
            let ch = char::from_u32(code).unwrap();
            let covered = box_arms(ch).is_some()
                || matches!(
                    ch,
                    '\u{2504}'..='\u{250b}' | '\u{254c}'..='\u{254f}'
                )
                || build_box_curve_path(ch, rect, 1.).is_some();
            assert!(covered, "unhandled box drawing U+{code:04X}");
        }
        for code in (0xe0b0u32..=0xe0bfu32).chain([0xe0d6u32, 0xe0d7u32]) {
            let ch = char::from_u32(code).unwrap();
            assert!(
                build_powerline_path(ch, rect, 1.).is_some(),
                "unhandled powerline U+{code:04X}"
            );
        }
    }
}
