//! ListState 持有唯一的滚动位置；未测量行用高度提示，不为绘制滑块遍历正文。
use crate::style::{Theme, row};
use gpui::{
    Bounds, DispatchPhase, Div, HitboxBehavior, IntoElement, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, canvas, fill, point, prelude::*, px, rgba, size,
};

pub(super) fn pane(
    key: &'static str,
    state: ListState,
    content: impl IntoElement,
    p: Theme,
) -> Div {
    let last_width = state.viewport_bounds().size.width;
    let track = canvas(
        move |bounds, window, cx| {
            let anchor = window.use_keyed_state(key, cx, |_, _| None::<f32>);
            let hit = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
            (hit, anchor)
        },
        move |bounds, (hit, anchor), window, _cx| {
            // GPUI 0.3 在首帧和宽度变化时清空未测量项的 size_hint。等列表布局后
            // 再给离屏行补估计高度，避免滑块只在已渲染的十几行之间移动。
            if state.viewport_bounds().size.width != last_width {
                state
                    .clone()
                    .with_uniform_item_height(px(if key == "history-scroll" { 72. } else { 96. }));
            }
            let height = f32::from(bounds.size.height);
            let max = f32::from(state.max_offset_for_scrollbar().y);
            if height <= 26. || max <= 0. {
                if state.is_scrollbar_dragging() {
                    state.scrollbar_drag_ended();
                }
                return;
            }
            let length = (height * height / (max + height)).max(26.);
            let travel = (height - length).max(1.);
            let top =
                travel * (-f32::from(state.scroll_px_offset_for_scrollbar().y) / max).clamp(0., 1.);
            let hovered = hit.is_hovered(window);
            let thick = hovered || state.is_scrollbar_dragging();
            let width = if thick { 6. } else { 4. };
            let rect = Bounds::new(
                point(
                    bounds.left() + px((8. - width) * 0.5),
                    bounds.top() + px(top),
                ),
                size(px(width), px(length)),
            );
            window.paint_quad(
                fill(rect, rgba(p.sub << 8 | if thick { 0xb0 } else { 0x58 })).corner_radii(px(3.)),
            );
            let offset = move |y: f32, grab: f32| {
                point(px(0.), px(-max * ((y - grab) / travel).clamp(0., 1.)))
            };
            let list = state.clone();
            let drag = anchor.clone();
            let area = hit.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                if phase == DispatchPhase::Bubble
                    && e.button == MouseButton::Left
                    && area.is_hovered(w)
                {
                    let y = f32::from(e.position.y - bounds.top());
                    let grab = if (top..=top + length).contains(&y) {
                        y - top
                    } else {
                        length * 0.5
                    };
                    list.scrollbar_drag_started();
                    drag.write(cx, Some(grab));
                    list.set_offset_from_scrollbar(offset(y, grab));
                    w.refresh();
                    w.prevent_default();
                    cx.stop_propagation();
                }
            });
            let list = state.clone();
            let drag = anchor.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if list.is_scrollbar_dragging() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        if let Some(grab) = *drag.read(cx) {
                            list.set_offset_from_scrollbar(offset(
                                f32::from(e.position.y - bounds.top()),
                                grab,
                            ));
                            cx.stop_propagation();
                        }
                    } else {
                        list.scrollbar_drag_ended();
                        drag.write(cx, None);
                    }
                    w.refresh();
                } else if hovered != hit.is_hovered(w) {
                    w.refresh();
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture
                    && e.button == MouseButton::Left
                    && state.is_scrollbar_dragging()
                {
                    state.scrollbar_drag_ended();
                    anchor.write(cx, None);
                    w.refresh();
                }
            });
        },
    )
    .w(px(8.))
    .h_full()
    .flex_none();
    row()
        .flex_1()
        .w_full()
        .min_h_0()
        .min_w_0()
        .items_stretch()
        .child(content)
        .child(track)
}
