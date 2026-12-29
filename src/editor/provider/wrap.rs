//! 通用配置的视觉行。折叠和折行不修改源文本或撤销记录。
use crate::files::{fit_code_row, text_buffer::Buffer};
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct Wrap {
    pub rows: Vec<(usize, Range<usize>)>,
    columns: usize,
    revision: u64,
    toml: bool,
    sections: Vec<Option<usize>>,
    folded: BTreeSet<usize>,
}

impl Wrap {
    pub fn refresh(&mut self, b: &Buffer, width: f32, toml: bool) {
        let columns = ((width - 90.) / 8.).max(8.) as usize;
        self.update(b, columns, toml);
    }

    fn update(&mut self, b: &Buffer, columns: usize, toml: bool) {
        if self.revision != b.revision || self.sections.is_empty() || self.toml != toml {
            self.toml = toml;
            self.revision = b.revision;
            self.folded.clear();
            self.sections = sections(b, toml);
        } else if columns == self.columns {
            return;
        }
        self.columns = columns;
        self.rebuild(b);
    }

    fn rebuild(&mut self, b: &Buffer) {
        self.rows.clear();
        let mut next = 0;
        for (index, line) in b.lines.iter().enumerate() {
            if index < next {
                continue;
            }
            let mut start = line.start;
            loop {
                let (n, _, _) = fit_code_row(&b.text[start..line.end], self.columns);
                self.rows.push((index, start..start + n));
                start += n;
                if start == line.end {
                    break;
                }
            }
            if self.folded.contains(&index) {
                next = self.sections[index].unwrap_or(index + 1);
            }
        }
    }

    pub fn at(&self, byte: usize) -> usize {
        self.rows
            .partition_point(|(_, r)| r.start <= byte)
            .saturating_sub(1)
    }

    pub fn fold_state(&self, line: usize) -> Option<bool> {
        self.sections
            .get(line)?
            .map(|_| self.folded.contains(&line))
    }

    pub fn toggle(&mut self, b: &mut Buffer, line: usize) {
        if self.revision != b.revision || self.fold_state(line).is_none() {
            return;
        }
        if !self.folded.remove(&line) {
            self.folded.insert(line);
        }
        b.jump(b.lines[line].end, false);
        self.rebuild(b);
    }

    pub fn reveal(&mut self, b: &Buffer) {
        if self.revision != b.revision {
            self.update(b, self.columns, self.toml);
        } else if !self.folded.is_empty() {
            let line = b.row();
            let previous = self.folded.len();
            self.folded
                .retain(|&n| n >= line || self.sections[n].is_none_or(|end| end <= line));
            if previous != self.folded.len() {
                self.rebuild(b);
            }
        }
    }

    pub fn vertical(&self, b: &mut Buffer, key: &str, extend: bool, page: usize) {
        let row = self.at(b.caret);
        let step = if key.starts_with("page") {
            page.max(1)
        } else {
            1
        };
        let next = if key.ends_with("up") {
            row.saturating_sub(step)
        } else {
            (row + step).min(self.rows.len() - 1)
        };
        if row == next {
            return;
        }
        let column = b.text[self.rows[row].1.start..b.caret].chars().count();
        let range = &self.rows[next].1;
        let mut at = b.text[range.clone()]
            .char_indices()
            .nth(column)
            .map_or(range.end, |(i, _)| range.start + i);
        if at == range.end && self.rows.get(next + 1).is_some_and(|(_, r)| r.start == at) {
            at = b.text[range.clone()]
                .char_indices()
                .next_back()
                .map_or(range.start, |(i, _)| range.start + i);
        }
        b.jump(at, extend);
    }
}

fn sections(b: &Buffer, toml: bool) -> Vec<Option<usize>> {
    let mut result = vec![None; b.lines.len()];
    let mut stack = Vec::new();
    for (i, range) in b.lines.iter().enumerate() {
        let raw = b.text[range.clone()].trim();
        if toml {
            if raw.starts_with('[')
                && raw
                    .split('#')
                    .next()
                    .is_some_and(|s| s.trim_end().ends_with(']'))
            {
                if let Some(start) = stack.pop()
                    && i > start + 1
                {
                    result[start] = Some(i);
                }
                stack.push(i);
            }
        } else {
            if raw.starts_with(['}', ']'])
                && let Some(start) = stack.pop()
                && i > start + 1
            {
                result[start] = Some(i);
            }
            if raw.ends_with(['{', '[']) {
                stack.push(i);
            }
        }
    }
    if toml
        && let Some(start) = stack.pop()
        && b.lines.len() > start + 1
    {
        result[start] = Some(b.lines.len());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertical_navigation_tracks_wrapped_lines_after_editing() {
        let mut b = Buffer::document("0123456789abcdef\nend");
        let mut w = Wrap::default();
        w.refresh(&b, 154., true);
        b.jump(2, false);
        w.vertical(&mut b, "down", false, 5);
        assert_eq!(b.caret, 10);
        b.edit("01234567").unwrap();
        w.reveal(&b);
        assert_eq!(w.at(b.caret), 2);
        w.vertical(&mut b, "up", true, 5);
        assert_eq!(b.selection(), 10..18);
    }

    #[test]
    fn folding_and_wrapping_do_not_change_text_or_hide_the_caret() {
        for (toml, raw) in [
            (
                true,
                "[group]\nname = '中文🙂abcdefghijklmnop'\n[other]\nflag = true",
            ),
            (
                false,
                "{\n  \"group\": {\n    \"name\": \"中文🙂abcdefghijklmnop\"\n  }\n}",
            ),
        ] {
            let mut b = Buffer::document(raw);
            let mut w = Wrap::default();
            w.refresh(&b, 164., toml);
            let count = w.rows.len();
            assert!(count > b.lines.len());
            for (i, (line, r)) in w.rows.iter().enumerate() {
                assert_eq!(w.at(r.start), i);
                assert!(b.text.get(r.clone()).is_some());
                assert!(r.end <= b.lines[*line].end);
            }
            w.toggle(&mut b, 0);
            assert!(w.rows.len() < count);
            b.jump(b.lines[1].start, false);
            w.reveal(&b);
            assert_eq!(w.rows.len(), count);
            w.refresh(&b, 900., toml);
            assert_eq!(w.rows.len(), b.lines.len());
            assert_eq!(b.text, raw);
            assert!(!b.dirty());
        }
    }
}
