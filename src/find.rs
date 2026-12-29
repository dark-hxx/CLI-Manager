use crate::{
    style::{CROSS, SEARCH, Theme, icon, row, text},
    workspace::Workspace,
};
use gpui::{
    Context, Div, ElementInputHandler, FontWeight, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, canvas, prelude::*, px, rgb,
};
use std::ops::Range;

#[derive(Clone, Default)]
pub struct Line {
    pub query: String,
    caret: usize,
    anchor: Option<usize>,
    pub all: bool,
}

impl Line {
    pub(crate) fn caret(&self) -> usize {
        self.caret
    }

    pub(crate) fn place_caret(&mut self, byte: usize) {
        let at = self.grapheme_boundary(byte);
        self.caret = at;
        self.anchor = None;
        self.all = false;
    }

    fn grapheme_boundary(&self, byte: usize) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        self.query
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain(std::iter::once(self.query.len()))
            .take_while(|&at| at <= byte)
            .last()
            .unwrap_or(0)
    }

    pub(crate) fn selection(&self) -> Range<usize> {
        if self.all {
            return 0..self.query.len();
        }
        let anchor = self.anchor.unwrap_or(self.caret);
        anchor.min(self.caret)..anchor.max(self.caret)
    }

    pub(crate) fn selected(&self) -> bool {
        self.all || !self.selection().is_empty()
    }

    pub(crate) fn begin_selection(&mut self, byte: usize) {
        let at = self.grapheme_boundary(byte);
        self.caret = at;
        self.anchor = Some(at);
        self.all = false;
    }

    pub(crate) fn extend_selection(&mut self, byte: usize) {
        if self.anchor.is_none() {
            self.anchor = Some(self.caret);
        }
        self.caret = self.grapheme_boundary(byte);
        self.all = false;
    }

    fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub(crate) fn masked(&self) -> Self {
        Self {
            query: "•".repeat(self.query.chars().count()),
            caret: self.query[..self.caret].chars().count() * '•'.len_utf8(),
            anchor: self
                .anchor
                .map(|at| self.query[..at].chars().count() * '•'.len_utf8()),
            all: self.all,
        }
    }
    pub fn from_text(query: String) -> Self {
        Self {
            caret: query.len(),
            anchor: None,
            all: !query.is_empty(),
            query,
        }
    }
    pub fn insert(&mut self, input: &str, max: usize) {
        let range = if self.all {
            0..self.query.len()
        } else {
            self.selection()
        };
        if !range.is_empty() {
            self.query.drain(range.clone());
            self.caret = range.start;
            self.clear_selection();
        }
        self.all = false;
        let remaining = max.saturating_sub(self.query.chars().count());
        let piece: String = input
            .chars()
            .take_while(|c| !c.is_control())
            .take(remaining)
            .collect();
        self.query.insert_str(self.caret, &piece);
        self.caret += piece.len();
    }

    pub fn edit(&mut self, key: &str) {
        if self.selected() && matches!(key, "backspace" | "delete") {
            let range = self.selection();
            self.query.drain(range.clone());
            self.caret = range.start;
            self.anchor = None;
            self.all = false;
            return;
        }
        let prev = self.query[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at);
        let next = self.query[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        match key {
            "left" => self.caret = if self.all { 0 } else { prev },
            "right" => self.caret = if self.all { self.query.len() } else { next },
            "home" => self.caret = 0,
            "end" => self.caret = self.query.len(),
            "backspace" => {
                self.query.drain(prev..self.caret);
                self.caret = prev;
            }
            "delete" => {
                self.query.drain(self.caret..next);
            }
            _ => return,
        }
        self.anchor = None;
        self.all = false;
    }
}

#[derive(Default)]
pub struct Find {
    line: Line,
    matched: Option<bool>,
}
impl Find {
    pub fn insert(&mut self, input: &str) {
        self.line.insert(input, 256);
        self.matched = None;
    }
}

impl Workspace {
    pub fn line_field(
        &self,
        line: &Line,
        placeholder: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        self.line_field_with_preedit(line, placeholder, &self.preedit, p, cx)
    }

    pub(crate) fn line_field_with_preedit(
        &self,
        line: &Line,
        placeholder: &str,
        preedit: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let focus = self.focus.clone();
        let input = cx.entity();
        let view = input.clone();
        let line = line.clone();
        let geometry = std::rc::Rc::new(std::cell::RefCell::new(
            None::<(gpui::ShapedLine, gpui::Pixels)>,
        ));
        let geometry_paint = geometry.clone();
        let geometry_down = geometry.clone();
        let geometry_move = geometry.clone();
        let dragging = std::rc::Rc::new(std::cell::RefCell::new(false));
        let dragging_down = dragging.clone();
        let dragging_move = dragging.clone();
        let dragging_up = dragging.clone();
        let dragging_up_out = dragging.clone();
        let caret = canvas(
            move |bounds, _, cx| view.update(cx, |ui, _| ui.cursor = Some(bounds)),
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, input), cx);
            },
        )
        .w(px(1.5))
        .h(px(17.))
        .flex_none()
        .bg(rgb(p.accent));
        row()
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .px(px(9.))
            .bg(rgb(p.panel))
            .border_2()
            .border_color(rgb(p.accent))
            .rounded(px(9.))
            .overflow_hidden()
            .whitespace_nowrap()
            .when(line.selected() && preedit.is_empty(), |el| {
                let range = line.selection();
                el.child(text(&line.query[..range.start], 13., p.text).flex_none())
                    .child(
                        text(&line.query[range.clone()], 13., p.text)
                            .bg(rgb(p.active))
                            .flex_none(),
                    )
                    .child(text(&line.query[range.end..], 13., p.text).truncate())
            })
            .when(!line.selected(), |el| {
                let (left, right) = line.query.split_at(line.caret());
                el.child(
                    row()
                        .min_w_0()
                        .overflow_hidden()
                        .justify_end()
                        .child(text(left, 13., p.text).flex_none()),
                )
                .child(text(preedit, 13., p.accent).flex_none())
                .child(caret)
                .child(text(right, 13., p.text).truncate())
            })
            .when(line.query.is_empty() && preedit.is_empty(), |el| {
                el.child(text(placeholder, 13., p.muted).pl(px(4.)))
            })
    }
}

impl Workspace {
    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.active().and_then(|id| self.session(id)).is_none() {
            self.show(self.t("当前没有可搜索的终端", "No terminal to search"), cx);
            return;
        }
        self.reset_input();
        self.find = Some(Find::default());
        cx.notify();
    }

    fn submit_find(&mut self, newer: bool, cx: &mut Context<Self>) {
        let Some(session) = self.active().and_then(|id| self.session(id)) else {
            return;
        };
        let Some(find) = &self.find else { return };
        if find.line.query.is_empty() || !self.preedit.is_empty() {
            return;
        }
        let found = session.find(&find.line.query, newer, find.matched == Some(true));
        if let Some(find) = &mut self.find {
            find.matched = Some(found);
            find.line.all = false;
        }
        cx.notify();
    }

    pub fn find_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        match key.key.as_str() {
            "escape" => self.reset_input(),
            "enter" => self.submit_find(key.modifiers.shift, cx),
            "a" | "f" if key.modifiers.control => find.line.all = true,
            "v" if key.modifiers.control => self.paste(cx),
            "c" if key.modifiers.control && find.line.all => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(find.line.query.clone()));
            }
            "c" if key.modifiers.control => self.copy(cx),
            name => {
                find.line.edit(name);
                if matches!(name, "delete" | "backspace") {
                    find.matched = None;
                }
            }
        }
        cx.notify();
    }

    pub fn find_bar(&self, find: &Find, p: Theme, cx: &Context<Self>) -> Div {
        let field = self.line_field(
            &find.line,
            self.t("查找终端内容 · Enter", "Find in terminal · Enter"),
            p,
            cx,
        );
        row()
            .h(px(crate::terminal_tabs::BAR_HEIGHT))
            .flex_none()
            .px(px(12.))
            .gap(px(8.))
            .bg(rgb(p.rail))
            .child(p.home(SEARCH, 16., p.accent))
            .child(field)
            .when(find.matched == Some(false), |el| {
                el.child(
                    text(self.t("未找到", "No match"), 12., p.red).font_weight(FontWeight::MEDIUM),
                )
            })
            .child(
                p.button("older", "")
                    .child(icon("ArrowUp", 14., p.sub))
                    .child(self.t("较早", "Older"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.submit_find(false, cx))),
            )
            .child(
                p.button("newer", "")
                    .child(icon("ArrowDown", 14., p.sub))
                    .child(self.t("较新", "Newer"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.submit_find(true, cx))),
            )
            .child(
                p.icon_button("close-find", CROSS)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.reset_input();
                        cx.notify();
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_selection_replaces_and_deletes_grapheme_aligned_text() {
        let mut line = Line::from_text("ab中😀d".into());
        line.begin_selection(1);
        line.extend_selection(6);
        assert_eq!(&line.query[line.selection()], "b中");
        line.insert("X", 80);
        assert_eq!(line.query, "aX😀d");
        line.begin_selection(1);
        line.extend_selection(2);
        line.edit("delete");
        assert_eq!(line.query, "a😀d");
    }

    #[test]
    fn mouse_caret_clears_select_all_and_preserves_grapheme_boundaries() {
        let mut line = Line::from_text("中e\u{301}😀文".into());
        line.place_caret(3);
        assert!(!line.all);
        line.insert("A", 80);
        assert_eq!(line.query, "中Ae\u{301}😀文");
        line.place_caret(6); // Inside the combining mark: stay before e + accent.
        assert_eq!(line.caret(), 4);
        line.place_caret(usize::MAX);
        assert_eq!(line.caret(), line.query.len());
        line.place_caret(0);
        line.insert("前", 80);
        assert_eq!(line.query, "前中Ae\u{301}😀文");
        line.all = true;
        line.insert("替换", 80);
        assert_eq!(line.query, "替换");
    }

    #[test]
    fn edit_by_unicode_scalar_and_limit_single_line_paste() {
        let mut find = Line::default();
        find.insert("中文😀\r\nnext", 256);
        find.edit("left");
        find.edit("backspace");
        find.insert("A", 256);
        assert_eq!(find.query, "中A😀");
        find.edit("delete");
        assert_eq!(find.query, "中A");
        find.all = true;
        find.insert(&"船".repeat(300), 256);
        assert_eq!(find.query, "船".repeat(256));
    }
}
