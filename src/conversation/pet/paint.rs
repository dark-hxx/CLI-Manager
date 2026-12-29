//! 小宠物与状态胶囊的绘制。GPUI 把方块与文字框对齐到整数像素，每秒只走十来像素时会一顿一顿的；
//! 移动中的部分改用路径和逐字落位，可以停在小数位置上。做法与 Red Code 的 `pixel_mascot.rs`、`glide.rs` 相同，
//! 图案取自 Tap Code（Apache-2.0，见 `assets/THIRD-PARTY.txt`）。
use super::{bee, motion::Pose};
use crate::model::Tool;
use gpui::{
    Bounds, Canvas, ContentMask, Div, FillOptions, FillRule, Hsla, PathBuilder, PathStyle, Pixels,
    SharedString, TextAlign, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};
use std::{cell::Cell, rc::Rc, time::Duration};

/// 身体占的格数。
const SIZE: (u32, usize) = (16, 10);

type Art = [u16; 10];

/// 每两行一样的图案只写一次。
const fn doubled(rows: [u16; 5]) -> Art {
    let mut art = [0; 10];
    let mut i = 0;
    while i < 10 {
        art[i] = rows[i / 2];
        i += 1;
    }
    art
}

// 顺序同 `Pose`：站、迈步、眨眼、趴下、招手、坐下。每位一格，最高位在左。
const CRAB: [Art; 6] = [
    doubled([
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    doubled([
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
        0b0010100000010100,
    ]),
    doubled([
        0b0011111111111100,
        0b0011111111111100,
        0b1111111111111111,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    [
        0,
        0,
        0b0011111111111100,
        0b0011111111111100,
        0b0011111111111100,
        0b0010011111100100,
        0b1111111111111111,
        0b1111111111111111,
        0b0011111111111100,
        0b0011111111111100,
    ],
    doubled([
        0b1011111111111101,
        0b1111011111101111,
        0b0011111111111100,
        0b0011111111111100,
        0b0001010000101000,
    ]),
    doubled([
        0,
        0b0011111111111100,
        0b0011011111101100,
        0b1111111111111111,
        0b0011111111111100,
    ]),
];
const CODEX: [Art; 6] = [
    doubled([
        0b0001111111111000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011000011110,
        0b0001111111111000,
    ]),
    doubled([
        0b0000111111110000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011000011110,
        0b0011111111111100,
    ]),
    doubled([
        0b0001111111111000,
        0b0111011111111110,
        0b1111101111111111,
        0b0111011111111110,
        0b0001111111111000,
    ]),
    [
        0,
        0,
        0b0001111111111000,
        0b0001111111111000,
        0b0111111111111110,
        0b0111001111001110,
        0b1111111111111111,
        0b1111111111111111,
        0b0011111111111100,
        0b0011111111111100,
    ],
    doubled([
        0b0001111111111000,
        0b0111011111101110,
        0b1111101111011111,
        0b0111011001101110,
        0b0001111111111000,
    ]),
    doubled([
        0,
        0b0001111111111000,
        0b0111001111001110,
        0b1111111111111111,
        0b0011111111111100,
    ]),
];
const CORAL: u32 = 0xd97757;
const VIOLET: [u32; 5] = [0xa6a5ff, 0x90a1ff, 0x7a9dff, 0x6078ff, 0x4653ff];

/// 整个身体的变换：以脚底中点为支点缩放、倾斜，再抬离地面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Body {
    pub(super) lift: f32,
    pub(super) scale: (f32, f32),
    pub(super) lean: f32,
    /// 左边缘在窗口里的位置，可带小数；没有时停在布局位置并对齐像素。
    pub(super) left: Option<f32>,
    /// 左右翻转，只有分得出朝向的图案才用。
    pub(super) flip: bool,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            lift: 0.,
            scale: (1., 1.),
            lean: 0.,
            left: None,
            flip: false,
        }
    }
}

struct Block {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// 末两位是不透明度。
    ink: u32,
}

/// 点阵并成尽量少的矩形：同一行连续的格子，再把上下相同的行合起来。
fn blocks(columns: u32, rows: &[u16], ink: impl Fn(usize) -> u32) -> Vec<Block> {
    let mut out = Vec::new();
    let mut y = 0;
    while y < rows.len() {
        let mut end = y + 1;
        while end < rows.len() && rows[end] == rows[y] && ink(end) == ink(y) {
            end += 1;
        }
        let on = |x: u32| rows[y] >> (columns - 1 - x) & 1 == 1;
        let mut x = 0;
        while x < columns {
            let start = x;
            while x < columns && on(x) {
                x += 1;
            }
            if x > start {
                out.push(Block {
                    x: start as f32,
                    y: y as f32,
                    w: (x - start) as f32,
                    h: (end - y) as f32,
                    ink: ink(y),
                });
            }
            x += 1;
        }
        y = end;
    }
    out
}

fn draw(bounds: Bounds<Pixels>, shape: &Shape, body: Body, window: &mut Window) {
    let Shape {
        grid: (columns, rows),
        ref blocks,
        under,
    } = *shape;
    let cell = f32::from(bounds.size.width) / columns as f32;
    let left = body.left.unwrap_or_else(|| f32::from(bounds.left()));
    let top = f32::from(bounds.top());
    let (middle, foot) = (columns as f32 / 2., rows as f32);
    let (sin, cos) = body.lean.to_radians().sin_cos();
    let at = |x: f32, y: f32| {
        let (dx, dy) = (
            (x - middle) * cell * body.scale.0,
            (y - foot) * cell * body.scale.1,
        );
        (
            left + middle * cell + dx * cos - dy * sin,
            top + foot * cell - body.lift + dx * sin + dy * cos,
        )
    };
    let side = |b: &Block| {
        if body.flip {
            columns as f32 - b.x - b.w
        } else {
            b.x
        }
    };
    // 一格不足一个设备像素时对齐会丢格子，也按路径画。
    let still = Body {
        flip: false,
        ..body
    } == Body::default();
    if still && cell * window.scale_factor() > 0.99 {
        for b in blocks {
            let x = side(b);
            let ((x0, y0), (x1, y1)) = (at(x, b.y), at(x + b.w, b.y + b.h));
            window.paint_quad(fill(
                Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                rgba(b.ink),
            ));
        }
        return;
    }
    // 相邻的色块向外扩一点，盖住抗锯齿留下的细缝。同色的合成一条路径。
    let seam = 0.2 / cell;
    let solid = |b: &&Block| b.ink & 0xff == 0xff;
    let mut inks: Vec<(u32, bool)> = Vec::new();
    inks.extend(under.map(|ink| (ink, true)));
    for b in blocks {
        if !inks.contains(&(b.ink, false)) {
            inks.push((b.ink, false));
        }
    }
    for (ink, all) in inks {
        let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
            fill_rule: FillRule::NonZero,
        }));
        for b in blocks
            .iter()
            .filter(|b| if all { solid(b) } else { b.ink == ink })
        {
            // 半透明的格子不外扩，免得叠出深色的线。
            let seam = if solid(&b) { seam } else { 0. };
            let x = side(b);
            let (x0, y0) = (x - seam, b.y - seam);
            let (x1, y1) = (x + b.w + seam, b.y + b.h + seam);
            let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
                let (x, y) = at(x, y);
                point(px(x), px(y))
            });
            path.add_polygon(&corners, true);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, rgba(ink));
        }
    }
}

struct Shape {
    grid: (u32, usize),
    blocks: Vec<Block>,
    /// 颜色多的图案在移动时先垫一层深色轮廓，交界处不会透出背景。
    under: Option<u32>,
}

/// 蜂后每格一个颜色，同一行里颜色相同的并成一块。画布四周的留白不算进身体，
/// 与另两种图案一样按 16×10 格摆放，扬起的翅膀与 Z 伸到外面。
fn queen(pose: Pose) -> Shape {
    let art = |y: usize| match pose {
        Pose::Step | Pose::Wave => bee::STEP[y],
        Pose::Rest => bee::REST[y],
        // 眨眼只闭眼，不冒 Z。
        Pose::Blink if y >= bee::HEAD => bee::REST[y],
        _ => bee::STAND[y],
    };
    let mut blocks = Vec::new();
    for y in 0..bee::ROWS {
        let row = art(y).as_bytes();
        let mut x = 0;
        while x < row.len() {
            let start = x;
            while x < row.len() && row[x] == row[start] {
                x += 1;
            }
            if let Some(ink) = bee::ink(row[start]) {
                blocks.push(Block {
                    x: start as f32 - bee::LEFT,
                    y: y as f32 - bee::TOP,
                    w: (x - start) as f32,
                    h: 1.,
                    ink,
                });
            }
        }
    }
    Shape {
        grid: SIZE,
        blocks,
        under: Some(bee::OUTLINE),
    }
}

fn shape(tool: Tool, pose: Pose) -> Shape {
    if tool == Tool::Agy {
        return queen(pose);
    }
    let codex = tool == Tool::Codex;
    let art = if codex { &CODEX } else { &CRAB };
    // 坐着和趴着时整个身子低一截，颜色跟着往下移。
    let low = matches!(pose, Pose::Rest | Pose::Sit);
    let blocks = blocks(16, &art[pose as usize], move |y| {
        let ink = match (codex, y / 2, low) {
            (false, ..) => CORAL,
            (true, 4, _) => VIOLET[4],
            (true, band, true) => VIOLET[band.saturating_sub(1)],
            (true, band, false) => VIOLET[band],
        };
        ink << 8 | 0xff
    });
    Shape {
        grid: SIZE,
        blocks,
        under: None,
    }
}

/// 停在原位的身体，`cell` 是一格的边长。
pub(super) fn sprite(tool: Tool, pose: Pose, cell: f32) -> Canvas<()> {
    moving(tool, pose, cell, move |_| (Body::default(), None))
}

/// 会动的身体：绘制时才决定停在哪里，以及只露出哪一段。
pub(super) fn moving(
    tool: Tool,
    pose: Pose,
    cell: f32,
    place: impl FnOnce(Bounds<Pixels>) -> (Body, Option<(f32, f32)>) + 'static,
) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let (body, clip) = place(bounds);
            let mask = clip.map(|(from, to)| ContentMask {
                bounds: Bounds::from_corners(
                    point(px(from), bounds.top() - px(20.)),
                    point(px(to), bounds.bottom() + px(4.)),
                ),
            });
            window.with_content_mask(mask, |window| {
                draw(bounds, &shape(tool, pose), body, window)
            });
        },
    )
    .flex_none()
    .w(px(16. * cell))
    .h(px(10. * cell))
}

#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Snore,
    Note,
    Query,
    Spark,
}

/// 头边冒出来的小图，从布局位置向右、向上飘 `(dx, lift)`。
pub(super) fn glyph(kind: Glyph, ink: u32, cell: f32, (dx, lift): (f32, f32)) -> Canvas<()> {
    let (columns, rows): (u32, &'static [u16]) = match kind {
        Glyph::Snore => (4, &[0b1111, 0b0010, 0b0100, 0b1111]),
        Glyph::Note => (5, &[0b00110, 0b00101, 0b00100, 0b11100, 0b11100]),
        Glyph::Query => (4, &[0b0110, 0b1001, 0b0001, 0b0010, 0, 0b0010]),
        Glyph::Spark => (5, &[0b00100, 0b00100, 0b11111, 0b00100, 0b00100]),
    };
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let body = Body {
                lift,
                left: Some(f32::from(bounds.left()) + dx),
                ..Body::default()
            };
            let shape = Shape {
                grid: (columns, rows.len()),
                blocks: blocks(columns, rows, |_| ink << 8 | 0xff),
                under: None,
            };
            draw(bounds, &shape, body, window);
        },
    )
    .flex_none()
    .w(px(columns as f32 * cell))
    .h(px(rows.len() as f32 * cell))
}

pub(in crate::conversation) fn accent(tool: Tool) -> u32 {
    match tool {
        Tool::Codex => VIOLET[2],
        Tool::Agy => bee::HONEY,
        _ => CORAL,
    }
}

fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let mix = |a: f32, b: f32| a + (b - a) * t;
    gpui::Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: mix(a.a, b.a),
    }
    .into()
}

/// 一轮的时长。光带每秒约走 125 点。
const SHINE: Duration = Duration::from_millis(2400);
/// 光带中心到边缘的距离，以及中心两侧保持最亮的范围。
const REACH: f32 = 46.;
const CORE: f32 = 10.;

/// 从左到右扫过胶囊里几段文字的一道柔光。
#[derive(Clone)]
pub(super) struct Shine {
    phase: f32,
    ink: Hsla,
    /// 光带要扫过的范围：各段文字合起来的左右边界。
    span: Rc<Cell<(f32, f32)>>,
}

impl Shine {
    pub(super) fn new(elapsed: Duration, ink: u32) -> Self {
        Self {
            phase: (elapsed.as_secs_f64() / SHINE.as_secs_f64()).fract() as f32,
            ink: rgb(ink).into(),
            span: Rc::default(),
        }
    }

    /// 放进包住各段文字的元素，量出光带要扫过的范围。
    pub(super) fn span(&self) -> Canvas<()> {
        let span = self.span.clone();
        canvas(
            move |bounds, _, _| span.set((bounds.left().into(), bounds.right().into())),
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn center(&self) -> f32 {
        let (left, right) = self.span.get();
        left - REACH + (right - left + 2. * REACH) * self.phase
    }
}

fn strength(distance: f32) -> f32 {
    let t = ((distance.abs() - CORE) / (REACH - CORE)).clamp(0., 1.);
    1. - t * t * (3. - 2. * t)
}

/// 平移 `dx` 后画一段单行文字，字体、字号与颜色跟随这个元素的样式。
pub(super) fn glide_text(text: impl Into<SharedString>, dx: f32, shine: Option<&Shine>) -> Div {
    let text = text.into();
    let painted = text.clone();
    let shine = shine.cloned();
    div()
        .relative()
        // 只用来占位，保证排版与普通文字相同。
        .child(div().invisible().child(text))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    paint_text(bounds, painted, dx, shine.as_ref(), window, cx)
                },
            )
            .absolute()
            .inset_0(),
        )
}

fn paint_text(
    bounds: Bounds<Pixels>,
    text: SharedString,
    dx: f32,
    shine: Option<&Shine>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    /// 每一片的宽度（设备像素），再细肉眼已分辨不出。
    const SLICE: f32 = 3.;
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let height = window.line_height();
    let origin = point(bounds.left() + px(dx), bounds.top());
    let scale = window.scale_factor();
    let draw = |ink: Hsla, clip: Option<(f32, f32)>, window: &mut Window, cx: &mut gpui::App| {
        let mut run = style.to_run(text.len());
        run.color = ink;
        let line = window
            .text_system()
            .shape_line(text.clone(), size, &[run], None);
        let mask = clip.map(|(from, to)| ContentMask {
            // 稍微往里收，避免换算误差让相邻两片重叠一列。
            bounds: Bounds::from_corners(
                point(px((from + 0.02) / scale), bounds.top() - px(4.)),
                point(px((to - 0.02) / scale), bounds.bottom() + px(4.)),
            ),
        });
        window.with_content_mask(mask, |window| {
            let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
        });
    };
    let Some(shine) = shine else {
        draw(style.color, None, window, cx);
        return;
    };
    // 一段文字只能一个颜色：把光带照到的部分切成细条，逐条上色。
    let left = ((f32::from(origin.x) - 4.) * scale).floor();
    let right = ((f32::from(bounds.right()) + dx + 4.) * scale).ceil();
    let center = (shine.center() + dx) * scale;
    let start = (center - REACH * scale).floor().clamp(left, right);
    let end = (center + REACH * scale).ceil().clamp(left, right);
    if left < start {
        draw(style.color, Some((left, start)), window, cx);
    }
    let mut x = start;
    while x < end {
        let next = (x + SLICE).min(end);
        let light = strength(((x + next) / 2. - center) / scale);
        let ink = blend(style.color, shine.ink, light);
        draw(ink, Some((x, next)), window, cx);
        x = next;
    }
    if end < right {
        draw(style.color, Some((end, right)), window, cx);
    }
}

/// 胶囊形底板加细描边，平移 `dx`，铺满父元素，放在内容之前。
pub(super) fn capsule(dx: f32, face: u32, edge: u32) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let outer = bounds + point(px(dx), px(0.));
            // 与普通描边一样取整到至少一个设备像素。
            let scale = window.scale_factor();
            let hair = px(scale.round().max(1.) / scale);
            let mut fill = PathBuilder::fill();
            outline(&mut fill, outer);
            // 默认的奇偶规则：内外两圈之间就是描边。
            let mut ring = PathBuilder::fill();
            outline(&mut ring, outer);
            outline(&mut ring, outer.dilate(-hair));
            for (path, ink) in [(fill, face), (ring, edge)] {
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(ink));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

fn outline(path: &mut PathBuilder, b: Bounds<Pixels>) {
    let r = b.size.height.min(b.size.width) / 2.;
    let middle = b.top() + r;
    let corner = |path: &mut PathBuilder, to| {
        path.arc_to(point(r, r), px(0.), false, true, to);
    };
    path.move_to(point(b.left() + r, b.top()));
    path.line_to(point(b.right() - r, b.top()));
    corner(path, point(b.right(), middle));
    corner(path, point(b.right() - r, b.bottom()));
    path.line_to(point(b.left() + r, b.bottom()));
    corner(path, point(b.left(), middle));
    corner(path, point(b.left() + r, b.top()));
    path.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pose_keeps_all_of_its_cells() {
        for tool in [Tool::Claude, Tool::Codex] {
            let art = if tool == Tool::Codex { &CODEX } else { &CRAB };
            for pose in [
                Pose::Stand,
                Pose::Step,
                Pose::Blink,
                Pose::Rest,
                Pose::Wave,
                Pose::Sit,
            ] {
                let cells: u32 = art[pose as usize].iter().map(|row| row.count_ones()).sum();
                let drawn: f32 = shape(tool, pose).blocks.iter().map(|b| b.w * b.h).sum();
                assert_eq!(drawn as u32, cells, "{tool:?} {pose:?}");
            }
        }
    }

    #[test]
    fn the_queen_keeps_every_cell_and_only_snores_asleep() {
        let count = |pose| {
            let blocks = shape(Tool::Agy, pose).blocks;
            blocks.iter().map(|b| b.w * b.h).sum::<f32>() as usize
        };
        assert_eq!(
            [Pose::Stand, Pose::Step, Pose::Rest].map(count),
            [161, 188, 171]
        );
        assert_eq!(count(Pose::Blink), count(Pose::Stand));
        for art in [bee::STAND, bee::STEP, bee::REST] {
            for row in art {
                assert_eq!(row.len(), 32);
                assert!(row.bytes().all(|c| c == b'.' || bee::ink(c).is_some()));
            }
        }
    }

    #[test]
    fn the_shine_starts_and_ends_outside_the_text() {
        assert_eq!(
            (strength(0.), strength(CORE), strength(REACH)),
            (1., 1., 0.)
        );
        assert_eq!(strength(-25.), strength(25.));
        let shine = |ms| {
            let shine = Shine::new(Duration::from_millis(ms), 0);
            shine.span.set((100., 300.));
            shine.center()
        };
        assert_eq!((shine(0), shine(1200)), (54., 200.));
    }
}
