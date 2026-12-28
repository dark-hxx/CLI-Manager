//! Project fields share one shaped line for painting and mouse hit testing.
use super::*;
use gpui::{
    ContentMask, ElementInputHandler, MouseDownEvent, Pixels, ShapedLine, TextAlign, TextRun,
    canvas, fill,
};
use std::{cell::RefCell, rc::Rc};

struct Hit {
    line: ShapedLine,
    origin: Pixels,
    composition: std::ops::Range<usize>,
}

impl Hit {
    fn position(&self, x: Pixels) -> usize {
        let at = self.line.closest_index_for_x(x - self.origin);
        if at <= self.composition.start {
            at
        } else if at < self.composition.end {
            self.composition.start
        } else {
            at - self.composition.len()
        }
    }
}

fn scroll_offset(caret: Pixels, width: Pixels) -> Pixels {
    (caret - width + px(2.)).max(px(0.))
}

#[test]
fn long_fields_keep_the_insertion_point_inside_the_clip() {
    assert_eq!(scroll_offset(px(30.), px(100.)), px(0.));
    let offset = scroll_offset(px(600.), px(100.));
    assert_eq!(px(600.) - offset, px(98.));
    assert_eq!(scroll_offset(px(0.), px(0.)), px(2.));
}

impl Workspace {
    pub(super) fn editor_line_field(
        &self,
        e: &Editor,
        index: usize,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let active = e.index == index && e.pending.is_none() && e.picker.is_none();
        let line = &e.fields[index];
        let caret = line.caret();
        let all = line.all;
        let mut value = line.query.clone();
        let preedit = if active { self.preedit.as_str() } else { "" };
        // A composition replaces the highlighted value, just like committed input.
        let composition = if all { 0 } else { caret };
        if all && !preedit.is_empty() {
            value.clear();
        }
        value.insert_str(composition, preedit);
        let composition = composition..composition + preedit.len();
        let cursor = if preedit.is_empty() {
            caret
        } else {
            composition.end
        };
        let selected = all && preedit.is_empty();
        let placeholder = value.is_empty();
        let shown = if placeholder { hint.to_owned() } else { value };
        let hit = Rc::new(RefCell::new(None::<Hit>));
        let geometry = hit.clone();
        let focus = self.focus.clone();
        let view = cx.entity();
        let input = view.clone();
        let drawing = canvas(
            move |bounds, window, cx| {
                let font_size = window.rem_size() * (13. / 16.);
                let run = TextRun {
                    len: shown.len(),
                    font: window.text_style().font(),
                    color: rgb(if placeholder { p.muted } else { p.text }).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window
                    .text_system()
                    .shape_line(shown.into(), font_size, &[run], None);
                let x = if placeholder {
                    px(0.)
                } else {
                    shaped.x_for_index(cursor)
                };
                let offset = if active && !all {
                    scroll_offset(x, bounds.size.width)
                } else {
                    px(0.)
                };
                let origin = point(bounds.left() - offset, bounds.top());
                let rect = Bounds::new(
                    point(origin.x + x, bounds.top() + px(1.)),
                    size(px(1.5), px(17.)),
                );
                if active {
                    view.update(cx, |ui, _| ui.cursor = Some(rect));
                }
                *geometry.borrow_mut() = Some(Hit {
                    line: shaped.clone(),
                    origin: origin.x,
                    composition,
                });
                (shaped, origin, rect)
            },
            move |bounds, (shaped, origin, rect), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if active && selected && !placeholder {
                        window.paint_quad(fill(
                            Bounds::new(origin, size(shaped.width, px(19.))),
                            rgb(p.active),
                        ));
                    }
                    let _ = shaped.paint(origin, px(19.), TextAlign::Left, None, window, cx);
                    if active {
                        window.paint_quad(fill(rect, rgb(p.accent)));
                    }
                });
                if active {
                    window.handle_input(&focus, ElementInputHandler::new(rect, input), cx);
                }
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(19.));
        row()
            .id(("field", index))
            .h(px(36.))
            .flex_1()
            .min_w_0()
            .px(px(9.))
            .border_2()
            .border_color(rgb(if active {
                if e.error.is_some() { p.red } else { p.accent }
            } else {
                p.line
            }))
            .rounded_lg()
            .bg(rgb(p.panel))
            .overflow_hidden()
            .cursor_text()
            .child(drawing)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, event: &MouseDownEvent, window, cx| {
                    if let Some(editor) = &mut ui.editor
                        && editor.pending.is_none()
                    {
                        if let Some(hit) = hit.borrow().as_ref() {
                            editor.fields[index].place_caret(hit.position(event.position.x));
                        }
                        editor.index = index;
                        editor.proxy.blur();
                        editor.picker = None;
                        ui.preedit.clear();
                        window.focus(&ui.focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
    }
}
