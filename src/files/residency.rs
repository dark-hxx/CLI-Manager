//! Tabs own their identity and drafts. Only their reconstructible payload is a cache.
use super::{
    Files,
    editor::Draft,
    layout::Row,
    pane::{Body, Document},
};
use std::ops::Range;

const MAX_MODELS: usize = 12;
const MAX_MODEL_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTENTS: usize = 64;
const MAX_CONTENT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default, Copy, Clone)]
pub(super) struct Position {
    anchor: usize,
    caret: usize,
    top: Option<usize>,
}

impl Position {
    pub(super) fn of(d: &Draft) -> Self {
        let offset = d.scroll.0.borrow().base_handle.offset();
        let row = (-f32::from(offset.y) / d.layout.height().max(1.)) as usize;
        Self {
            anchor: d.buffer.anchor,
            caret: d.buffer.caret,
            top: d
                .restore_top
                .or_else(|| d.layout.rows.get(row).map(|r| r.bytes.start)),
        }
    }

    pub(super) fn restore(self, d: &mut Draft) {
        // A cold file may now have different UTF-8 boundaries, BOM or line endings.
        let b = &mut d.buffer;
        let clamp = |at| b.text.floor_char_boundary(at).max(b.lines[0].start);
        let (anchor, caret) = (clamp(self.anchor), clamp(self.caret));
        b.jump(anchor, false);
        b.jump(caret, true);
        d.restore_top = self.top;
    }
}

impl Draft {
    fn model_bytes(&self) -> usize {
        self.buffer.model_bytes()
            + self.layout.rows.capacity() * size_of::<Row>()
            + self.search.matches.capacity() * size_of::<Range<usize>>()
    }
}

impl Document {
    pub(super) fn cold(&self) -> bool {
        matches!(self.body, Body::Dormant { source: None, .. })
    }

    fn content_bytes(&self) -> Option<usize> {
        match &self.body {
            Body::Text(d) => Some(d.buffer.text.capacity() + d.buffer.original.raw.capacity()),
            Body::Dormant {
                source: Some(snapshot),
                ..
            } => Some(snapshot.raw.capacity()),
            Body::Image(image) => Some(image.resident_bytes()),
            _ => None,
        }
    }

    fn protected(&self) -> bool {
        self.draft()
            .is_some_and(|d| d.saving || d.buffer.has_history() || d.buffer.dirty())
    }

    pub(super) fn release(&mut self, keep_snapshot: bool) {
        if self.protected() {
            return;
        }
        let position = match &self.body {
            Body::Text(d) => Position::of(d),
            Body::Dormant { position, .. } => *position,
            _ => Position::default(),
        };
        let dormant = Body::Dormant {
            position,
            source: None,
        };
        let previous = std::mem::replace(&mut self.body, dormant);
        if keep_snapshot && let Body::Text(old) = previous {
            self.body = Body::Dormant {
                position,
                source: Some(Box::new(old.buffer.original)),
            };
        }
    }
}

impl Files {
    pub(super) fn reclaim_documents(&mut self) {
        let mut models = 0;
        let mut model_bytes = 0;
        let mut contents = 0;
        let mut content_bytes = 0;
        let mut candidates = Vec::new();
        for (key, document) in &mut self.drafts {
            let Some(bytes) = document.content_bytes() else {
                continue;
            };
            contents += 1;
            content_bytes += bytes;
            if let Some(d) = document.draft() {
                models += 1;
                model_bytes += d.model_bytes();
            }
            if self.active_draft.as_ref() != Some(key) && !document.protected() {
                candidates.push(document);
            }
        }
        // Soft limits: a live editor, pending write, undo or redo stack wins.
        candidates.sort_unstable_by_key(|d| d.visited);
        for doc in &mut candidates {
            if models <= MAX_MODELS && model_bytes <= MAX_MODEL_BYTES {
                break;
            }
            if let Some(d) = doc.draft() {
                content_bytes -= d.buffer.text.capacity();
                model_bytes -= d.model_bytes();
                doc.release(true);
                models -= 1;
            }
        }
        for doc in candidates {
            if contents <= MAX_CONTENTS && content_bytes <= MAX_CONTENT_BYTES {
                break;
            }
            if let Some(bytes) = doc.content_bytes() {
                doc.release(false);
                contents -= 1;
                content_bytes -= bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Issue, editor::Key, pane::Payload, text_buffer::Buffer};

    fn key(n: u64) -> Key {
        Key {
            project: n % 2 + 1,
            root: format!("project-{}", n % 2).into(),
            path: format!("{n}.txt").into(),
        }
    }

    fn populate(count: u64) -> Files {
        let mut files = Files::default();
        for n in 0..count {
            files
                .drafts
                .insert(key(n), Document::text(n, Buffer::document("abcd")));
        }
        files
    }

    #[test]
    fn eviction_is_global_lru_but_preserves_tabs_and_recent_models() {
        let mut files = populate(66);
        files.active_draft = Some(key(0));
        files.drafts.get_mut(&key(1)).unwrap().visited = 100;
        files.reclaim_documents();
        assert_eq!(files.drafts.len(), 66);
        assert_eq!(
            files
                .drafts
                .values()
                .filter(|d| d.draft().is_some())
                .count(),
            MAX_MODELS
        );
        assert_eq!(
            files.drafts.values().filter(|d| !d.cold()).count(),
            MAX_CONTENTS
        );
        assert!(files.drafts[&key(0)].draft().is_some());
        assert!(files.drafts[&key(1)].draft().is_some());
        assert!(files.drafts[&key(2)].cold());
        assert!(files.drafts[&key(3)].cold());
        let warm = &files.drafts[&key(4)];
        assert!(matches!(&warm.body, Body::Dormant { source: Some(s), .. } if s.raw == "abcd"));
    }

    #[test]
    fn byte_budgets_apply_before_the_count_limits() {
        let mut files = populate(2);
        let d = files.drafts.get_mut(&key(0)).unwrap().draft_mut().unwrap();
        d.buffer.text.reserve(MAX_MODEL_BYTES + 1);
        files.reclaim_documents();
        let warm = files.drafts.get_mut(&key(0)).unwrap();
        let Body::Dormant {
            source: Some(snapshot),
            ..
        } = &mut warm.body
        else {
            panic!("only the text model should have been released");
        };
        snapshot.raw.reserve(MAX_CONTENT_BYTES + 1);
        files.reclaim_documents();
        assert!(files.drafts[&key(0)].cold());
        assert!(files.drafts[&key(1)].draft().is_some());
    }

    #[test]
    fn dirty_saving_undo_and_redo_are_not_disposable_even_above_budget() {
        let mut files = populate(70);
        for n in 0..4 {
            let d = files.drafts.get_mut(&key(n)).unwrap().draft_mut().unwrap();
            match n {
                0 => d.buffer.text.push('!'),
                1 => d.saving = true,
                2 => {
                    d.buffer.edit("saved").unwrap();
                    d.buffer.mark_saved();
                }
                _ => {
                    d.buffer.edit("undone").unwrap();
                    d.buffer.history(false);
                }
            }
        }
        files.reclaim_documents();
        for n in 0..4 {
            assert!(files.drafts[&key(n)].draft().is_some());
        }
        let d = files.drafts.get_mut(&key(3)).unwrap().draft_mut().unwrap();
        d.buffer.history(true);
        assert_eq!(d.buffer.text, "undoneabcd");
        assert!(files.drafts[&key(4)].cold());
    }

    #[test]
    fn cold_reload_preserves_order_and_clamps_selection_to_new_utf8_boundaries() {
        let temp = tempfile::tempdir().unwrap();
        let mut key = key(7);
        key.root = temp.path().to_owned();
        let mut doc = Document::text(7, Buffer::document("abcdef"));
        let d = doc.draft_mut().unwrap();
        d.buffer.jump(1, false);
        d.buffer.jump(6, true);
        doc.visited = 99;
        doc.release(false);
        assert!(doc.refresh(Payload::load(&key)).is_err());
        assert!(doc.cold());
        std::fs::write(key.root.join(&key.path), "中").unwrap();
        doc.refresh(Payload::load(&key)).unwrap();
        assert_eq!((doc.opened, doc.visited), (7, 99));
        let b = &doc.draft().unwrap().buffer;
        assert_eq!(&b.text[b.selection()], "中");
    }

    #[test]
    fn identical_reload_keeps_undo_and_a_racing_edit_wins_over_refresh() {
        let mut doc = Document::text(7, Buffer::document("old"));
        let d = doc.draft_mut().unwrap();
        d.buffer.edit("new").unwrap();
        d.buffer.mark_saved();
        doc.refresh(Ok(Payload::Text(Box::new(Buffer::document("newold")))))
            .unwrap();
        doc.draft_mut().unwrap().buffer.history(false);
        assert_eq!(
            doc.refresh(Ok(Payload::Text(Box::new(Buffer::document("race"))))),
            Err(Issue::Unsaved)
        );
        assert_eq!(doc.draft().unwrap().buffer.text, "old");
    }
}
