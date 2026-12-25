use super::{Issue, text_buffer::Buffer};
use unicode_segmentation::UnicodeSegmentation;

fn indentation(s: &str) -> &str {
    &s[..s.len() - s.trim_start_matches([' ', '\t']).len()]
}

impl Buffer {
    pub(super) fn newline_with_indent(&mut self) -> Result<(), Issue> {
        let selection = self.selection();
        let row = self
            .lines
            .partition_point(|l| l.start <= selection.start)
            .saturating_sub(1);
        let prefix = &self.text[self.lines[row].start..selection.start];
        let base = indentation(prefix);
        let mut insert = format!("{}{base}", self.newline);
        let pair = match prefix.trim_end().chars().next_back() {
            Some('{') => Some('}'),
            Some('[') => Some(']'),
            Some('(') => Some(')'),
            _ => None,
        };
        if let Some(close) = pair {
            insert.push_str(if base.contains('\t') { "\t" } else { "    " });
            if self.text[selection.end..].starts_with(close) {
                let caret = selection.start + insert.len();
                insert.push_str(self.newline);
                insert.push_str(base);
                self.replace_exact(selection, insert)?;
                self.jump(caret, false);
                return Ok(());
            }
        }
        self.replace_exact(selection, insert)
    }

    pub(super) fn indent_rows(&mut self, outdent: bool) -> Result<(), Issue> {
        let range = self.selection();
        if range.is_empty() && !outdent {
            return self.edit("\t");
        }
        let first = self
            .lines
            .partition_point(|r| r.start <= range.start)
            .saturating_sub(1);
        let last = self
            .lines
            .partition_point(|r| r.start < range.end)
            .saturating_sub(1)
            .max(first);
        let from = self.lines[first].start;
        let to = self.lines[last].end;
        let mut result = String::new();
        let mut previous = from;
        let mut adjusted = self.caret;
        for line in &self.lines[first..=last] {
            result.push_str(&self.text[previous..line.start]);
            let content = &self.text[line.clone()];
            let prefix = indentation(content);
            if outdent {
                let remove = if prefix.starts_with('\t') {
                    1
                } else {
                    prefix.bytes().take_while(|b| *b == b' ').take(4).count()
                };
                result.push_str(&content[remove..]);
                adjusted = adjusted.saturating_sub(remove).max(from);
            } else {
                result.push_str(if prefix.starts_with('\t') {
                    "\t"
                } else {
                    "    "
                });
                result.push_str(content);
            }
            previous = line.end;
        }
        let reversed = self.caret < self.anchor;
        let end = from + result.len();
        self.replace_exact(from..to, result)?;
        if range.is_empty() {
            self.jump(adjusted, false);
        } else {
            // Removing indentation can join a preceding CR with a following LF.
            let (anchor, caret) = if reversed { (end, from) } else { (from, end) };
            self.jump(anchor, false);
            self.jump(caret, true);
        }
        Ok(())
    }

    pub(super) fn horizontal(&mut self, left: bool, extend: bool, by_word: bool) {
        let line = &self.lines[self.row()];
        if (!extend && self.anchor != self.caret)
            || (left && self.caret == line.start)
            || (!left && self.caret == line.end)
        {
            self.navigate(if left { "left" } else { "right" }, extend, false);
            return;
        }
        let next = if left {
            let before = &self.text[line.start..self.caret];
            let index = if by_word {
                before
                    .split_word_bound_indices()
                    .rev()
                    .find(|(_, s)| !s.trim().is_empty())
                    .map(|(i, _)| i)
            } else {
                before.grapheme_indices(true).next_back().map(|(i, _)| i)
            };
            line.start + index.unwrap_or(0)
        } else {
            let after = &self.text[self.caret..line.end];
            let distance = if by_word {
                after
                    .split_word_bound_indices()
                    .find(|(_, s)| !s.trim().is_empty())
                    .map(|(i, s)| i + s.len())
            } else {
                after.graphemes(true).next().map(str::len)
            };
            self.caret + distance.unwrap_or(after.len())
        };
        self.jump(next, extend);
    }
}

#[test]
fn blocks_and_multiline_indent_undo_in_one_step() {
    let mut b = Buffer::document("  {}");
    b.jump(3, false);
    b.newline_with_indent().unwrap();
    assert_eq!(b.text, "  {\n      \n  }");
    assert_eq!(b.caret, 10);
    b.select_all();
    b.indent_rows(false).unwrap();
    b.indent_rows(true).unwrap();
    assert_eq!(b.text, "  {\n      \n  }");
    b.history(false);
    assert!(b.text.starts_with("      {"));
}

#[test]
fn outdenting_a_blank_line_cannot_split_a_new_crlf() {
    let root = tempfile::tempdir().unwrap();
    let path = std::path::Path::new("mixed.txt");
    std::fs::write(root.path().join(path), "a\r    \nb").unwrap();
    let mut b = Buffer::new(super::read_text(root.path(), path).unwrap());
    b.jump(2, false);
    b.jump(6, true);
    b.indent_rows(true).unwrap();
    assert_eq!(b.text, "a\r\nb");
    assert_eq!(b.selection(), 3..3);
    b.horizontal(true, false, false);
    assert_eq!(b.caret, 1);
}

#[test]
fn movement_keeps_composed_characters_together() {
    let mut b = Buffer::document("e\u{301} 中文 abc");
    b.horizontal(false, false, false);
    assert_eq!(b.caret, 3);
    b.horizontal(true, true, false);
    assert_eq!(&b.text[b.selection()], "e\u{301}");
    b.jump(b.text.len(), false);
    b.horizontal(true, true, true);
    assert_eq!(&b.text[b.selection()], "abc");
}
