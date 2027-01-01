//! Project form fields. Selection, scrolling and hit testing live in `find::line`.
use super::*;
use crate::find::Input;
use gpui::{MouseButton, MouseDownEvent};

impl Workspace {
    pub(in crate::editor) fn editor_line_field(
        &self,
        e: &Editor,
        index: usize,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let listing = index == 2 && e.picker == Some(Picker::Args);
        let active = e.index == index && e.pending.is_none() && (e.picker.is_none() || listing);
        // The form also reacts to a press: it closes menus and toggles recent arguments.
        let input = Input {
            active,
            bubble: true,
            ..self.line_input(&e.fields[index], hint)
        };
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
            .child(self.text_input(input, p, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, event: &MouseDownEvent, window, cx| {
                    if let Some(editor) = &mut ui.editor
                        && editor.pending.is_none()
                    {
                        if !active {
                            editor.fields[index].press(event.position);
                        }
                        editor.index = index;
                        editor.proxy.blur();
                        editor.picker = None;
                        ui.preedit.clear();
                        if index == 2
                            && !listing
                            && ui.editor.as_ref().is_some_and(Editor::terminal)
                        {
                            ui.toggle_picker(Picker::Args, cx);
                        }
                        window.focus(&ui.focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
    }
}
