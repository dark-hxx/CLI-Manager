//! 滚动条只改变当前窗格的回滚位置，不经过可能给 TUI 发送方向键的滚轮路径。
use crate::{
    style::{ScrollReveal, icon, row},
    workspace::Workspace,
};
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::{Dimensions, Scroll},
    term::TermMode,
};
use gpui::{
    Bounds, CursorStyle, DispatchPhase, Div, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};

pub(crate) const WIDTH: f32 = 10.;

#[derive(Clone, Copy)]
struct Scrollback {
    history: usize,
    rows: usize,
    offset: usize,
}

impl Scrollback {
    fn read(term: &Term<impl EventListener>) -> Option<Self> {
        let history = term.history_size();
        (history > 0 && !term.mode().contains(TermMode::ALT_SCREEN)).then(|| Self {
            history,
            rows: term.screen_lines(),
            offset: term.grid().display_offset(),
        })
    }

    // 窗口顶行在回滚中的位置。停在底部或停留在历史中时，新输出都不算滚动。
    fn reveal_position(self) -> f32 {
        if self.offset == 0 {
            -1.
        } else {
            (self.history - self.offset) as f32
        }
    }

    fn thumb(self, track: f32) -> Thumb {
        let height = (track * self.rows as f32 / (self.rows + self.history) as f32)
            .max(20.)
            .min((track - 1.).max(0.));
        let travel = track - height;
        Thumb {
            top: travel * (1. - self.offset as f32 / self.history as f32),
            height,
            travel,
        }
    }
}

#[derive(Clone, Copy)]
struct Thumb {
    top: f32,
    height: f32,
    travel: f32,
}

impl Thumb {
    fn grab(self, y: f32) -> f32 {
        if (self.top..=self.top + self.height).contains(&y) {
            y - self.top
        } else {
            self.height * 0.5
        }
    }

    fn position(self, y: f32, grab: f32) -> f32 {
        ((y - grab) / self.travel.max(1.)).clamp(0., 1.)
    }
}

fn seek(term: &mut Term<impl EventListener>, position: f32) -> bool {
    // 拖动期间可能有新输出或已切换到备用屏，按当前网格重算目标。
    let Some(scroll) = Scrollback::read(term) else {
        return false;
    };
    let target = ((1. - position) * scroll.history as f32).round() as usize;
    if target == scroll.offset {
        return false;
    }
    term.scroll_display(if target == 0 {
        Scroll::Bottom
    } else {
        Scroll::Delta(target as i32 - scroll.offset as i32)
    });
    true
}

impl Workspace {
    fn seek_terminal(&self, id: u64, position: f32, cx: &mut Context<Self>) {
        if self.visible(id)
            && let Some(session) = self.session(id)
            && seek(&mut session.term.lock(), position)
        {
            cx.notify();
        }
    }

    pub(super) fn terminal_scrollbar(&self, id: u64, cx: &Context<Self>) -> Option<Div> {
        let scroll = Scrollback::read(&self.session(id)?.term.lock())?;
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let fg = palette.foreground;
        let bg = palette.background;
        let view = cx.entity();
        let track = canvas(
            move |bounds, window, cx| {
                let drag = window.use_keyed_state(("terminal-drag", id), cx, |_, _| None::<f32>);
                let hit = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
                let reveal = window
                    .use_keyed_state(("terminal-reveal", id), cx, |_, _| ScrollReveal::default());
                (hit, drag, reveal)
            },
            move |bounds, (hit, drag, reveal), window, cx| {
                window.set_cursor_style(CursorStyle::Arrow, &hit);
                let hovered = hit.is_hovered(window);
                let expanded = hovered || drag.read(cx).is_some();
                let recent =
                    reveal.update(cx, |state, cx| state.track(scroll.reveal_position(), cx));
                let width = if expanded { WIDTH } else { 4. };
                let thumb = scroll.thumb(f32::from(bounds.size.height));
                let rect = Bounds::new(
                    point(
                        bounds.left() + px((WIDTH - width) / 2.),
                        bounds.top() + px(thumb.top),
                    ),
                    size(px(width), px(thumb.height)),
                );
                let alpha = if expanded { 0x97 } else { 0x62 };
                // 默认隐藏：滚动后短暂显示，指针移到右侧轨道或拖动时保持显示。
                if expanded || recent {
                    window
                        .paint_quad(fill(rect, rgba(fg << 8 | alpha)).corner_radii(px(width / 2.)));
                }

                let origin = bounds.top();
                let anchor = drag.clone();
                let pane = view.clone();
                let area = hit.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && e.button == MouseButton::Left
                        && area.is_hovered(window)
                    {
                        let y = f32::from(e.position.y - origin);
                        let grab = thumb.grab(y);
                        anchor.write(cx, Some(grab));
                        pane.update(cx, |ui, cx| {
                            ui.seek_terminal(id, thumb.position(y, grab), cx)
                        });
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
                // 捕获阶段不依赖指针仍在轨道内；移出或跨窗格松手也结束同一次拖动。
                let anchor = drag.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if let Some(grab) = *anchor.read(cx) {
                        if e.pressed_button != Some(MouseButton::Left) {
                            anchor.write(cx, None);
                            return;
                        }
                        let y = f32::from(e.position.y - origin);
                        view.update(cx, |ui, cx| {
                            ui.seek_terminal(id, thumb.position(y, grab), cx)
                        });
                        cx.stop_propagation();
                    } else if hovered != hit.is_hovered(window) {
                        window.refresh();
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
        )
        .size_full();
        let bar = div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(WIDTH))
            .child(track);
        if scroll.offset == 0 {
            return Some(bar);
        }
        let p = self.prefs.appearance.theme(self.prefs.light);
        let alpha = if self.has_terminal_background() && self.background_visible(id) {
            0xc7
        } else {
            0xeb
        };
        let button = row()
            .id(("terminal-bottom", id))
            .absolute()
            .bottom(px(3.))
            .right(px(WIDTH + 2.))
            .size(px(28.))
            .justify_center()
            .rounded_full()
            .block_mouse_except_scroll()
            .border_1()
            .border_color(rgba(fg << 8 | 0x3d))
            .bg(rgba(bg << 8 | alpha))
            .shadow_md()
            .hover(move |s| s.bg(rgb(crate::settings::mix(bg, fg, 10))))
            .cursor_pointer()
            .child(icon("ArrowDown", 14., fg))
            .tooltip(p.tip(self.t("跳转到底部", "Scroll to bottom")))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |ui, _, _, cx| ui.seek_terminal(id, 1., cx)));
        Some(bar.child(button))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Size;
    use alacritty_terminal::{event::VoidListener, term::Config, vte::ansi::Processor};

    #[test]
    fn drag_preserves_grab_and_reaches_both_edges() {
        let thumb = Scrollback {
            history: 100,
            rows: 25,
            offset: 25,
        }
        .thumb(200.);
        assert_eq!(thumb.height, 40.);
        let grab = thumb.grab(125.);
        assert_eq!(grab, 5.);
        assert_eq!(thumb.position(125., grab), 0.75);
        assert_eq!(thumb.position(-10., grab), 0.);
        assert_eq!(thumb.position(220., grab), 1.);
        assert_eq!(thumb.position(100., thumb.grab(100.)), 0.5);
        let tiny = Scrollback {
            history: 10_000,
            rows: 25,
            offset: 0,
        }
        .thumb(200.);
        assert_eq!((tiny.top, tiny.height), (180., 20.));
    }

    #[test]
    fn new_output_does_not_count_as_scrolling() {
        let at = |history, offset| {
            Scrollback {
                history,
                rows: 25,
                offset,
            }
            .reveal_position()
        };
        assert_eq!(at(10, 0), at(90, 0));
        assert_eq!(at(50, 20), at(60, 30));
        assert_ne!(at(50, 0), at(50, 1));
        assert_ne!(at(50, 50), at(50, 0));
    }

    #[test]
    fn scrolling_follows_live_history_and_ignores_alternate_screen() {
        let size = Size {
            rows: 3,
            ..Size::INITIAL
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        assert!(Scrollback::read(&term).is_none());
        parser.advance(&mut term, b"1\r\n2\r\n3\r\n4\r\n5");
        assert_eq!(Scrollback::read(&term).unwrap().offset, 0);
        assert!(seek(&mut term, 0.));
        assert_eq!(term.grid().display_offset(), 2);
        parser.advance(&mut term, b"\r\n6\r\n7");
        assert!(seek(&mut term, 0.5));
        assert_eq!(term.grid().display_offset(), 2);
        parser.advance(&mut term, b"\x1b[?1049h");
        assert!(Scrollback::read(&term).is_none());
        assert!(!seek(&mut term, 1.));
        parser.advance(&mut term, b"\x1b[?1049l");
        assert!(seek(&mut term, 1.));
        assert_eq!(term.grid().display_offset(), 0);
    }
}
