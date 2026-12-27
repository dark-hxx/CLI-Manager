//! 详情保留轻量位置索引。当前视图驻留至多三页正文，排序、搜索及跳转共用事件坐标。
mod decode;
mod document;
mod metrics;
mod render;
mod select;
#[cfg(test)]
mod tests;

use super::{reader, usage};
use crate::workspace::Workspace;
use decode::Kind;
pub(super) use decode::{EventPair, dialogue, read_lines};
use document::{Document, Filter, PAGE, Page};
use gpui::{ClipboardItem, Context, ListAlignment, ListOffset, ListState, Task, prelude::*, px};
use std::{sync::Arc, time::Duration};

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

    fn compact(self) -> bool {
        matches!(
            self,
            Self::Process | Self::Canvas | Self::Subtasks | Self::Tools
        )
    }

    pub(super) fn sortable(self) -> bool {
        !matches!(self, Self::Canvas | Self::Context | Self::Prompts)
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
    selection: select::Selection,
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
        self.selection.retain(&self.page.cards);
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
        // 拖选期间不淘汰已驻留的页，否则起点会在手势中途消失。
        if state.selection.dragging() && len >= PAGE * 3 {
            return;
        }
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
                        state.selection.clear();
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
}
