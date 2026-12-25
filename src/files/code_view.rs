//! The same GPUI-shaped line drives painting, cursor geometry and pointer hit tests.
use super::{editor::Draft, layout::Row, text_buffer::Buffer, *};
use gpui::{
    Bounds, ElementInputHandler, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, ShapedLine,
    TextAlign, TextRun, Window, canvas, fill, font, point, size,
};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

struct DisplayLine {
    shaped: ShapedLine,
    // Tab expansion and composition change byte offsets in the shaped string.
    offsets: Vec<(usize, usize)>,
    caret: Option<Pixels>,
}

impl DisplayLine {
    fn build(d: &Draft, visual: &Row, preedit: Option<&str>, p: Theme, window: &Window) -> Self {
        let b = &d.buffer;
        let line = &b.lines[visual.line];
        let span = &visual.bytes;
        let mut colors = vec![p.text; span.len()];
        d.layout
            .language
            .scan(&b.text[line.clone()], visual.state, |range, kind| {
                let a = (line.start + range.start).max(span.start);
                let z = (line.start + range.end).min(span.end);
                if a < z {
                    colors[a - span.start..z - span.start].fill(kind.color(p));
                }
            });
        let selected = b.selection();
        let matches = &d.search.matches;
        let mut m = matches.partition_point(|r| r.end <= span.start);
        let mut offsets = Vec::new();
        let mut runs = Vec::<TextRun>::new();
        let mut value = String::new();
        let face = font(crate::platform::CODE_FONT);
        let mut push = |s: &str, fg: u32, bg: Option<u32>| {
            if s.is_empty() {
                return;
            }
            let color = rgb(fg).into();
            let background_color = bg.map(|c| rgb(c).into());
            if let Some(run) = runs.last_mut()
                && run.color == color
                && run.background_color == background_color
            {
                run.len += s.len();
            } else {
                runs.push(TextRun {
                    font: face.clone(),
                    len: s.len(),
                    color,
                    background_color,
                    underline: None,
                    strikethrough: None,
                });
            }
        };
        let mut cursor = None;
        for (i, grapheme) in b.text[span.clone()]
            .grapheme_indices(true)
            .chain(std::iter::once((span.len(), "")))
        {
            let at = span.start + i;
            offsets.push((value.len(), at));
            if let Some(composition) = preedit
                && at == b.caret
            {
                push(composition, p.accent, None);
                value.push_str(composition);
                cursor = Some(value.len());
                if !composition.is_empty() {
                    offsets.push((value.len(), at));
                }
            }
            if grapheme.is_empty() {
                break;
            }
            while m < matches.len() && matches[m].end <= at {
                m += 1;
            }
            let hit = matches.get(m).is_some_and(|r| r.contains(&at));
            let (fg, bg) = if selected.contains(&at) {
                (p.on_primary, Some(p.primary))
            } else if hit {
                (
                    colors[i],
                    Some(if p.light_surface() {
                        0xffdf92
                    } else {
                        0x664a1e
                    }),
                )
            } else {
                (colors[i], None)
            };
            let display = if grapheme == "\t" { "    " } else { grapheme };
            push(display, fg, bg);
            value.push_str(display);
        }
        let shaped = window.text_system().shape_line(
            value.into(),
            px(f32::from(d.layout.size)),
            &runs,
            None,
        );
        let caret = cursor.map(|at| shaped.x_for_index(at));
        Self {
            shaped,
            offsets,
            caret,
        }
    }

    fn position(&self, x: Pixels) -> usize {
        let byte = self.shaped.closest_index_for_x(x);
        let next = self.offsets.partition_point(|(shown, _)| *shown < byte);
        if next == 0 {
            return self.offsets[0].1;
        }
        let prev = self.offsets[next - 1];
        let Some(after) = self.offsets.get(next) else {
            return prev.1;
        };
        if x - self.shaped.x_for_index(prev.0) < self.shaped.x_for_index(after.0) - x {
            prev.1
        } else {
            after.1
        }
    }
}

impl Workspace {
    pub(super) fn text_line(
        &self,
        d: &Draft,
        index: usize,
        p: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let visual = &d.layout.rows[index];
        let b = &d.buffer;
        let active =
            self.files.typing && !d.search.focused() && !d.saving && d.layout.at(b.caret) == index;
        let first = visual.bytes.start == b.lines[visual.line].start;
        let height = px(d.layout.height());
        let gutter = px(d.layout.gutter);
        let line = Rc::new(DisplayLine::build(
            d,
            visual,
            active.then_some(self.preedit.as_str()),
            p,
            window,
        ));
        let view = cx.entity();
        let input = view.clone();
        let focus = self.focus.clone();
        let drawing = line.clone();
        let caret = line.caret;
        let canvas = canvas(
            move |bounds, _, cx| {
                caret.map(|x| {
                    let rect = Bounds::new(
                        point(bounds.left() + x, bounds.top() + px(1.)),
                        size(px(1.5), height - px(2.)),
                    );
                    view.update(cx, |ui, _| ui.cursor = Some(rect));
                    rect
                })
            },
            move |bounds, caret, window, cx| {
                let line = &drawing.shaped;
                let _ =
                    line.paint_background(bounds.origin, height, TextAlign::Left, None, window, cx);
                let _ = line.paint(bounds.origin, height, TextAlign::Left, None, window, cx);
                if let Some(rect) = caret {
                    window.paint_quad(fill(rect, rgb(p.accent)));
                    window.handle_input(&focus, ElementInputHandler::new(rect, input), cx);
                }
            },
        )
        .flex_1()
        .h(height);
        let start = d.scroll.0.borrow().base_handle.bounds().left() + gutter;
        let drag = line.clone();
        let link = line.clone();
        let line_no = visual.line;
        let item = row()
            .id(("document-row", index))
            .w_full()
            .h(height)
            .cursor_text()
            .overflow_hidden()
            .when(active, |r| r.bg(rgb(p.rail)))
            .child(
                text(
                    if first {
                        (line_no + 1).to_string()
                    } else {
                        String::new()
                    },
                    f32::from(d.layout.size).min(16.) - 1.,
                    if active { p.accent } else { p.muted },
                )
                .w(gutter)
                .text_right()
                .pr(px(10.))
                .flex_none(),
            )
            .child(canvas)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    if e.modifiers.control
                        && e.position.x >= start
                        && e.position.x <= start + link.shaped.width
                    {
                        ui.source_link(link.position(e.position.x - start), cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    if !ui.files.typing {
                        ui.reset_input();
                        ui.files.typing = true;
                    }
                    ui.preedit.clear();
                    if let Some(d) = ui.files.draft_mut()
                        && !d.saving
                        && line_no < d.buffer.lines.len()
                    {
                        d.search.blur();
                        d.preferred_column = None;
                        let at = line.position(e.position.x - start);
                        let b = &mut d.buffer;
                        if e.position.x < start || e.click_count >= 3 {
                            b.anchor = b.lines[line_no].start;
                            b.caret = b.lines.get(line_no + 1).map_or(b.text.len(), |l| l.start);
                        } else if e.click_count == 2 {
                            let selection = word_at(b, line_no, at);
                            b.anchor = selection.start;
                            b.caret = selection.end;
                        } else if b.text.is_char_boundary(at) && at <= b.text.len() {
                            b.jump(at, e.modifiers.shift);
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                if ui.files.typing
                    && e.pressed_button == Some(MouseButton::Left)
                    && let Some(d) = ui.files.draft_mut()
                    && !d.saving
                    && !d.search.focused()
                {
                    let at = drag.position(e.position.x - start);
                    if d.buffer.text.is_char_boundary(at) {
                        d.buffer.jump(at, true);
                        cx.notify();
                    }
                }
            }));
        row().h(height).w_full().child(item)
    }

    pub(super) fn zoom_document(&mut self, step: i8, cx: &mut Context<Self>) {
        let default = self.prefs.appearance.general.size;
        self.files.zoom = if step == 0 {
            None
        } else {
            Some(
                self.files
                    .zoom
                    .unwrap_or(default)
                    .saturating_add_signed(step)
                    .clamp(8, 32),
            )
        };
        cx.notify();
    }
}

fn word_at(b: &Buffer, row: usize, at: usize) -> Range<usize> {
    let line = &b.lines[row];
    let raw = &b.text[line.clone()];
    raw.split_word_bound_indices()
        .map(|(offset, s)| line.start + offset..line.start + offset + s.len())
        .find(|r| r.contains(&at) || at == line.end && r.end == line.end)
        .unwrap_or_else(|| line.clone())
}
