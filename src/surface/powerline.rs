// Powerline 分隔符（U+E0B0–U+E0BF）按单元格直接画，不查字体。
// 这段是私有区：常见等宽字体没有字形，Segoe UI Symbol 在同一码位放的是旧版系统图标，
// 靠字体回退只会得到方框或错误图案。直接画还能贴满行高，与相邻底色无缝拼接。
use crate::style::text;
use gpui::{
    Bounds, ContentMask, Div, PathBuilder, Pixels, Window, canvas, point, prelude::*, px, rgb,
};

#[derive(Debug, PartialEq)]
struct Glyph {
    filled: bool,
    round: bool,
    // 单元格内的归一化坐标。圆弧只用首尾两点和中间的顶点。
    points: &'static [(f32, f32)],
}

fn glyph(ch: char) -> Option<Glyph> {
    const RIGHT: &[(f32, f32)] = &[(0., 0.), (1., 0.5), (0., 1.)];
    const LEFT: &[(f32, f32)] = &[(1., 0.), (0., 0.5), (1., 1.)];
    let points: &[_] = match ch {
        '\u{e0b0}' | '\u{e0b1}' | '\u{e0b4}' | '\u{e0b5}' => RIGHT,
        '\u{e0b2}' | '\u{e0b3}' | '\u{e0b6}' | '\u{e0b7}' => LEFT,
        '\u{e0b8}' => &[(0., 0.), (1., 1.), (0., 1.)],
        '\u{e0ba}' => &[(1., 0.), (1., 1.), (0., 1.)],
        '\u{e0bc}' => &[(0., 0.), (1., 0.), (0., 1.)],
        '\u{e0be}' => &[(0., 0.), (1., 0.), (1., 1.)],
        '\u{e0b9}' | '\u{e0bf}' => &[(0., 0.), (1., 1.)],
        '\u{e0bb}' | '\u{e0bd}' => &[(1., 0.), (0., 1.)],
        _ => return None,
    };
    Some(Glyph {
        // 偶数码位是实心，紧随其后的奇数码位是对应的细线。
        filled: u32::from(ch).is_multiple_of(2),
        round: matches!(ch, '\u{e0b4}'..='\u{e0b7}'),
        points,
    })
}

/// 画出分隔符并返回 true；其他字符不处理，交回字体排字。
pub(super) fn paint(ch: char, cell: Bounds<Pixels>, color: u32, window: &mut Window) -> bool {
    let Some(glyph) = glyph(ch) else {
        return false;
    };
    // 底色按设备像素取整后绘制，这里取同样的边界，否则拼接处会露出细缝。
    let cell = Bounds::from_corners(
        window.pixel_snap_point(cell.origin),
        window.pixel_snap_point(cell.bottom_right()),
    );
    let at = |(x, y): (f32, f32)| cell.origin + point(cell.size.width * x, cell.size.height * y);
    let mut path = if glyph.filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke((cell.size.height / 15.).max(px(1.)))
    };
    let (first, rest) = (glyph.points[0], &glyph.points[1..]);
    path.move_to(at(first));
    if glyph.round {
        let radii = point(cell.size.width, cell.size.height / 2.);
        path.arc_to(radii, px(0.), false, first.0 == 0., at(rest[1]));
    } else {
        for &next in rest {
            path.line_to(at(next));
        }
    }
    if glyph.filled {
        path.close();
    }
    if let Ok(path) = path.build() {
        // 细线的线宽和尖角会超出单元格，裁掉以免压到相邻文字。
        window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
            window.paint_path(path, rgb(color));
        });
    }
    true
}

/// 设置页预览用的单个分隔符，占位与同字号的一个空格相同。
pub(crate) fn sample(ch: char, size: f32, color: u32) -> Div {
    text(" ", size, color).relative().child(
        canvas(
            |_, _, _| (),
            move |cell, _, window, _| {
                paint(ch, cell, color, window);
            },
        )
        .absolute()
        .inset_0(),
    )
}

#[test]
fn separators_cover_the_powerline_block_and_fill_the_cell() {
    for code in 0xe0b0..=0xe0bf {
        let glyph = glyph(char::from_u32(code).unwrap()).unwrap();
        assert_eq!(glyph.filled, code % 2 == 0, "{code:x}");
        assert!(!glyph.filled || glyph.points.len() == 3, "{code:x}");
        // 上下都顶到行框，左右都贴到格边，才能与相邻底色拼接。
        for edge in [0., 1.] {
            assert!(glyph.points.iter().any(|p| p.0 == edge), "{code:x}");
            assert!(glyph.points.iter().any(|p| p.1 == edge), "{code:x}");
        }
    }
    // 朝向：E0B0 尖端在右，E0B2 尖端在左。
    assert_eq!(glyph('\u{e0b0}').unwrap().points[1], (1., 0.5));
    assert_eq!(glyph('\u{e0b2}').unwrap().points[1], (0., 0.5));
    for ch in ['A', '中', '│', '█', '\u{e0a0}', '\u{e0af}', '\u{e0c0}'] {
        assert_eq!(glyph(ch), None);
    }
}
