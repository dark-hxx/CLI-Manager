use super::{
    editor::Draft,
    lexer::{Language, State},
    text_buffer::Buffer,
    *,
};
use gpui::{ScrollStrategy, font};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone)]
pub(super) struct Row {
    pub line: usize,
    pub bytes: Range<usize>,
    pub state: State,
    pub indent: usize,
    pub columns: usize,
}

#[derive(Default)]
pub(super) struct Layout {
    pub rows: Vec<Row>,
    pub language: Language,
    pub size: u8,
    pub map: f32,
    pub gutter: f32,
    pub columns: usize,
    revision: u64,
}

impl Layout {
    pub(super) fn height(&self) -> f32 {
        (f32::from(self.size) * 1.55).round()
    }
    pub(super) fn stale(&self, revision: u64) -> bool {
        self.rows.is_empty() || self.revision != revision
    }
    pub(super) fn at(&self, byte: usize) -> usize {
        self.rows
            .partition_point(|row| row.bytes.start <= byte)
            .saturating_sub(1)
    }
    fn rebuild(&mut self, b: &Buffer, columns: usize, language: Language) {
        self.revision = b.revision;
        self.language = language;
        self.columns = columns;
        self.rows.clear();
        let mut state = State::default();
        for (line, range) in b.lines.iter().enumerate() {
            let raw = &b.text[range.clone()];
            let initial = state;
            if state != State::default()
                || ["/*", "<!--", "\"\"\"", "'''", "\u{60}"]
                    .iter()
                    .any(|s| raw.contains(s))
            {
                state = language.scan(raw, state, |_, _| {});
            }
            // Long lines wrap at the last whitespace where possible. Unbroken
            // identifiers still advance at grapheme boundaries, never UTF-8 bytes.
            let mut start = range.start;
            loop {
                let rest = &b.text[start..range.end];
                let (bytes, indent, used) = fit(rest, columns);
                let end = start + bytes;
                self.rows.push(Row {
                    line,
                    bytes: start..end,
                    state: initial,
                    indent,
                    columns: used,
                });
                if end == range.end {
                    break;
                }
                start = end;
            }
        }
    }
}

pub(crate) fn fit(rest: &str, columns: usize) -> (usize, usize, usize) {
    if rest.len() <= columns && rest.is_ascii() && !rest.contains('\t') {
        return (
            rest.len(),
            rest.len() - rest.trim_start_matches(' ').len(),
            rest.len(),
        );
    }
    let mut used = 0;
    let mut indent = 0;
    let mut soft = None;
    for (index, s) in rest.grapheme_indices(true) {
        let w = if s == "\t" { 4 } else { s.width() };
        if used + w > columns && index > 0 {
            return soft.unwrap_or((index, indent, used));
        }
        if matches!(s, " " | "\t") {
            if used == indent {
                indent += w;
            } else {
                soft = Some((index + s.len(), indent, used + w));
            }
        }
        used += w;
    }
    (rest.len(), indent, used)
}

impl Draft {
    pub(super) fn reveal(&self) {
        self.scroll
            .scroll_to_item(self.layout.at(self.buffer.caret), ScrollStrategy::Nearest);
    }

    pub(super) fn vertical(&mut self, key: &str, extend: bool) {
        let b = &mut self.buffer;
        let layout = &self.layout;
        if layout.rows.is_empty() || layout.revision != b.revision {
            b.navigate(key, extend, false);
            return;
        }
        let index = layout.at(b.caret);
        let step = if key.starts_with("page") {
            let height = f32::from(self.scroll.0.borrow().base_handle.bounds().size.height);
            ((height / layout.height()) as usize)
                .saturating_sub(1)
                .max(1)
        } else {
            1
        };
        let new = if key.ends_with("up") {
            index.saturating_sub(step)
        } else {
            (index + step).min(layout.rows.len() - 1)
        };
        let column = b.text[layout.rows[index].bytes.start..b.caret]
            .graphemes(true)
            .map(|s| if s == "\t" { 4 } else { s.width() })
            .sum();
        let goal = *self.preferred_column.get_or_insert(column);
        let other = &layout.rows[new].bytes;
        let mut at = other.start;
        let mut x = 0;
        for s in b.text[other.clone()].graphemes(true) {
            x += if s == "\t" { 4 } else { s.width() };
            if x > goal {
                break;
            }
            at += s.len();
        }
        if at == other.end
            && layout
                .rows
                .get(new + 1)
                .is_some_and(|next| next.bytes.start == at)
        {
            at = b.text[other.clone()]
                .grapheme_indices(true)
                .next_back()
                .map_or(at, |(i, _)| i + other.start);
        }
        b.jump(at, extend);
    }
}

impl Workspace {
    pub(crate) fn prepare_document(&mut self, width: f32, cx: &Context<Self>) {
        if !self.file_pane_visible() || self.files.preview.is_some() {
            return;
        }
        let Some(key) = self.files.active_draft.as_ref() else {
            return;
        };
        let lang = Language::for_path(&key.path);
        let size = self
            .files
            .zoom
            .unwrap_or(self.prefs.appearance.general.size)
            .clamp(8, 32);
        let Some(d) = self.files.draft_mut() else {
            return;
        };
        d.search.sync(&mut d.buffer);
        let sys = cx.text_system();
        let id = sys.resolve_font(&font(crate::platform::CODE_FONT));
        let advance = sys
            .em_advance(id, px(f32::from(size)))
            .map(f32::from)
            .unwrap_or(f32::from(size) * 0.6)
            .max(1.);
        let map = if width >= 600. { 76. } else { 38. };
        let gutter = 24. + advance * (d.buffer.lines.len().ilog10() + 1).max(2) as f32;
        let columns = ((width - map - gutter - 10.) / advance).max(8.) as usize;
        let l = &mut d.layout;
        l.gutter = gutter;
        l.map = map;
        if l.revision != d.buffer.revision
            || l.columns != columns
            || l.language != lang
            || l.size != size
        {
            let changed = l.revision != d.buffer.revision;
            let top = (-f32::from(d.scroll.0.borrow().base_handle.offset().y) / l.height().max(1.))
                as usize;
            let anchor = l.rows.get(top).map(|r| r.bytes.start);
            l.size = size;
            l.rebuild(&d.buffer, columns, lang);
            if let Some(byte) = d.restore_top.take() {
                d.scroll.scroll_to_item_strict(
                    l.at(byte.min(d.buffer.text.len())),
                    ScrollStrategy::Top,
                );
            } else if changed {
                d.reveal();
            } else if let Some(byte) = anchor {
                d.scroll
                    .scroll_to_item_strict(l.at(byte), ScrollStrategy::Top);
            }
        }
    }
}

#[test]
fn visual_rows_keep_unicode_crlf_and_multiline_state() {
    let b = Buffer::document("/*abcd中文\ne\u{301}f */\n\nx");
    let mut layout = Layout::default();
    layout.rebuild(&b, 4, Language::Rust);
    assert_eq!(layout.rows.len(), 7);
    assert_eq!(layout.at(4), 1);
    assert_ne!(
        layout.rows.iter().find(|r| r.line == 1).unwrap().state,
        State::default()
    );
    assert_eq!(layout.rows.last().unwrap().state, State::default());
    assert_eq!(
        layout
            .rows
            .iter()
            .map(|r| &b.text[r.bytes.clone()])
            .collect::<String>(),
        b.text.replace('\n', "")
    );
}
