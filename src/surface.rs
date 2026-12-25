mod glyphs;
mod links;
pub(crate) use links::Gesture;
pub(crate) mod scrollbar;

use crate::{
    settings::terminal::TerminalPalette,
    terminal::{self, Mouse, Session, Size},
    workspace::Workspace,
};
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Side,
    selection::SelectionType,
    term::{cell::Flags, color::Colors, point_to_viewport},
    vte::ansi::{Color, CursorShape, Rgb},
};
use gpui::{
    App, Bounds, ContentMask, ElementInputHandler, Font, FontFallbacks, FontFeatures, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, SharedString, TextAlign, TextRun, UnderlineStyle, Window, canvas, div, fill, font,
    point, prelude::*, px, rgb, size,
};
use std::sync::{Arc, OnceLock};

fn terminal_font_fallbacks() -> &'static FontFallbacks {
    static FALLBACKS: OnceLock<FontFallbacks> = OnceLock::new();
    FALLBACKS.get_or_init(|| {
        let mut fonts: Vec<String> = vec![
            "Symbols Nerd Font Mono".into(),
            "CaskaydiaCove Nerd Font Mono".into(),
            "CaskaydiaCove Nerd Font".into(),
            "Cascadia Code PL".into(),
            "Cascadia Mono PL".into(),
            "MesloLGS NF".into(),
            "Meslo LG S for Powerline".into(),
            "FiraCode Nerd Font".into(),
            "Fira Code Nerd Font".into(),
            "JetBrainsMono Nerd Font".into(),
            "DejaVu Sans Mono for Powerline".into(),
        ];
        if cfg!(target_os = "macos") {
            fonts.extend(
                ["SF Mono", "Menlo", "Apple Symbols", "Apple Color Emoji"]
                    .into_iter()
                    .map(String::from),
            );
        } else {
            fonts.extend(
                ["Segoe UI Symbol", "Segoe UI Emoji"]
                    .into_iter()
                    .map(String::from),
            );
        }
        FontFallbacks::from_fonts(fonts)
    })
}

fn terminal_font_features() -> &'static FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES.get_or_init(|| {
        FontFeatures(Arc::new(vec![
            ("calt".into(), 0),
            ("liga".into(), 0),
        ]))
    })
}

fn terminal_font(face: SharedString) -> Font {
    let mut font = font(face);
    font.fallbacks = Some(terminal_font_fallbacks().clone());
    font.features = terminal_font_features().clone();
    font
}

// 按逻辑像素取整。14 px 正文对应 15 px 行距，网格、PTY 和设置预览共用。
pub(crate) fn terminal_line_height(size: f32) -> f32 {
    (size * 1.1).round()
}

#[derive(Clone)]
pub struct Geometry {
    bounds: Bounds<Pixels>,
    cw: f32,
    ch: f32,
    font: f32,
    face: gpui::SharedString,
    palette: TerminalPalette,
    size: Size,
}
impl Geometry {
    fn measure(
        bounds: Bounds<Pixels>,
        font_size: u8,
        appearance: &crate::settings::Appearance,
        light: bool,
        window: &Window,
    ) -> Self {
        let f = font_size as f32;
        let face = SharedString::from(appearance.mono_font().to_owned());
        let font_id = window
            .text_system()
            .resolve_font(&terminal_font(face.clone()));
        let cw = window
            .text_system()
            .em_advance(font_id, px(f))
            .map(f32::from)
            .unwrap_or(f * 0.56);
        Self::from_cell(bounds, cw, f, face, appearance.terminal_palette(light))
    }

    fn from_cell(
        mut bounds: Bounds<Pixels>,
        cw: f32,
        font: f32,
        face: gpui::SharedString,
        palette: TerminalPalette,
    ) -> Self {
        // 窄字体也给双格的 CJK 回退字形留出至少一个全角宽度。
        let cw = cw.max(font / 2.).max(5.);
        let ch = terminal_line_height(font);
        // 字形可伸出行框。首尾各留半个行间隙，绘制仍裁到原始窗格边界。
        let pad = ((ch - font) / 2.).ceil();
        if f32::from(bounds.size.height) >= ch + pad * 2. {
            bounds.origin.y += px(pad);
            bounds.size.height -= px(pad * 2.);
        }
        let size = Size {
            cols: ((f32::from(bounds.size.width) / cw).floor() as u16).clamp(2, 600),
            rows: ((f32::from(bounds.size.height) / ch).floor() as u16).clamp(1, 250),
            width: cw.round() as u16,
            height: ch as u16,
        };
        Self {
            bounds,
            cw,
            ch,
            font,
            face,
            palette,
            size,
        }
    }
    fn pos(&self, col: usize, row: usize) -> Point<Pixels> {
        self.bounds.origin + point(px(col as f32 * self.cw), px(row as f32 * self.ch))
    }
    fn cells(&self, col: usize, row: usize, width: usize) -> Bounds<Pixels> {
        Bounds::new(
            self.pos(col, row),
            size(px(width as f32 * self.cw), px(self.ch)),
        )
    }
    fn snap(value: f32, scale: f32) -> f32 {
        (value * scale).round() / scale
    }
    fn snapped_cells(&self, col: usize, row: usize, width: usize, scale: f32) -> Bounds<Pixels> {
        let scale = scale.max(1.);
        let ox = f32::from(self.bounds.origin.x);
        let oy = f32::from(self.bounds.origin.y);
        let x0 = Self::snap(ox + col as f32 * self.cw, scale);
        let x1 = Self::snap(ox + (col + width) as f32 * self.cw, scale);
        let y0 = Self::snap(oy + row as f32 * self.ch, scale);
        let y1 = Self::snap(oy + (row + 1) as f32 * self.ch, scale);
        Bounds::new(
            point(px(x0), px(y0)),
            size(
                px((x1 - x0).max(1. / scale)),
                px((y1 - y0).max(1. / scale)),
            ),
        )
    }
    fn hit(&self, pos: Point<Pixels>) -> (usize, usize, Side) {
        let rel = pos - self.bounds.origin;
        let x = f32::from(rel.x) / self.cw;
        let y = f32::from(rel.y) / self.ch;
        (
            (x as usize).min(self.size.cols as usize - 1),
            (y as usize).min(self.size.rows as usize - 1),
            if x.fract() >= 0.5 {
                Side::Right
            } else {
                Side::Left
            },
        )
    }
}

#[test]
fn only_missing_terminal_size_uses_the_compact_default() -> anyhow::Result<()> {
    use crate::model::Settings;

    let defaults = Settings::from_bytes(br#"{"version":7}"#)?;
    assert_eq!(defaults.font_size, 14);
    assert_eq!(terminal_line_height(f32::from(defaults.font_size)), 15.);
    for size in [8u8, 15, 18, 32] {
        let bytes = format!(r#"{{"version":7,"font_size":{size}}}"#);
        let saved = Settings::from_bytes(bytes.as_bytes())?;
        assert_eq!(saved.font_size, size);
        assert!(terminal_line_height(f32::from(size)) > f32::from(size));
    }
    Ok(())
}

#[test]
fn pane_hit_testing_tracks_grid_after_resize_and_font_zoom() {
    let palette = crate::settings::Appearance::default().terminal_palette(true);
    for (origin, width, font, advance, cols, rows) in [
        (318., 600., 14., 8., 75, 29),
        (318., 600., 15., 9., 66, 25),
        (720., 254., 18., 11., 23, 21),
        (318., 600., 12., 7., 85, 33),
    ] {
        let bounds = Bounds::new(point(px(origin), px(132.)), size(px(width), px(440.)));
        let grid = Geometry::from_cell(bounds, advance, font, "Consolas".into(), palette);
        assert_eq!((grid.size.cols, grid.size.rows), (cols, rows));
        assert_eq!(grid.hit(grid.pos(4, 3)), (4, 3, Side::Left));
        let right = grid.pos(4, 3) + point(px(advance * 0.75), px(1.));
        assert_eq!(grid.hit(right), (4, 3, Side::Right));
        let bottom = grid.pos(4, 4) - point(px(0.), px(0.25));
        assert_eq!(grid.hit(bottom), (4, 3, Side::Left));
        let (column, row, _) = grid.hit(bounds.bottom_right());
        assert_eq!(
            (column, row),
            (usize::from(cols - 1), usize::from(rows - 1))
        );
    }
}

fn srgb(c: Rgb) -> u32 {
    u32::from_be_bytes([0, c.r, c.g, c.b])
}

fn dim(fg: u32, bg: u32) -> u32 {
    (fg >> 1 & 0x7f7f7f) + (bg >> 1 & 0x7f7f7f)
}

fn color(c: Color, palette: &Colors, theme: &TerminalPalette) -> u32 {
    let index = match c {
        Color::Spec(c) => return srgb(c),
        Color::Named(n) => n as usize,
        Color::Indexed(i) => i as usize,
    };
    palette[index].map(srgb).unwrap_or_else(|| match index {
        0..16 => theme.ansi[index],
        256 | 267 => theme.foreground,
        257 => theme.background,
        258 => theme.cursor,
        259..267 => dim(theme.ansi[index - 259], theme.background),
        268 => dim(theme.foreground, theme.background),
        _ => terminal::indexed(index),
    })
}

struct Span {
    row: usize,
    col: usize,
    width: usize,
    text: String,
    fg: u32,
    bg: u32,
    flags: Flags,
}

impl Span {
    fn glyph_mask(&self, geo: &Geometry) -> Option<ContentMask<Pixels>> {
        // 制表线和色块会刻意伸出字体行框以拼接相邻格，不能覆盖下一行正文。
        matches!(self.text.chars().next(), Some('\u{2500}'..='\u{259f}')).then(|| ContentMask {
            bounds: geo.cells(self.col, self.row, self.width),
        })
    }
}

#[test]
fn terminal_presets_respect_truecolor_and_program_overrides() {
    use alacritty_terminal::vte::ansi::NamedColor;
    let mut palette = crate::settings::Appearance::default().terminal_palette(false);
    palette.foreground = 0xabcdef;
    palette.ansi[2] = 0x123456;
    let mut colors = Colors::default();
    assert_eq!(
        color(Color::Named(NamedColor::Foreground), &colors, &palette),
        palette.foreground
    );
    assert_eq!(color(Color::Indexed(2), &colors, &palette), palette.ansi[2]);
    assert_eq!(
        color(Color::Named(NamedColor::DimForeground), &colors, &palette),
        dim(palette.foreground, palette.background)
    );
    assert_eq!(
        color(Color::Indexed(181), &colors, &palette),
        terminal::indexed(181)
    );
    let sample = Rgb {
        r: 12,
        g: 34,
        b: 56,
    };
    colors[2] = Some(sample);
    assert_eq!(color(Color::Indexed(2), &colors, &palette), srgb(sample));
    assert_eq!(color(Color::Spec(sample), &colors, &palette), srgb(sample));
}

struct Frame {
    spans: Vec<Span>,
    cursor: Option<(Bounds<Pixels>, CursorShape)>,
}

fn cell_width(flags: Flags) -> usize {
    if flags.contains(Flags::WIDE_CHAR) {
        2
    } else {
        1
    }
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn merge_background_runs(spans: &[Span], default_bg: u32) -> Vec<(usize, usize, usize, u32)> {
    let mut runs: Vec<(usize, usize, usize, u32)> = Vec::new();
    for span in spans {
        if span.bg == default_bg {
            continue;
        }
        if let Some(last) = runs.last_mut()
            && last.0 == span.row
            && last.1 + last.2 == span.col
            && last.3 == span.bg
        {
            last.2 += span.width;
        } else {
            runs.push((span.row, span.col, span.width, span.bg));
        }
    }
    runs
}

impl Frame {
    // 只快照可见行。离开网格锁后再交给 GPUI 排字，以免大输出卡住 PTY 线程。
    fn capture(term: &Term<impl EventListener>, geo: &Geometry) -> Self {
        let theme = &geo.palette;
        let content = term.renderable_content();
        let cursor = point_to_viewport(content.display_offset, content.cursor.point)
            .filter(|p| p.line < term.screen_lines())
            .map(|p| {
                // Alacritty 已将落在宽字符尾格的光标移回首格。
                let width = cell_width(term.grid()[content.cursor.point].flags);
                (geo.cells(p.column.0, p.line, width), content.cursor.shape)
            });
        let mut spans: Vec<Span> = vec![];
        for cell in content.display_iter {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let Some(p) = point_to_viewport(content.display_offset, cell.point) else {
                continue;
            };
            let col = p.column.0;
            let flags = cell.flags;
            let selected = content.selection.is_some_and(|s| s.contains(cell.point));
            let mut bg = color(cell.bg, content.colors, theme);
            if cell.c == ' '
                && bg == theme.background
                && !selected
                && !flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES)
            {
                continue;
            }
            let mut fg = color(cell.fg, content.colors, theme);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut bg, &mut fg);
            }
            if flags.contains(Flags::DIM) {
                fg = dim(fg, bg);
            }
            if selected {
                bg = theme.selection;
                fg = theme.foreground;
            }
            let ch = if flags.contains(Flags::HIDDEN) || cell.c.is_control() {
                ' '
            } else {
                cell.c
            };
            let width = cell_width(flags);
            // 等宽 ASCII 可以整段绘制；宽字符与组合字符使用终端格坐标独立定位。
            if width == 1
                && ch.is_ascii()
                && cell.zerowidth().is_none()
                && let Some(last) = spans.last_mut()
                && last.row == p.line
                && last.col + last.width == col
                && last.fg == fg
                && last.bg == bg
                && last.flags == flags
                && last.text.is_ascii()
            {
                last.text.push(ch);
                last.width += 1;
                continue;
            }
            let mut text = ch.to_string();
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
            spans.push(Span {
                row: p.line,
                col,
                width,
                text,
                fg,
                bg,
                flags,
            });
        }
        Self { spans, cursor }
    }

    fn paint(
        self,
        geo: &Geometry,
        preedit: &str,
        focused: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scale = window.scale_factor().max(1.);
        let h = px(geo.ch);
        let face = terminal_font(geo.face.clone());
        // 紧凑行距下先合并绘制整段对齐底色，避免分数列宽在相邻格间露出背景缝隙。
        for (row, col, width, bg) in merge_background_runs(&self.spans, geo.palette.background) {
            window.paint_quad(fill(geo.snapped_cells(col, row, width, scale), rgb(bg)));
        }
        for span in self.spans {
            let rect = geo.snapped_cells(span.col, span.row, span.width, scale);
            if let Some(ch) = single_char(&span.text).filter(|&c| glyphs::is_custom(c)) {
                glyphs::paint(
                    ch,
                    rect,
                    span.fg,
                    geo.font,
                    scale,
                    span.flags.intersects(Flags::ALL_UNDERLINES),
                    window,
                );
                continue;
            }
            let mut face = face.clone();
            if span.flags.contains(Flags::BOLD) {
                face = face.bold();
            }
            if span.flags.contains(Flags::ITALIC) {
                face.style = gpui::FontStyle::Italic;
            }
            let run = TextRun {
                font: face,
                len: span.text.len(),
                color: rgb(span.fg).into(),
                background_color: None,
                underline: span
                    .flags
                    .intersects(Flags::ALL_UNDERLINES)
                    .then_some(UnderlineStyle {
                        color: None,
                        thickness: px(1.),
                        wavy: false,
                    }),
                strikethrough: None,
            };
            let force = span.text.is_ascii().then_some(px(geo.cw));
            let mask = span.glyph_mask(geo);
            let line =
                window
                    .text_system()
                    .shape_line(span.text.into(), px(geo.font), &[run], force);
            let mut origin = rect.origin;
            if force.is_none() {
                let extra = f32::from(rect.size.width) - f32::from(line.width);
                if extra > 0.5 / scale {
                    origin.x += px(Geometry::snap(extra * 0.5, scale));
                }
            }
            let _ = window.with_content_mask(mask, |window| {
                line.paint(origin, h, TextAlign::Left, None, window, cx)
            });
        }
        if focused && let Some((cursor, shape)) = self.cursor {
            let pos = cursor.origin;
            if !preedit.is_empty() {
                let run = TextRun {
                    font: face,
                    len: preedit.len(),
                    color: rgb(0xff9a86).into(),
                    background_color: Some(rgb(0x462c2a).into()),
                    underline: Some(UnderlineStyle {
                        color: None,
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    preedit.to_owned().into(),
                    px(geo.font),
                    &[run],
                    None,
                );
                let _ = line.paint(pos, h, TextAlign::Left, None, window, cx);
            } else if shape != CursorShape::Hidden {
                let color = geo.palette.cursor << 8;
                let (rect, c) = match shape {
                    CursorShape::Underline => (
                        Bounds::new(
                            point(pos.x, pos.y + h - px(2.)),
                            size(cursor.size.width, px(2.)),
                        ),
                        color | 0xff,
                    ),
                    CursorShape::Beam => (Bounds::new(pos, size(px(1.), h)), color | 0xff),
                    _ => (cursor, color | 0x9f),
                };
                window.paint_quad(fill(rect, gpui::rgba(c)));
            }
        }
    }
}

#[test]
fn wide_cursor_and_combining_marks_follow_the_same_grid_as_clicks() {
    use alacritty_terminal::{event::VoidListener, term::Config, vte::ansi::Processor};

    let palette = crate::settings::Appearance::default().terminal_palette(false);
    let bounds = Bounds::new(point(px(8.), px(27.)), size(px(140.), px(47.)));
    let geo = Geometry::from_cell(bounds, 6., 14., "Consolas".into(), palette);
    assert_eq!((geo.size.width, geo.size.height, geo.size.rows), (7, 15, 3));
    assert_eq!(geo.pos(0, 0).y, bounds.top() + px(1.));
    assert_eq!(geo.pos(0, 3).y, bounds.bottom() - px(1.));
    let mut term = Term::new(Config::default(), &geo.size, VoidListener);
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, "A中e\u{301}z\r\nY│█\x1b[1;3H".as_bytes());
    let frame = Frame::capture(&term, &geo);
    let spans: Vec<_> = frame
        .spans
        .iter()
        .map(|s| (s.row, s.col, s.width, s.text.as_str()))
        .collect();
    assert_eq!(
        spans,
        [
            (0, 0, 1, "A"),
            (0, 1, 2, "中"),
            (0, 3, 1, "e\u{301}"),
            (0, 4, 1, "z"),
            (1, 0, 1, "Y"),
            (1, 1, 1, "│"),
            (1, 2, 1, "█"),
        ]
    );
    let masks: Vec<_> = frame
        .spans
        .iter()
        .filter_map(|s| s.glyph_mask(&geo).map(|m| m.bounds))
        .collect();
    assert_eq!(masks, [geo.cells(1, 1, 1), geo.cells(2, 1, 1)]);
    let (cursor, _) = frame.cursor.unwrap();
    assert_eq!(cursor, geo.cells(1, 0, 2));
    let tail = cursor.bottom_right() - point(px(1.), px(1.));
    assert_eq!(geo.hit(tail), (2, 0, Side::Right));
    assert_eq!(geo.hit(cursor.bottom_right()), (3, 1, Side::Left));
}

fn resolve_scroll_lines(delta: ScrollDelta, height: f32, remainder: &mut f32) -> i32 {
    let height = height.max(1.);
    match delta {
        ScrollDelta::Lines(p) => {
            *remainder = 0.;
            if p.y == 0. {
                0
            } else {
                let rounded = p.y.round();
                let lines = if rounded == 0. { p.y.signum() } else { rounded };
                lines.clamp(-48., 48.) as i32
            }
        }
        ScrollDelta::Pixels(p) => {
            let dy = f32::from(p.y);
            if dy == 0. {
                return 0;
            }
            if *remainder != 0. && remainder.signum() != dy.signum() {
                *remainder = 0.;
            }
            *remainder += dy;
            let whole = (*remainder / height).trunc();
            *remainder -= whole * height;
            (whole as i32).clamp(-48, 48)
        }
    }
}

#[test]
fn snapped_cells_share_exact_edges_across_fractional_widths_and_scales() {
    let palette = crate::settings::Appearance::default().terminal_palette(false);
    let bounds = Bounds::new(point(px(318.3), px(132.4)), size(px(600.), px(440.)));
    let geo = Geometry::from_cell(bounds, 7.83, 14., "Consolas".into(), palette);
    for scale in [1., 1.25, 1.5, 2.] {
        let mut prev_right = None;
        for col in 0..30 {
            let cell = geo.snapped_cells(col, 2, 1, scale);
            if let Some(right) = prev_right {
                assert_eq!(cell.left(), right);
            }
            prev_right = Some(cell.right());
        }
    }
}

#[test]
fn merge_background_runs_coalesces_adjacent_same_color_cells() {
    let spans = vec![
        Span {
            row: 0,
            col: 0,
            width: 1,
            text: "A".into(),
            fg: 0xffffff,
            bg: 0x112233,
            flags: Flags::empty(),
        },
        Span {
            row: 0,
            col: 1,
            width: 2,
            text: "中".into(),
            fg: 0xffffff,
            bg: 0x112233,
            flags: Flags::empty(),
        },
        Span {
            row: 0,
            col: 3,
            width: 1,
            text: " ".into(),
            fg: 0xffffff,
            bg: 0x000000,
            flags: Flags::empty(),
        },
        Span {
            row: 0,
            col: 4,
            width: 1,
            text: "B".into(),
            fg: 0xffffff,
            bg: 0x445566,
            flags: Flags::empty(),
        },
    ];
    assert_eq!(
        merge_background_runs(&spans, 0x000000),
        vec![(0, 0, 3, 0x112233), (0, 4, 1, 0x445566)]
    );
}

#[test]
fn pixel_scroll_accumulates_smoothly_and_resets_on_direction_flip() {
    let mut rem = 0.;
    assert_eq!(
        resolve_scroll_lines(ScrollDelta::Pixels(point(px(0.), px(6.))), 15., &mut rem),
        0
    );
    assert_eq!(
        resolve_scroll_lines(ScrollDelta::Pixels(point(px(0.), px(6.))), 15., &mut rem),
        0
    );
    assert_eq!(
        resolve_scroll_lines(ScrollDelta::Pixels(point(px(0.), px(6.))), 15., &mut rem),
        1
    );
    assert!((rem - 3.).abs() < 1e-4);
    assert_eq!(
        resolve_scroll_lines(ScrollDelta::Pixels(point(px(0.), px(-6.))), 15., &mut rem),
        0
    );
    assert!((rem + 6.).abs() < 1e-4);
    assert_eq!(
        resolve_scroll_lines(ScrollDelta::Lines(point(0., 3.)), 15., &mut rem),
        3
    );
    assert_eq!(rem, 0.);
}

impl Workspace {
    fn terminal_mouse(&self, id: u64, action: Mouse, pos: Point<Pixels>, mods: Modifiers) -> bool {
        // Shift 留给宿主选区。已经交给 CLI 的按下必须有对应松开，哪怕指针已移出窗格。
        let release = action == Mouse::Release;
        if !release
            && (mods.shift
                || (cfg!(target_os = "macos") && mods.alt)
                || !self.visible(id)
                || self.menu.is_some()
                || self.find.is_some())
        {
            return false;
        }
        let Some(tab) = self.tab(id) else {
            return false;
        };
        let (Some(g), Some(session)) = (&tab.geometry, tab.session()) else {
            return false;
        };
        if !release && !g.bounds.contains(&pos) {
            return false;
        }
        let (col, row, _) = g.hit(pos);
        session.report_mouse(action, (col, row), mods.alt, mods.control)
    }

    fn drag_select(&self, id: u64, pos: Point<Pixels>, kind: Option<SelectionType>) {
        if let Some(tab) = self.tab(id)
            && let Some(g) = &tab.geometry
            && let Some(session) = tab.session()
        {
            let (col, row, side) = g.hit(pos);
            session.select(col, row, side, kind);
        }
    }

    pub(crate) fn terminal_grid(&self, id: u64, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let input = view.clone();
        let hover_view = view.clone();
        let focus = self.focus.clone();
        // 单击只建立选区起点，松开后高亮仍可保留；两者都不是正在选字。
        let pointer = if self.selecting.as_ref().is_some_and(|s| s.id == id)
            && self.session(id).is_some_and(Session::has_selection)
        {
            gpui::CursorStyle::IBeam
        } else {
            gpui::CursorStyle::Arrow
        };
        let release = move |inside: bool| {
            move |ui: &mut Workspace, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(mut gesture) = ui.selecting.take_if(|s| s.id == id) {
                    gesture.moved(e.position);
                    if inside
                        && let Some((_, link)) = gesture.link
                        && ui.active() == Some(id)
                        && ui.menu.is_none()
                        && ui.confirm.is_none()
                        && !cx.has_active_drag()
                        && !ui.session(id).is_some_and(Session::has_selection)
                        && ui.terminal_link(id, e.position).as_ref() == Some(&link)
                    {
                        ui.open_terminal_link(id, link, cx);
                    }
                    cx.notify();
                } else {
                    ui.terminal_mouse(id, Mouse::Release, e.position, e.modifiers);
                }
            }
        };
        let active = self.active() == Some(id)
            && self.find.is_none()
            && self.menu.is_none()
            && self.tree_edit.is_none();
        let preedit = if active {
            self.preedit.clone()
        } else {
            String::new()
        };
        div()
            .relative()
            .size_full()
            .pr(px(scrollbar::WIDTH))
            .overflow_hidden()
            .cursor(pointer)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, event: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.focus_tab(id, cx);
                    let link = (event.click_count == 1 && links::shortcut(event.modifiers))
                        .then(|| ui.terminal_link(id, event.position))
                        .flatten()
                        .map(|link| (event.position, link));
                    if link.is_none()
                        && ui.terminal_mouse(id, Mouse::Press, event.position, event.modifiers)
                    {
                        ui.selecting = None;
                        return;
                    }
                    ui.selecting = Some(Gesture { id, link });
                    let kind = match event.click_count {
                        2 => SelectionType::Semantic,
                        3.. => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    ui.drag_select(id, event.position, Some(kind));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                if cx.has_active_drag() {
                    return;
                }
                // 窗口外松开时，系统不一定会派发 MouseUp。
                if e.pressed_button.is_none() && ui.selecting.take().is_some() {
                    cx.notify();
                }
                if let Some(gesture) = &mut ui.selecting
                    && gesture.id == id
                    && e.pressed_button == Some(MouseButton::Left)
                {
                    gesture.moved(e.position);
                    ui.drag_select(id, e.position, None);
                    cx.notify();
                } else if ui.selecting.is_none() {
                    let action = match e.pressed_button {
                        None => Mouse::Move,
                        Some(MouseButton::Left) => Mouse::Drag,
                        _ => return,
                    };
                    ui.terminal_mouse(id, action, e.position, e.modifiers);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release(true)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release(false)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&ui.focus, cx);
                    ui.select_tab(id, cx);
                    if ui.active() != Some(id) {
                        return;
                    }
                    if ui.session(id).is_some_and(Session::has_selection) {
                        ui.copy_and_clear(cx);
                    } else {
                        ui.open_terminal_menu(id, e.position, cx);
                    }
                }),
            )
            .on_scroll(cx.listener(move |ui, e: &ScrollEvent, _, cx| {
                let height = terminal_line_height(f32::from(ui.prefs.font_size));
                if e.modifiers.control {
                    let dy = f32::from(e.delta.pixel_delta(px(height)).y);
                    if dy != 0. {
                        ui.zoom(dy.signum() as i8, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id) else {
                    return;
                };
                let delta = resolve_scroll_lines(e.delta, height, &mut tab.scroll_remainder);
                if delta != 0 && !ui.terminal_mouse(id, Mouse::Wheel(delta), e.position, e.modifiers)
                {
                    ui.scroll(id, delta, cx);
                }
                cx.stop_propagation();
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        view.update(cx, |ui, cx| {
                            let geo = Geometry::measure(
                                bounds,
                                ui.prefs.font_size,
                                &ui.prefs.appearance,
                                ui.prefs.light,
                                window,
                            );
                            let tab = ui.tabs.iter_mut().find(|t| t.id == id)?;
                            let changed = tab.geometry.as_ref().is_none_or(|g| g.size != geo.size);
                            tab.geometry = Some(geo.clone());
                            let crate::workspace::Process::Open(session) = &mut tab.process else {
                                return None;
                            };
                            session.resize(geo.size);
                            let term = session.term.lock();
                            let frame = Frame::capture(&term, &geo);
                            let hover =
                                (ui.selecting.is_none() && !cx.has_active_drag()).then(|| {
                                    let hit =
                                        window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
                                    let pos = window.mouse_position();
                                    (
                                        hit,
                                        links::highlight(
                                            &term,
                                            &geo,
                                            pos,
                                            &session.cwd,
                                            session.wsl.as_ref(),
                                        ),
                                    )
                                });
                            drop(term);
                            if active {
                                ui.cursor = frame.cursor.map(|(bounds, _)| bounds);
                            }
                            if changed {
                                let next = cx.weak_entity();
                                window.on_next_frame(move |_, cx| {
                                    let _ = next.update(cx, |_, cx| cx.notify());
                                });
                            }
                            Some((geo, frame, hover))
                        })
                    },
                    move |bounds, snapshot, window, cx| {
                        if active {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, input),
                                cx,
                            );
                        }
                        if let Some((geo, frame, hover)) = snapshot {
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                frame.paint(
                                    &geo,
                                    &preedit,
                                    active && focus.is_focused(window),
                                    window,
                                    cx,
                                );
                                if let Some((hit, lines)) = hover {
                                    links::paint(hover_view, id, hit, lines, &geo, window, cx);
                                }
                            });
                        }
                    },
                )
                .size_full(),
            )
            .children(self.terminal_scrollbar(id, cx))
    }
}
