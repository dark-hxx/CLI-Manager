//! 详情保留轻量位置索引。当前视图驻留至多三页正文，排序、搜索及跳转共用事件坐标。
mod decode;
mod document;
mod markdown;
mod metrics;
mod render;
#[cfg(test)]
mod tests;

use super::{reader, usage};
use crate::workspace::Workspace;
use decode::Kind;
pub(super) use decode::{dialogue, dialogue_ex, inspect_line, read_lines};
use document::{Document, Filter, PAGE, Page};
#[cfg(test)]
pub(super) use document::{Document as TestDocument, Filter as TestFilter};
use gpui::{
    ClipboardItem, Context, ListAlignment, ListOffset, ListState, MouseMoveEvent, Pixels,
    Point, Task, TextLayout, prelude::*, px,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

pub(super) const LINE_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum View {
    #[default]
    Conversation,
    Raw,
    Process,
    Canvas,
    Context,
    Changes,
    Tools,
    Subtasks,
    Prompts,
}

impl View {
    pub(super) const TABS: [Self; 8] = [
        Self::Conversation,
        Self::Raw,
        Self::Process,
        Self::Canvas,
        Self::Context,
        Self::Changes,
        Self::Tools,
        Self::Subtasks,
    ];

    pub(super) fn label(self, ui: &Workspace) -> &'static str {
        match self {
            Self::Conversation => ui.t("对话", "Chat"),
            Self::Raw => ui.t("原文", "Transcript"),
            Self::Process => ui.t("过程", "Timeline"),
            Self::Canvas => ui.t("画布", "Canvas"),
            Self::Context => ui.t("上下文", "Context"),
            Self::Changes => ui.t("变更", "Changes"),
            Self::Tools => ui.t("工具", "Tools"),
            Self::Subtasks => ui.t("子任务", "Subtasks"),
            Self::Prompts => ui.t("历史 Prompt", "Prompts"),
        }
    }

    pub(super) fn sortable(self) -> bool {
        !matches!(self, Self::Canvas | Self::Context | Self::Prompts)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SelectionPos {
    pub pos: usize,
    pub block: usize,
    pub byte: usize,
}

#[derive(Clone)]
pub(super) struct SelectablePiece {
    pub text: String,
    pub layout: TextLayout,
}

#[derive(Default)]
pub(super) struct TextSelection {
    pub anchor: Option<SelectionPos>,
    pub head: Option<SelectionPos>,
    pub dragging: bool,
    pub cached_text: String,
    pub pieces: Rc<RefCell<BTreeMap<(usize, usize), SelectablePiece>>>,
}

impl TextSelection {
    pub(super) fn clear(&mut self) {
        self.anchor = None;
        self.head = None;
        self.dragging = false;
        self.cached_text.clear();
    }

    pub(super) fn has_selection(&self) -> bool {
        !self.cached_text.is_empty()
    }

    pub(super) fn ordered(&self) -> Option<(SelectionPos, SelectionPos)> {
        let a = self.anchor?;
        let b = self.head?;
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    pub(super) fn range_for(&self, pos: usize, block: usize, len: usize) -> Option<Range<usize>> {
        let (lo, hi) = self.ordered()?;
        if lo == hi {
            return None;
        }
        let key = (pos, block);
        if key < (lo.pos, lo.block) || key > (hi.pos, hi.block) {
            return None;
        }
        let start = if key == (lo.pos, lo.block) {
            lo.byte.min(len)
        } else {
            0
        };
        let end = if key == (hi.pos, hi.block) {
            hi.byte.min(len)
        } else {
            len
        };
        (start < end).then_some(start..end)
    }

    pub(super) fn refresh_cached_text(&mut self) {
        self.cached_text.clear();
        let Some((lo, hi)) = self.ordered() else {
            return;
        };
        if lo == hi {
            return;
        }
        let pieces = self.pieces.borrow();
        let mut out = String::new();
        for (&(pos, block), piece) in pieces.range((lo.pos, lo.block)..=(hi.pos, hi.block)) {
            let len = piece.text.len();
            let start = if (pos, block) == (lo.pos, lo.block) {
                piece.text.floor_char_boundary(lo.byte.min(len))
            } else {
                0
            };
            let end = if (pos, block) == (hi.pos, hi.block) {
                piece.text.floor_char_boundary(hi.byte.min(len))
            } else {
                len
            };
            if start <= end {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&piece.text[start..end]);
            }
        }
        self.cached_text = out;
    }

    pub(super) fn word_bounds(text: &str, byte: usize) -> (usize, usize) {
        if text.is_empty() {
            return (0, 0);
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Class {
            Word,
            Cjk,
            Space,
            Punct,
        }
        let classify = |c: char| -> Class {
            if c.is_whitespace() {
                Class::Space
            } else if c.is_ascii_alphanumeric() || c == '_' {
                Class::Word
            } else if !c.is_ascii() && c.is_alphanumeric() {
                Class::Cjk
            } else {
                Class::Punct
            }
        };
        let clamped = text.floor_char_boundary(byte.min(text.len()));
        let probe = if clamped < text.len() {
            clamped
        } else {
            text.char_indices().last().map_or(0, |(i, _)| i)
        };
        let target_char = text[probe..].chars().next().unwrap_or(' ');
        let target = classify(target_char);
        let start = text[..probe]
            .char_indices()
            .rfind(|(_, c)| classify(*c) != target)
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = text[probe..]
            .char_indices()
            .find(|(_, c)| classify(*c) != target)
            .map_or(text.len(), |(i, _)| probe + i);
        (start, end)
    }

    fn resolve_point(&self, point: Point<Pixels>) -> Option<SelectionPos> {
        let pieces = self.pieces.borrow();
        if pieces.is_empty() {
            return None;
        }
        let x = f32::from(point.x);
        let y = f32::from(point.y);
        let mut inside_match: Option<(f32, SelectionPos)> = None;
        let mut first_key: Option<(usize, usize)> = None;
        let mut first_top = f32::INFINITY;
        let mut prev_above: Option<((usize, usize), f32, usize)> = None;
        let mut next_below: Option<((usize, usize), f32)> = None;
        let mut last_piece: Option<((usize, usize), usize)> = None;

        for (&key, piece) in pieces.iter() {
            let b = piece.layout.bounds();
            let top = f32::from(b.top());
            let bottom = f32::from(b.bottom());
            let left = f32::from(b.left());
            let right = f32::from(b.right());
            if top < first_top {
                first_top = top;
                first_key = Some(key);
            }
            last_piece = Some((key, piece.text.len()));
            if y >= top && y <= bottom {
                let dx = if x < left {
                    left - x
                } else if x > right {
                    x - right
                } else {
                    0.0
                };
                if inside_match.is_none_or(|(best_dx, _)| dx < best_dx) {
                    let raw = match piece.layout.index_for_position(point) {
                        Ok(i) | Err(i) => i,
                    };
                    let byte = piece.text.floor_char_boundary(raw.min(piece.text.len()));
                    inside_match = Some((
                        dx,
                        SelectionPos {
                            pos: key.0,
                            block: key.1,
                            byte,
                        },
                    ));
                }
            } else if bottom < y {
                let dist = y - bottom;
                if prev_above.is_none_or(|(_, best, _)| dist < best) {
                    prev_above = Some((key, dist, piece.text.len()));
                }
            } else if top > y {
                let dist = top - y;
                if next_below.is_none_or(|(_, best)| dist < best) {
                    next_below = Some((key, dist));
                }
            }
        }
        if let Some((_, found)) = inside_match {
            return Some(found);
        }
        match (prev_above, next_below) {
            (Some((pk, pd, plen)), Some((nk, nd))) => {
                if pd <= nd {
                    Some(SelectionPos {
                        pos: pk.0,
                        block: pk.1,
                        byte: plen,
                    })
                } else {
                    Some(SelectionPos {
                        pos: nk.0,
                        block: nk.1,
                        byte: 0,
                    })
                }
            }
            (None, Some(_)) => first_key.map(|k| SelectionPos {
                pos: k.0,
                block: k.1,
                byte: 0,
            }),
            (Some(_), None) => last_piece.map(|(k, len)| SelectionPos {
                pos: k.0,
                block: k.1,
                byte: len,
            }),
            (None, None) => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Transcript {
    doc: Option<Arc<Document>>,
    query: String,
    view: View,
    filter: Filter,
    zoom: i8,
    descending: bool,
    token: Option<Arc<()>>,
    loading: bool,
    prefetching: bool,
    error: bool,
    indices: Arc<[usize]>,
    hits: Vec<usize>,
    cursor: usize,
    page: Page,
    scroll: Option<ListState>,
    focused: Option<usize>,
    expanded: Option<usize>,
    full: Option<String>,
    part: usize,
    copy: Option<Task<()>>,
    report: Option<usage::Report>,
    pub(super) selection: TextSelection,
}

impl Transcript {
    pub(super) fn ready(&self) -> bool {
        self.doc.is_some() && !self.error
    }
    pub(super) fn view(&self) -> View {
        self.view
    }
    pub(super) fn descending(&self) -> bool {
        self.descending
    }
    pub(super) fn has_selection(&self) -> bool {
        self.selection.has_selection()
    }
    pub(super) fn clear_selection(&mut self) {
        self.selection.clear();
    }
    pub(super) fn matches(&self) -> (usize, usize) {
        if self.hits.is_empty() {
            (0, 0)
        } else {
            (self.cursor + 1, self.hits.len())
        }
    }

    fn begin(&mut self) -> std::sync::Weak<()> {
        self.copy = None;
        self.selection.clear();
        self.loading = true;
        self.prefetching = false;
        self.expanded = None;
        self.full = None;
        self.focused = None;
        self.page = Page::default();
        self.scroll = None;
        self.error = false;
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        self.token = Some(token);
        weak
    }

    fn focus(&mut self, index: usize) {
        self.focused = Some(index);
        if let Some(scroll) = &self.scroll {
            scroll.scroll_to(ListOffset {
                item_ix: index.saturating_sub(self.page.start),
                offset_in_item: px(0.),
            });
        }
    }

    fn extend_page(&mut self, mut page: Page) {
        let Some(scroll) = &self.scroll else { return };
        let cards = &mut self.page.cards;
        let count = page.cards.len();
        // splice 会同步移动 GPUI 的滚动锚；只淘汰远离当前阅读位置的一端。
        if page.start < self.page.start {
            self.page.start = page.start;
            page.cards.append(cards);
            *cards = page.cards;
            scroll.splice(0..0, count);
            if cards.len() > PAGE * 3 {
                scroll.splice(PAGE * 3..cards.len(), 0);
                cards.truncate(PAGE * 3);
            }
        } else {
            scroll.splice(cards.len()..cards.len(), count);
            cards.append(&mut page.cards);
            if cards.len() > PAGE * 3 {
                cards.drain(..PAGE);
                scroll.splice(0..PAGE, 0);
                self.page.start += PAGE;
            }
        }
        if let Some(index) = self.expanded
            && !cards.iter().any(|card| card.index == index)
        {
            self.expanded = None;
            self.full = None;
        }
    }
}

impl Workspace {
    pub(super) fn load_transcript(&mut self, item: reader::Entry, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        *state = Transcript::default();
        state.descending = self.prefs.history_descending & 1 != 0;
        let token = state.begin();
        let check = token.clone();
        let task =
            cx.background_spawn(async move { Document::scan(item, &|| check.strong_count() != 0) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let state = &mut ui.sessions.transcript;
                state.loading = false;
                match result {
                    Ok(doc) => {
                        state.doc = Some(Arc::new(doc));
                        ui.rebuild_transcript(None, false, cx);
                        ui.maybe_name_session(cx);
                    }
                    Err(_) => state.error = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn transcript_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.set_detail_view(view, None, cx);
    }

    fn set_detail_view(&mut self, view: View, event: Option<usize>, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        state.view = view;
        state.filter = Filter::All;
        state.descending =
            view.sortable() && self.prefs.history_descending & (1 << view as u16) != 0;
        self.rebuild_transcript(event, false, cx);
    }

    pub(super) fn transcript_sort(&mut self, cx: &mut Context<Self>) {
        let view = self.sessions.transcript.view;
        if !view.sortable() {
            return;
        }
        self.prefs.history_descending ^= 1 << view as u16;
        self.sessions.transcript.descending = !self.sessions.transcript.descending;
        self.save();
        self.rebuild_transcript(None, false, cx);
    }

    pub(super) fn transcript_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim();
        let state = &mut self.sessions.transcript;
        if state.query == query {
            return;
        }
        state.query = query.to_owned();
        if state.view == View::Context && !query.is_empty() {
            self.transcript_view(View::Conversation, cx);
        } else {
            self.rebuild_transcript(None, !query.is_empty(), cx);
        }
    }

    pub(super) fn transcript_jump(&mut self, next: bool, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        let n = state.hits.len();
        if n == 0 || state.loading {
            return;
        }
        state.cursor = (state.cursor + if next { 1 } else { n - 1 }) % n;
        let pos = state.hits[state.cursor];
        if (state.page.start..state.page.start + state.page.cards.len()).contains(&pos) {
            state.focus(pos);
            cx.notify();
        } else {
            self.fetch_detail(Some(pos), true, false, cx);
        }
    }

    fn rebuild_transcript(&mut self, event: Option<usize>, debounce: bool, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        state.cursor = 0;
        state.hits.clear();
        let Some(doc) = state.doc.clone() else {
            cx.notify();
            return;
        };
        state.indices = doc
            .indexes(state.view, state.filter, state.descending)
            .into();
        let position = event.and_then(|id| state.indices.iter().position(|&i| i == id));
        self.fetch_detail(position, false, debounce, cx);
    }

    fn read_detail_page(&mut self, position: usize, cx: &mut Context<Self>) {
        self.fetch_detail(Some(position), true, false, cx);
    }

    fn fetch_detail(
        &mut self,
        position: Option<usize>,
        paging: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.sessions.transcript;
        let Some(doc) = state.doc.clone() else { return };
        let token = state.begin();
        let query = state.query.clone();
        let indices = state.indices.clone();
        let context = state.view == View::Context;
        let check = token.clone();
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if token.strong_count() == 0 {
                    return;
                }
            }
            let result = cx
                .background_spawn(async move {
                    let active = || check.strong_count() != 0;
                    if context {
                        return doc
                            .usage(&active)
                            .map(|report| (Page::default(), None, None, report));
                    }
                    let hits = if !paging && !query.is_empty() {
                        Some(doc.search(&indices, &query, &active)?)
                    } else {
                        None
                    };
                    let pos = position.or_else(|| hits.as_ref()?.first().copied());
                    doc.page(&indices, pos.unwrap_or(0), &query, &active)
                        .map(|page| (page, hits, pos, None))
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let state = &mut ui.sessions.transcript;
                state.loading = false;
                match result {
                    Ok((page, hits, pos, report)) => {
                        state.page = page;
                        state.report = report;
                        if let Some(hits) = hits {
                            state.cursor = pos
                                .and_then(|p| hits.iter().position(|&i| i == p))
                                .unwrap_or(0);
                            state.hits = hits;
                        }
                        let scroll =
                            ListState::new(state.page.cards.len(), ListAlignment::Top, px(200.));
                        if state.indices.len() > PAGE {
                            scroll.set_scroll_handler(cx.listener(
                                move |ui, e: &gpui::ListScrollEvent, _, cx| {
                                    if token.strong_count() != 0 {
                                        ui.prefetch_detail(&e.visible_range, cx);
                                    }
                                },
                            ));
                        }
                        state.scroll = Some(scroll);
                        if let Some(pos) = pos
                            && (!paging || state.hits.get(state.cursor) == Some(&pos))
                        {
                            state.focus(pos);
                        }
                    }
                    Err(_) => state.error = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn prefetch_detail(&mut self, visible: &std::ops::Range<usize>, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        if state.prefetching || state.error || state.loading {
            return;
        }
        let start = state.page.start;
        let len = state.page.cards.len();
        let position = if visible.end + 6 >= len && start + len < state.indices.len() {
            start + len
        } else if visible.start <= 6 && start > 0 {
            start.saturating_sub(PAGE)
        } else {
            return;
        };
        let (Some(doc), Some(token)) = (state.doc.clone(), state.token.as_ref()) else {
            return;
        };
        state.prefetching = true;
        let token = Arc::downgrade(token);
        let active = token.clone();
        let indices = state.indices.clone();
        let query = state.query.clone();
        let task = cx.background_spawn(async move {
            doc.page(&indices, position, &query, &|| active.strong_count() != 0)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let state = &mut ui.sessions.transcript;
                state.prefetching = false;
                match result {
                    Ok(page) => state.extend_page(page),
                    Err(_) => state.error = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn detail_text(&mut self, index: usize, copy: bool, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        state.copy = None;
        if !copy {
            state.selection.clear();
            state.full = None;
            state.part = 0;
            if state.expanded.take() == Some(index) {
                if let Some(scroll) = &state.scroll {
                    scroll.remeasure();
                }
                cx.notify();
                return;
            }
        }
        let Some(card) = state.page.cards.iter().find(|e| e.index == index) else {
            return;
        };
        if !card.clipped {
            if copy {
                cx.write_to_clipboard(ClipboardItem::new_string(card.body.clone()));
                self.show(self.t("已复制消息", "Message copied"), cx);
            } else {
                state.expanded = Some(index);
                if let Some(scroll) = &state.scroll {
                    scroll.remeasure();
                }
                cx.notify();
            }
            return;
        }
        let Some(doc) = state.doc.clone() else { return };
        let task = cx.background_spawn(async move { doc.full(index) });
        state.copy = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                let state = &mut ui.sessions.transcript;
                match result {
                    Ok(text) if copy => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        ui.show(ui.t("已复制消息", "Message copied"), cx);
                    }
                    Ok(text) => {
                        state.full = Some(text);
                        state.expanded = Some(index);
                        if let Some(scroll) = &state.scroll {
                            scroll.remeasure();
                        }
                    }
                    Err(_) => state.error = true,
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn transcript_drag_select(
        &mut self,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.page != crate::workspace::Page::Sessions
            || e.pressed_button != Some(gpui::MouseButton::Left)
            || !self.sessions.transcript.selection.dragging
        {
            return;
        }
        let sel = &mut self.sessions.transcript.selection;
        let Some(pos) = sel.resolve_point(e.position) else {
            return;
        };
        if sel.head != Some(pos) {
            sel.head = Some(pos);
            sel.refresh_cached_text();
            cx.notify();
        }
    }

    pub(crate) fn finish_transcript_selection(&mut self, cx: &mut Context<Self>) {
        let sel = &mut self.sessions.transcript.selection;
        if !sel.dragging {
            return;
        }
        sel.dragging = false;
        if sel.anchor == sel.head {
            sel.clear();
        } else {
            sel.refresh_cached_text();
        }
        cx.notify();
    }

    pub(super) fn copy_transcript_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.sessions.transcript.selection.cached_text.clone();
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show(self.t("已复制选区", "Selection copied"), cx);
        true
    }
}
