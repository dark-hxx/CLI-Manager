mod links;
pub(crate) use links::Gesture;
pub(crate) mod powerline;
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
    App, Bounds, ContentMask, ElementInputHandler, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, TextAlign, TextRun, UnderlineStyle,
    Window, canvas, div, fill, font, point, prelude::*, px, rgb, size,
};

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
        let face = gpui::SharedString::from(appearance.mono_font().to_owned());
        let font_id = window.text_system().resolve_font(&font(face.clone()));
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
        let h = px(geo.ch);
        let face = font(geo.face.clone());
        // 紧凑行距下，先画全部底色，避免后一行的选区或 ANSI 背景盖住字形下沿。
        for span in &self.spans {
            if span.bg != geo.palette.background {
                window.paint_quad(fill(
                    geo.cells(span.col, span.row, span.width),
                    rgb(span.bg),
                ));
            }
        }
        for mut span in self.spans {
            let origin = geo.pos(span.col, span.row);
            let cell = geo.cells(span.col, span.row, span.width);
            if let Some(ch) = span.text.chars().next()
                && powerline::paint(ch, cell, span.fg, window)
            {
                // 图形已画好，留一个空格走原流程，下划线照常显示。
                span.text = " ".to_owned();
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
                let dy = f32::from(e.delta.pixel_delta(px(height)).y);
                if dy == 0. {
                    return;
                }
                if e.modifiers.control {
                    ui.zoom(dy.signum() as i8, cx);
                } else {
                    let lines = (dy.abs() / height).round().clamp(1., 48.);
                    let delta = (lines * dy.signum()) as i32;
                    if !ui.terminal_mouse(id, Mouse::Wheel(delta), e.position, e.modifiers) {
                        ui.scroll(id, delta, cx);
                    }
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
                            let remote = tab.is_remote();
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
                                            (!remote).then_some(session.cwd.as_path()),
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
