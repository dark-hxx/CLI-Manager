pub(crate) mod scrollbar;

use crate::{
    settings::terminal::TerminalPalette,
    terminal::{self, Mouse, Session, Size},
    workspace::Workspace,
};
use alacritty_terminal::{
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
            .unwrap_or(f * 0.56)
            .max(5.);
        Self::from_cell(bounds, cw, f, face, appearance.terminal_palette(light))
    }

    fn from_cell(
        bounds: Bounds<Pixels>,
        cw: f32,
        font: f32,
        face: gpui::SharedString,
        palette: TerminalPalette,
    ) -> Self {
        let ch = (font * 1.42).ceil();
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
fn pane_hit_testing_tracks_grid_after_resize_and_font_zoom() {
    let palette = crate::settings::Appearance::default().terminal_palette(true);
    for (origin, width, font, advance, cols, rows) in [
        (318., 600., 15., 9., 66, 20),
        (720., 254., 18., 11., 23, 16),
        (318., 600., 12., 7., 85, 24),
    ] {
        let bounds = Bounds::new(point(px(origin), px(132.)), size(px(width), px(440.)));
        let grid = Geometry::from_cell(bounds, advance, font, "Consolas".into(), palette);
        assert_eq!((grid.size.cols, grid.size.rows), (cols, rows));
        assert_eq!(grid.hit(grid.pos(4, 3)), (4, 3, Side::Left));
        let right = grid.pos(4, 3) + point(px(advance * 0.75), px(1.));
        assert_eq!(grid.hit(right), (4, 3, Side::Right));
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
    cursor: Option<(usize, usize, CursorShape)>,
}

impl Frame {
    // 只快照可见行。离开网格锁后再交给 GPUI 排字，以免大输出卡住 PTY 线程。
    fn capture(session: &Session, theme: &TerminalPalette) -> Self {
        let term = session.term.lock();
        let content = term.renderable_content();
        let cursor = point_to_viewport(content.display_offset, content.cursor.point)
            .filter(|p| p.line < term.screen_lines())
            .map(|p| (p.column.0, p.line, content.cursor.shape));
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
            let width = if flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            // 等宽 ASCII 可以整段绘制；宽字符与组合字符使用终端格坐标独立定位。
            if ch.is_ascii()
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

    fn paint(self, geo: Geometry, preedit: &str, focused: bool, window: &mut Window, cx: &mut App) {
        let h = px(geo.ch);
        let w = px(geo.cw);
        let face = font(geo.face.clone());
        for span in self.spans {
            let origin = geo.pos(span.col, span.row);
            if span.bg != geo.palette.background {
                window.paint_quad(fill(
                    Bounds::new(origin, size(w * span.width as f32, h)),
                    rgb(span.bg),
                ));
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
            let force = span.text.is_ascii().then_some(w);
            let line =
                window
                    .text_system()
                    .shape_line(span.text.into(), px(geo.font), &[run], force);
            let _ = line.paint(origin, h, TextAlign::Left, None, window, cx);
        }
        if focused && let Some((col, row, shape)) = self.cursor {
            let pos = geo.pos(col, row);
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
                        Bounds::new(point(pos.x, pos.y + h - px(2.)), size(w, px(2.))),
                        color | 0xff,
                    ),
                    CursorShape::Beam => (Bounds::new(pos, size(px(2.), h)), color | 0xff),
                    _ => (Bounds::new(pos, size(w, h)), color | 0x9f),
                };
                window.paint_quad(fill(rect, gpui::rgba(c)));
            }
        }
    }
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
        let focus = self.focus.clone();
        let release =
            move |ui: &mut Workspace, e: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>| {
                if ui.selecting == Some(id) {
                    ui.selecting = None;
                } else {
                    ui.terminal_mouse(id, Mouse::Release, e.position, e.modifiers);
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
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, event: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.focus_tab(id, cx);
                    if ui.terminal_mouse(id, Mouse::Press, event.position, event.modifiers) {
                        ui.selecting = None;
                        return;
                    }
                    ui.selecting = Some(id);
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
                if ui.selecting == Some(id) && e.pressed_button == Some(MouseButton::Left) {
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
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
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
                let dy = f32::from(e.delta.pixel_delta(px(24.)).y);
                if dy == 0. {
                    return;
                }
                if e.modifiers.control {
                    ui.zoom(dy.signum() as i8, cx);
                } else {
                    let lines = (dy.abs() / 24.).round().clamp(1., 48.);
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
                            let crate::workspace::Process::Open(session) = &mut tab.process else {
                                return None;
                            };
                            session.resize(geo.size);
                            let frame = Frame::capture(session, &geo.palette);
                            if active {
                                ui.cursor = frame.cursor.map(|(col, row, _)| {
                                    Bounds::new(geo.pos(col, row), size(px(geo.cw), px(geo.ch)))
                                });
                            }
                            if changed {
                                let next = cx.weak_entity();
                                window.on_next_frame(move |_, cx| {
                                    let _ = next.update(cx, |_, cx| cx.notify());
                                });
                            }
                            Some((geo, frame))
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
                        if let Some((geo, frame)) = snapshot {
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                frame.paint(
                                    geo,
                                    &preedit,
                                    active && focus.is_focused(window),
                                    window,
                                    cx,
                                )
                            });
                        }
                    },
                )
                .size_full(),
            )
            .children(self.terminal_scrollbar(id, cx))
    }
}
