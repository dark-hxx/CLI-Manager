//! In-document search. Tree search and terminal find have separate input owners.
use super::{editor::Draft, text_buffer::Buffer, *};
use crate::{find::Line, style::CROSS};
use gpui::Keystroke;
use regex::{Regex, RegexBuilder};

const LIMIT: usize = 10_000;
const FIELD_LIMIT: usize = 1024;

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Query,
    Replacement,
}

#[derive(Default)]
pub(super) struct Search {
    shown: bool,
    expanded: bool,
    focus: Option<Field>,
    query: Line,
    replacement: Line,
    case: bool,
    word: bool,
    pattern: bool,
    compiled: Option<Regex>,
    pub(super) matches: Vec<Range<usize>>,
    revision: u64,
    truncated: bool,
    invalid: bool,
}

impl Search {
    pub(super) fn blur(&mut self) {
        self.focus = None;
    }
    pub(super) fn focused(&self) -> bool {
        self.focus.is_some()
    }
    fn field(&mut self, field: Field) -> &mut Line {
        match field {
            Field::Query => &mut self.query,
            Field::Replacement => &mut self.replacement,
        }
    }

    fn open(&mut self, b: &mut Buffer, replace: bool) {
        let selected = &b.text[b.selection()];
        if !selected.is_empty() && !selected.contains(['\r', '\n']) && selected.len() <= FIELD_LIMIT
        {
            self.query = Line::from_text(selected.into());
        }
        self.shown = true;
        self.expanded = replace;
        self.query.select_all();
        self.focus = Some(Field::Query);
        self.refresh(b, true);
    }

    pub(super) fn insert(&mut self, b: &mut Buffer, value: &str) -> bool {
        let Some(field) = self.focus else {
            return false;
        };
        self.field(field).insert(value, FIELD_LIMIT);
        if field == Field::Query {
            self.refresh(b, true);
        }
        true
    }

    fn refresh(&mut self, b: &mut Buffer, select: bool) {
        self.matches.clear();
        self.revision = b.revision;
        self.compiled = None;
        self.truncated = false;
        self.invalid = false;
        if self.query.query.is_empty() {
            return;
        }
        let mut source = if self.pattern {
            self.query.query.clone()
        } else {
            regex::escape(&self.query.query)
        };
        if self.word {
            source = format!(r"\b(?:{source})\b");
        }
        let Ok(regex) = RegexBuilder::new(&source)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .size_limit(2 * 1024 * 1024)
            .build()
        else {
            self.invalid = true;
            return;
        };
        let start = b.lines[0].start;
        for m in regex.find_iter(&b.text[start..]) {
            if m.is_empty() {
                continue;
            }
            let range = m.start() + start..m.end() + start;
            let splits_crlf =
                |at: usize| at > 0 && b.text.as_bytes().get(at - 1..=at) == Some(b"\r\n");
            if splits_crlf(range.start) || splits_crlf(range.end) {
                continue;
            }
            if self.matches.len() == LIMIT {
                self.truncated = true;
                break;
            }
            self.matches.push(range);
        }
        self.compiled = Some(regex);
        if select {
            self.seek(b, b.selection().start);
        }
    }

    pub(super) fn sync(&mut self, b: &mut Buffer) {
        if self.shown && self.revision != b.revision {
            self.refresh(b, false);
        }
    }

    fn select(&mut self, b: &mut Buffer, index: usize) {
        if let Some(hit) = self.matches.get(index) {
            b.anchor = hit.start;
            b.caret = hit.end;
        }
    }
    fn seek(&mut self, b: &mut Buffer, from: usize) {
        let i = self.matches.partition_point(|m| m.start < from);
        self.select(b, if i == self.matches.len() { 0 } else { i });
    }
    fn step(&mut self, b: &mut Buffer, back: bool) {
        self.sync(b);
        let range = b.selection();
        if back {
            let i = self.matches.partition_point(|m| m.start < range.start);
            self.select(
                b,
                if i == 0 {
                    self.matches.len().saturating_sub(1)
                } else {
                    i - 1
                },
            );
        } else {
            self.seek(b, range.end);
        }
    }

    fn replace(&mut self, b: &mut Buffer, all: bool) -> Result<(), Issue> {
        self.sync(b);
        if self.matches.is_empty() || (all && self.truncated) {
            return Ok(());
        }
        let hits = if all {
            self.matches.as_slice()
        } else {
            let Ok(i) = self
                .matches
                .binary_search_by_key(&b.selection().start, |m| m.start)
            else {
                self.seek(b, b.selection().start);
                return Ok(());
            };
            if self.matches[i] != b.selection() {
                self.select(b, i);
                return Ok(());
            }
            &self.matches[i..=i]
        };
        let start = hits[0].start;
        let mut cursor = start;
        let mut result = String::new();
        for hit in hits {
            result.push_str(&b.text[cursor..hit.start]);
            if self.pattern {
                let regex = self.compiled.as_ref().ok_or(Issue::Changed)?;
                let offset = b.lines[0].start;
                let caps = regex
                    .captures_at(&b.text[offset..], hit.start - offset)
                    .ok_or(Issue::Changed)?;
                // Reject expansions that could allocate an unbounded capture repeatedly.
                if hit
                    .len()
                    .saturating_mul(self.replacement.query.matches('$').count())
                    > MAX_BYTES
                {
                    return Err(Issue::Large);
                }
                caps.expand(&self.replacement.query, &mut result);
            } else {
                result.push_str(&self.replacement.query);
            }
            if result.len() > MAX_BYTES {
                return Err(Issue::Large);
            }
            cursor = hit.end;
        }
        let next = start + result.len();
        b.replace_exact(start..cursor, result)?;
        self.refresh(b, false);
        if !all {
            self.seek(b, next);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Action {
    Expand,
    Case,
    Word,
    Regex,
    Prev,
    Next,
    Replace,
    All,
    Close,
}

impl Draft {
    fn search_action(&mut self, action: Action) {
        use self::Action::*;
        let s = &mut self.search;
        let b = &mut self.buffer;
        match action {
            Expand => {
                s.expanded = !s.expanded;
                s.focus = Some(if s.expanded {
                    Field::Replacement
                } else {
                    Field::Query
                });
            }
            Case | Word | Regex => {
                match action {
                    Case => s.case = !s.case,
                    Word => s.word = !s.word,
                    _ => s.pattern = !s.pattern,
                }
                s.refresh(b, true);
            }
            Prev | Next => s.step(b, matches!(action, Prev)),
            Replace | All if !self.saving => {
                let all = matches!(action, All);
                let revision = b.revision;
                self.error = s.replace(b, all).err();
                if all && revision != b.revision {
                    // A completed batch is a single document undo, not a field edit.
                    s.blur();
                }
            }
            Close => {
                s.shown = false;
                s.focus = None;
                s.matches.clear();
                s.compiled = None;
            }
            _ => {}
        }
        self.reveal();
    }
}

impl Workspace {
    pub(super) fn open_document_search(&mut self, replace: bool, cx: &mut Context<Self>) {
        self.reset_input();
        self.files.typing = true;
        if let Some(d) = self.files.draft_mut() {
            d.search.open(&mut d.buffer, replace);
            d.reveal();
        }
        cx.notify();
    }

    pub(super) fn document_search_key(
        &mut self,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let name = key.key.as_str();
        let m = key.modifiers;
        if m.control && !m.alt && !m.shift && matches!(name, "f" | "h") {
            self.open_document_search(name == "h", cx);
            return Some(true);
        }
        let d = self.files.draft_mut()?;
        if !d.search.shown || (m.control && matches!(name, "tab" | "w")) {
            return None;
        }
        let s = &mut d.search;
        if name == "escape" {
            d.search_action(Action::Close);
        } else if name == "f3" {
            d.search_action(if m.shift { Action::Prev } else { Action::Next });
        } else {
            let field = s.focus?;
            match name {
                "tab" if s.expanded => {
                    let next = if field == Field::Query {
                        Field::Replacement
                    } else {
                        Field::Query
                    };
                    s.focus = Some(next);
                    s.field(next).select_all();
                }
                "enter" if field == Field::Replacement => d.search_action(if m.control {
                    Action::All
                } else {
                    Action::Replace
                }),
                "enter" => d.search_action(if m.shift { Action::Prev } else { Action::Next }),
                "a" if m.control => s.field(field).select_all(),
                "s" if m.control => self.save_file_text(cx),
                "v" if m.control => self.paste(cx),
                "c" | "x" if m.control && s.field(field).selected() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        s.field(field).selected_text().to_owned(),
                    ));
                    if name == "x" {
                        s.field(field).edit("delete");
                        s.refresh(&mut d.buffer, true);
                    }
                }
                "home" | "end" | "left" | "right" | "delete" | "backspace" => {
                    s.field(field).edit(name);
                    if field == Field::Query && matches!(name, "delete" | "backspace") {
                        s.refresh(&mut d.buffer, true);
                        d.reveal();
                    }
                }
                _ => return Some(m.alt || m.control || matches!(name, "tab" | "up" | "down")),
            }
        }
        cx.notify();
        Some(true)
    }

    pub(super) fn search_strip(&self, d: &Draft, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let s = &d.search;
        if !s.shown {
            return None;
        }
        let field = |which: Field, placeholder: &'static str| {
            let line = if which == Field::Query {
                &s.query
            } else {
                &s.replacement
            };
            let active = self.files.typing && s.focus == Some(which);
            let base = if active {
                self.line_field(line, placeholder, p, cx)
            } else {
                row()
                    .flex_1()
                    .min_w_0()
                    .px(px(7.))
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .child(
                        if line.query.is_empty() {
                            text(placeholder, 12., p.muted)
                        } else {
                            text(&line.query, 12., p.text)
                        }
                        .truncate(),
                    )
            };
            base.h(px(26.)).cursor_text().on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.reset_input();
                    ui.files.typing = true;
                    if let Some(d) = ui.files.draft_mut() {
                        d.search.focus = Some(which);
                        d.search.field(which).press(e.position);
                    }
                    cx.notify();
                }),
            )
        };
        let button = |id: &'static str,
                      label: &'static str,
                      tip: &'static str,
                      action: Action,
                      on: bool,
                      enabled: bool| {
            row()
                .id(id)
                .h(px(24.))
                .min_w(px(24.))
                .px(px(4.))
                .flex_none()
                .justify_center()
                .rounded_md()
                .when(on, |r| r.bg(rgb(p.active)))
                .when(!enabled, |r| r.opacity(0.45))
                .child(text(label, 12., if on { p.accent } else { p.text }))
                .tooltip(p.tip(tip))
                .when(enabled, |r| {
                    r.cursor_pointer()
                        .hover(move |r| r.bg(rgb(p.hover)))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.files.typing {
                                ui.reset_input();
                                ui.files.typing = true;
                            }
                            if let Some(d) = ui.files.draft_mut() {
                                d.search_action(action);
                            }
                            cx.notify();
                        }))
                })
        };
        let has = !s.matches.is_empty();
        let count = if s.invalid {
            self.t("表达式错误", "Invalid").into()
        } else if s.query.query.is_empty() {
            String::new()
        } else if !has {
            self.t("无匹配", "No results").into()
        } else {
            format!(
                "{}/{}{}",
                s.matches
                    .binary_search_by_key(&d.buffer.selection().start, |r| r.start)
                    .ok()
                    .filter(|&i| s.matches[i] == d.buffer.selection())
                    .map_or(0, |i| i + 1),
                s.matches.len(),
                if s.truncated { "+" } else { "" }
            )
        };
        Some(
            col()
                .flex_none()
                .px(px(6.))
                .py(px(4.))
                .gap(px(3.))
                .bg(rgb(p.panel))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    row()
                        .min_w_0()
                        .gap(px(2.))
                        .child(button(
                            "expand-search",
                            if s.expanded { "⌄" } else { "›" },
                            self.t("切换替换", "Toggle replace"),
                            Action::Expand,
                            false,
                            true,
                        ))
                        .child(field(Field::Query, self.t("查找", "Find")))
                        .child(button(
                            "case",
                            "Aa",
                            self.t("区分大小写", "Match case"),
                            Action::Case,
                            s.case,
                            true,
                        ))
                        .child(button(
                            "word",
                            "ab",
                            self.t("全字匹配", "Whole word"),
                            Action::Word,
                            s.word,
                            true,
                        ))
                        .child(button(
                            "regex",
                            ".*",
                            self.t("正则表达式", "Regular expression"),
                            Action::Regex,
                            s.pattern,
                            true,
                        ))
                        .child(
                            text(count, 11., if has { p.sub } else { p.red })
                                .flex_none()
                                .px(px(4.)),
                        )
                        .child(button(
                            "prev-hit",
                            "↑",
                            self.t("上一个  Shift+F3", "Previous  Shift+F3"),
                            Action::Prev,
                            false,
                            has,
                        ))
                        .child(button(
                            "next-hit",
                            "↓",
                            self.t("下一个  F3", "Next  F3"),
                            Action::Next,
                            false,
                            has,
                        ))
                        .child(p.icon_button("close-search", CROSS).size(px(24.)).on_click(
                            cx.listener(|ui, _, _, cx| {
                                if let Some(d) = ui.files.draft_mut() {
                                    d.search_action(Action::Close);
                                }
                                ui.files.typing = true;
                                cx.notify();
                            }),
                        )),
                )
                .when(s.expanded, |el| {
                    el.child(
                        row()
                            .min_w_0()
                            .gap(px(4.))
                            .pl(px(26.))
                            .child(field(Field::Replacement, self.t("替换", "Replace")))
                            .child(button(
                                "replace-hit",
                                self.t("替换", "Replace"),
                                "Enter",
                                Action::Replace,
                                false,
                                has && !d.saving,
                            ))
                            .child(button(
                                "replace-all",
                                self.t("全部替换", "Replace all"),
                                if s.truncated {
                                    self.t("匹配过多", "Too many matches")
                                } else {
                                    "Ctrl+Enter"
                                },
                                Action::All,
                                false,
                                has && !s.truncated && !d.saving,
                            )),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_words_and_looping_respect_unicode() {
        let mut b = Buffer::document("foo food Foo 中文foo");
        let mut search = Search {
            word: true,
            ..Search::default()
        };
        search.open(&mut b, false);
        search.insert(&mut b, "foo");
        assert_eq!(search.matches, [0..3, 9..12]);
        search.step(&mut b, true);
        assert_eq!(b.selection(), 9..12);
        search.step(&mut b, false);
        assert_eq!(b.selection(), 0..3);
        search.case = true;
        search.refresh(&mut b, true);
        assert_eq!(search.matches.len(), 1);
    }
    #[test]
    fn captures_replace_all_is_one_undo_and_malformed_patterns_do_not_edit() {
        let mut b = Buffer::document("ab1 ab2");
        let mut s = Search {
            pattern: true,
            ..Default::default()
        };
        s.open(&mut b, true);
        s.insert(&mut b, r"ab(\d)");
        s.replacement.query = "$1!".into();
        s.replace(&mut b, true).unwrap();
        assert_eq!(b.text, "1! 2!");
        b.history(false);
        assert_eq!(b.text, "ab1 ab2");
        s.query.query = "[".into();
        s.refresh(&mut b, true);
        assert!(s.invalid);
        s.replace(&mut b, true).unwrap();
        assert_eq!(b.text, "ab1 ab2");
    }
    #[test]
    fn batch_preserves_bom_mixed_newlines_and_rejects_oversized_edits() {
        let temp = tempfile::tempdir().unwrap();
        let name = Path::new("sample");
        let original = "\u{feff}a\r\na\nb\ra";
        fs::write(temp.path().join(name), original).unwrap();
        let mut b = Buffer::new(read_text(temp.path(), name).unwrap());
        let mut s = Search::default();
        s.open(&mut b, true);
        s.insert(&mut b, "a");
        s.replacement.query = "文".into();
        s.replace(&mut b, true).unwrap();
        assert_eq!(b.text, "\u{feff}文\r\n文\nb\r文");
        b.history(false);
        s.replacement.query = "x".repeat(MAX_LINE_BYTES + 1);
        assert_eq!(s.replace(&mut b, true), Err(Issue::LongLine));
        assert_eq!(b.text, original);
        assert!(!b.dirty());
    }
}
