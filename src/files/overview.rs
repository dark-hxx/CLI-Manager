//! One paint pass for the overview, bounded by the visible track height.
use super::{editor::Draft, *};
use gpui::{
    Bounds, DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollEvent, canvas, fill, point, rgba, size,
};

#[derive(Clone, Copy)]
struct Track {
    height: f32,
    thumb: f32,
    top: f32,
    max: f32,
}

impl Track {
    fn new(height: f32, offset: f32, max: f32) -> Self {
        let thumb = (height * height / (height + max).max(1.))
            .max(14.)
            .min(height);
        let top = offset.clamp(0., max) / max.max(1.) * (height - thumb);
        Self {
            height,
            thumb,
            top,
            max,
        }
    }
    fn seek(self, y: f32, grab: f32) -> f32 {
        ((y - grab) / (self.height - self.thumb).max(1.)).clamp(0., 1.) * self.max
    }
}

impl Workspace {
    pub(super) fn register_document_zoom(
        zoom: gpui::Entity<Self>,
        bounds: Bounds<gpui::Pixels>,
        window: &mut gpui::Window,
    ) {
        window.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
            if phase != DispatchPhase::Capture
                || !(e.modifiers.control || cfg!(target_os = "macos") && e.modifiers.platform)
                || !bounds.contains(&e.position)
                || zoom.read(cx).menu.is_some()
                || zoom.read(cx).confirm.is_some()
            {
                return;
            }
            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
            if dy != 0. {
                zoom.update(cx, |ui, cx| {
                    ui.zoom_document(if dy > 0. { 1 } else { -1 }, cx)
                });
            }
            w.prevent_default();
            cx.stop_propagation();
        });
    }

    pub(super) fn overview(&self, d: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        let scroll = d.scroll.0.borrow().base_handle.clone();
        let opened = self
            .files
            .active_draft
            .as_ref()
            .and_then(|k| self.files.drafts.get(k))
            .map_or(0, |d| d.opened);
        let track = canvas(
            move |bounds, window, cx| {
                let hit = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
                let drag =
                    window.use_keyed_state(("file-map", opened as usize), cx, |_, _| None::<f32>);
                (hit, drag)
            },
            move |bounds, (hit, drag), window, cx| {
                let Some(d) = view.read(cx).files.current_draft() else {
                    return;
                };
                let rows = &d.layout.rows;
                if rows.is_empty() {
                    return;
                }
                let height = f32::from(bounds.size.height);
                let width = f32::from(bounds.size.width);
                let track = Track::new(
                    height,
                    -f32::from(scroll.offset().y),
                    f32::from(scroll.max_offset().y),
                );
                let count = rows.len().min((height / 1.6) as usize).max(1);
                // Scrollable documents use the same coordinate space as the thumb.
                let step = if track.max > 0. {
                    height / count as f32
                } else {
                    (height / count as f32).min(2.5)
                };
                let caret = d.layout.at(d.buffer.caret);
                let mut hit_index = 0;
                for i in 0..count {
                    let start = i * rows.len() / count;
                    let end = (i + 1) * rows.len() / count;
                    let row = &rows[start];
                    let y = bounds.top() + px(step * i as f32);
                    let scale = (width - 8.) / d.layout.columns as f32;
                    let length = (row.columns - row.indent) as f32 * scale;
                    if length > 0. {
                        let x = bounds.left() + px(2. + scale * row.indent as f32);
                        let color = if row.state != Default::default() {
                            p.green
                        } else if row.indent > 0 {
                            p.sub
                        } else {
                            p.blue
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(x, y), size(px(length), px(1.))),
                            rgba(color << 8 | 0x82),
                        ));
                    }
                    let matches = &d.search.matches;
                    while hit_index < matches.len() && matches[hit_index].end <= row.bytes.start {
                        hit_index += 1;
                    }
                    if matches
                        .get(hit_index)
                        .is_some_and(|m| m.start < rows[end - 1].bytes.end)
                    {
                        window.paint_quad(fill(
                            Bounds::new(point(bounds.right() - px(6.), y), size(px(5.), px(2.))),
                            rgb(0xe19a28),
                        ));
                    }
                    if (start..end).contains(&caret) {
                        window.paint_quad(fill(
                            Bounds::new(point(bounds.left(), y), size(bounds.size.width, px(1.))),
                            rgb(p.accent),
                        ));
                    }
                }
                Self::register_document_zoom(view.clone(), scroll.bounds(), window);
                if track.max <= 0. {
                    return;
                }
                let thumb = Bounds::new(
                    point(bounds.left(), bounds.top() + px(track.top)),
                    size(bounds.size.width, px(track.thumb)),
                );
                window.paint_quad(fill(thumb, rgba(p.text << 8 | 0x16)));
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.right() - px(5.), thumb.top()),
                        size(px(5.), thumb.size.height),
                    ),
                    rgba(p.text << 8 | 0x66),
                ));
                let anchor = drag.clone();
                let handle = scroll.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase == DispatchPhase::Bubble
                        && hit.is_hovered(w)
                        && e.button == MouseButton::Left
                    {
                        let y = f32::from(e.position.y - bounds.top());
                        let grab = if thumb.contains(&e.position) {
                            y - track.top
                        } else {
                            track.thumb / 2.
                        };
                        anchor.write(cx, Some(grab));
                        handle.set_offset(point(px(0.), px(-track.seek(y, grab))));
                        w.refresh();
                        cx.stop_propagation();
                    }
                });
                let anchor = drag.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(grab) = *anchor.read(cx)
                    {
                        if e.pressed_button != Some(MouseButton::Left) {
                            anchor.write(cx, None);
                            return;
                        }
                        scroll.set_offset(point(
                            px(0.),
                            px(-track.seek(f32::from(e.position.y - bounds.top()), grab)),
                        ));
                        w.refresh();
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && drag.read(cx).is_some()
                    {
                        drag.write(cx, None);
                    }
                });
            },
        );
        col()
            .flex_none()
            .h_full()
            .w(px(d.layout.map))
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(track.size_full())
    }
}

#[test]
fn thumb_preserves_grip_and_reaches_both_ends() {
    let track = Track::new(400., 800., 1600.);
    assert_eq!(track.seek(track.top + 10., 10.), 800.);
    assert_eq!(track.seek(-200., 10.), 0.);
    assert_eq!(track.seek(700., 10.), 1600.);
}
