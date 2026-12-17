use super::{Draft, Field, Workspace};
use crate::{files::text_buffer::Buffer, style::*};
use gpui::{
    ClipboardItem, Div, Keystroke, ListHorizontalSizingBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, UniformListScrollHandle, prelude::*, px, rgb, uniform_list,
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Slot {
    Startup,
    Environment,
    HistoryPrompt,
    Common,
    Full,
    Document,
    Headers,
    Notes,
    Body,
}

impl Slot {
    fn field(self) -> Option<Field> {
        Some(match self {
            Self::Document => Field::Document,
            Self::Headers => Field::Headers,
            Self::Notes => Field::Notes,
            Self::Body => Field::Body,
            _ => return None,
        })
    }
}

pub(crate) struct Code {
    pub buffer: Buffer,
    scroll: UniformListScrollHandle,
    pub error: bool,
    pub touched: bool,
}
impl Code {
    pub(crate) fn plain(raw: &str) -> Self {
        let mut code = Self::new(raw);
        code.buffer.notes = true;
        code
    }

    pub fn new(raw: &str) -> Self {
        Self {
            buffer: Buffer::document(raw),
            scroll: Default::default(),
            error: false,
            touched: false,
        }
    }
    pub fn raw(&self) -> &str {
        &self.buffer.text
    }
    pub fn insert(&mut self, s: &str) {
        let b = &mut self.buffer;
        self.error = b.edit(s).is_err();
        self.touched |= !self.error;
        b.reveal_in(&self.scroll);
    }
    pub fn key(&mut self, k: &Keystroke, cx: &mut Context<Workspace>) -> bool {
        let ctrl = k.modifiers.control;
        let name = k.key.as_str();
        let b = &mut self.buffer;
        match name {
            "a" if ctrl => b.select_all(),
            "c" | "x" if ctrl => {
                let range = b.selection();
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(b.text[range].into()));
                    if name == "x" {
                        self.insert("")
                    }
                }
            }
            "v" if ctrl => {
                if let Some(s) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.insert(&s)
                }
            }
            "z" | "y" if ctrl => {
                b.history(name == "y" || k.modifiers.shift);
                self.error = false;
            }
            "enter" if !ctrl => self.insert("\n"),
            "delete" | "backspace" => {
                if b.selection().is_empty() {
                    b.navigate(
                        if name == "backspace" { "left" } else { "right" },
                        true,
                        false,
                    );
                }
                self.insert("");
            }
            "left" | "right" | "up" | "down" | "pageup" | "pagedown" | "home" | "end" => {
                b.navigate(name, k.modifiers.shift, ctrl)
            }
            _ => return false,
        }
        self.buffer.reveal_in(&self.scroll);
        cx.notify();
        true
    }
}

impl Workspace {
    fn code_mut(&mut self, slot: Slot, activate: bool) -> Option<&mut Code> {
        if matches!(slot, Slot::Startup | Slot::Environment) {
            let e = self.editor.as_mut()?;
            let startup = slot == Slot::Startup;
            if !e.terminal() || e.pending.is_some() || (startup && !e.startup_visible()) {
                return None;
            }
            let index = if startup { 4 } else { 3 };
            if activate {
                e.picker = None;
                e.proxy.blur();
                e.index = index;
            }
            if e.index != index {
                return None;
            }
            return Some(if startup {
                &mut e.startup
            } else {
                &mut e.environment
            });
        }
        if slot == Slot::HistoryPrompt {
            return self.history_prompt_mut(activate);
        }
        if let Some(field) = slot.field() {
            let Draft::Managed(form) = &mut self.editor.as_mut()?.draft else {
                return None;
            };
            if activate {
                form.active = field;
                form.key_menu = false;
                form.auth_menu = false;
                form.showing = false;
            }
            if form.active != field {
                return None;
            }
            form.codes.get_mut(&field)
        } else {
            self.catalog.code_mut(slot)
        }
    }
    pub(crate) fn code_box(
        &self,
        slot: Slot,
        code: &Code,
        active: bool,
        height: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let b = &code.buffer;
        let p = if matches!(
            slot,
            Slot::Notes | Slot::HistoryPrompt | Slot::Startup | Slot::Environment
        ) {
            p
        } else {
            Theme {
                bg: 0xffffff,
                rail: 0xf3f5f8,
                muted: 0x08709b,
                accent: 0x005595,
                primary: 0xadd6ff,
                on_primary: 0x111111,
                ..Theme::new(true)
            }
        };
        let handle = code.scroll.0.borrow().base_handle.clone();
        let list = uniform_list(
            format!("code-{slot:?}"),
            b.lines.len(),
            cx.processor(move |ui, range: Range<usize>, _, cx| {
                let current = if slot == Slot::Startup {
                    ui.editor.as_ref().map(|e| &e.startup)
                } else if slot == Slot::Environment {
                    ui.editor.as_ref().map(|e| &e.environment)
                } else if slot == Slot::HistoryPrompt {
                    ui.history_prompt()
                } else if let Some(field) = slot.field() {
                    ui.editor.as_ref().and_then(|e| match &e.draft {
                        Draft::Managed(f) => f.codes.get(&field),
                        _ => None,
                    })
                } else {
                    ui.catalog.code(slot)
                };
                let Some(code) = current else {
                    return Vec::new();
                };
                let b = &code.buffer;
                let width =
                    f32::from(code.scroll.0.borrow().base_handle.bounds().size.width).max(80.);
                range
                    .filter(|&i| i < b.lines.len())
                    .map(|i| {
                        let line = ui
                            .buffer_line(b, i, active && i == b.row(), p, cx)
                            .id(format!("{slot:?}-{i}"))
                            .min_w(px(width))
                            .pr(px(25.))
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&ui.focus, cx);
                                    ui.preedit.clear();
                                    if let Some(d) = ui.code_mut(slot, true)
                                        && i < d.buffer.lines.len()
                                    {
                                        let at =
                                            d.buffer.position_in(&d.scroll, i, e.position.x.into());
                                        d.buffer.jump(at, e.modifiers.shift);
                                        if e.click_count >= 2 {
                                            d.buffer.anchor = d.buffer.lines[i].start;
                                            d.buffer.caret = d.buffer.lines[i].end;
                                        }
                                    }
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                                if e.pressed_button == Some(MouseButton::Left)
                                    && let Some(d) = ui.code_mut(slot, false)
                                    && i < d.buffer.lines.len()
                                {
                                    let at =
                                        d.buffer.position_in(&d.scroll, i, e.position.x.into());
                                    d.buffer.jump(at, true);
                                    cx.notify();
                                }
                            }));
                        row().h(px(b.line_height())).child(line)
                    })
                    .collect()
            }),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(b.widest))
        .track_scroll(&code.scroll)
        .flex_1()
        .min_h_0();
        col()
            .w_full()
            .min_w_0()
            .flex_none()
            .gap(px(4.))
            .child(
                col()
                    .h(px(height))
                    .py(px(5.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if active { p.accent } else { p.line }))
                    .bg(rgb(p.bg))
                    .overflow_hidden()
                    .cursor_text()
                    .on_scroll(move |e, _, cx| {
                        let dy = f32::from(e.delta.pixel_delta(px(18.)).y);
                        let top = -f32::from(handle.offset().y);
                        let max = f32::from(handle.max_offset().y);
                        if dy > 0. && top > 0. || dy < 0. && top < max {
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, _, window, cx| {
                            window.focus(&ui.focus, cx);
                            ui.preedit.clear();
                            if let Some(d) = ui.code_mut(slot, true) {
                                d.buffer.jump(d.buffer.text.len(), false);
                                d.buffer.reveal_in(&d.scroll);
                            }
                            cx.notify();
                        }),
                    )
                    .child(list),
            )
            .when(code.error, |el| {
                el.child(text(
                    self.t(
                        "未插入：文档超过 512 KiB 或含无效控制字符",
                        "Not inserted: document exceeds 512 KiB or contains control characters",
                    ),
                    12.,
                    p.red,
                ))
            })
    }
}
