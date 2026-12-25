use super::{
    Document, Filter, Kind, PAGE, SelectionPos, SelectablePiece, TextSelection, Transcript, View,
    document::{self, Card},
    markdown::MdBlock,
};
use crate::{style::*, workspace::Workspace};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, MouseButton, MouseDownEvent, SharedString, Stateful,
    StyledText, div, list, prelude::*, px, rgb,
};
use std::ops::Range;

const PART: usize = 16 * 1024;

impl Kind {
    fn appearance(self, ui: &Workspace, p: Theme) -> (&'static str, &'static str, u32) {
        match self {
            Self::User => (ui.t("用户", "User"), "UserRound", p.blue),
            Self::Assistant => (ui.t("助手", "Assistant"), "Bot", p.green),
            Self::Call => (ui.t("工具调用", "Tool call"), TERMINAL, p.accent),
            Self::Result => (ui.t("工具结果", "Tool result"), CODE, p.sub),
            Self::Change => (ui.t("文件变更", "File change"), FILE, p.green),
            Self::Task => (ui.t("子任务", "Subtask"), BRANCH, p.accent),
            Self::Error => (ui.t("异常", "Error"), "AlertTriangle", p.red),
            Self::Context => (ui.t("模型", "Model"), GRID, p.muted),
        }
    }
}

fn marks(body: &str, needle: &str, p: Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    document::ranges(body, needle, 512)
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    background_color: Some(rgb(p.primary).into()),
                    color: Some(rgb(p.on_primary).into()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn selectable_text(
    position: usize,
    block_id: usize,
    body: &str,
    base_highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_overrides: Vec<(Range<usize>, SharedString)>,
    mono_font: Option<String>,
    ink: u32,
    size: f32,
    line_height: f32,
    state: &Transcript,
    p: Theme,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let search = marks(body, &state.query, p);
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = if !search.is_empty() {
        gpui::combine_highlights(base_highlights, search).collect()
    } else {
        base_highlights
    };
    if let Some(sel_range) = state.selection.range_for(position, block_id, body.len()) {
        let sel_style = HighlightStyle {
            background_color: Some(rgb(crate::settings::mix(p.panel, p.accent, 36)).into()),
            ..Default::default()
        };
        highlights = gpui::combine_highlights(highlights, [(sel_range, sel_style)]).collect();
    }

    let owned = body.to_owned();
    let mut styled = StyledText::new(owned.clone()).with_highlights(highlights);
    if !font_overrides.is_empty() {
        styled = styled.with_font_family_overrides(font_overrides);
    }
    let layout = styled.layout().clone();
    state.selection.pieces.borrow_mut().insert(
        (position, block_id),
        SelectablePiece {
            text: owned.clone(),
            layout: layout.clone(),
        },
    );

    let el_id = (position << 16).wrapping_add(block_id);
    let mut el = div()
        .id(("tx-piece", el_id))
        .w_full()
        .min_w_0()
        .text_color(rgb(ink))
        .text_size(px(size))
        .line_height(px(line_height))
        .cursor_text()
        .child(styled)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                w.focus(&ui.focus, cx);
                ui.sessions.field = None;
                ui.preedit.clear();
                let raw = match layout.index_for_position(e.position) {
                    Ok(i) | Err(i) => i,
                };
                let byte = owned.floor_char_boundary(raw.min(owned.len()));
                let pos_now = SelectionPos {
                    pos: position,
                    block: block_id,
                    byte,
                };
                let sel = &mut ui.sessions.transcript.selection;
                if e.modifiers.shift && sel.anchor.is_some() {
                    sel.head = Some(pos_now);
                    sel.dragging = true;
                } else if e.click_count >= 3 {
                    sel.anchor = Some(SelectionPos {
                        pos: position,
                        block: block_id,
                        byte: 0,
                    });
                    sel.head = Some(SelectionPos {
                        pos: position,
                        block: block_id,
                        byte: owned.len(),
                    });
                    sel.dragging = false;
                } else if e.click_count == 2 {
                    let (start, end) = TextSelection::word_bounds(&owned, byte);
                    sel.anchor = Some(SelectionPos {
                        pos: position,
                        block: block_id,
                        byte: start,
                    });
                    sel.head = Some(SelectionPos {
                        pos: position,
                        block: block_id,
                        byte: end,
                    });
                    sel.dragging = false;
                } else {
                    sel.anchor = Some(pos_now);
                    sel.head = Some(pos_now);
                    sel.dragging = true;
                }
                sel.refresh_cached_text();
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|ui, _, _, cx| {
                if ui.sessions.transcript.has_selection() {
                    cx.stop_propagation();
                    ui.copy_transcript_selection(cx);
                }
            }),
        );
    if let Some(mono) = mono_font {
        el = el.font_family(mono);
    }
    el
}

impl Workspace {
    pub(in crate::session_history) fn transcript_body(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.transcript;
        state.selection.pieces.borrow_mut().clear();
        let mut body = col().flex_1().min_h_0().min_w_0().overflow_hidden();
        let notice = |msg| text(msg, 13., p.sub).p(px(16.));
        if state.error {
            return body.child(notice(self.t(
                "历史已变化或文件不可读，请刷新后重试。",
                "History changed or is unavailable. Refresh to retry.",
            )));
        }
        if state.loading {
            return body.child(notice(self.t("读取会话中…", "Reading session…")));
        }
        let Some(doc) = &state.doc else {
            return body.child(notice(
                self.t("选择左侧的会话查看详情", "Select a session to see details"),
            ));
        };
        if doc.partial {
            body = body.child(
                text(
                    self.t(
                        "部分记录无法解码或超出安全上限",
                        "Some records were malformed or exceeded safe limits",
                    ),
                    11.,
                    p.accent,
                )
                .px(px(12.))
                .flex_none(),
            );
        }
        if state.view == View::Context {
            return body.child(self.transcript_metrics(doc, p));
        }
        if matches!(
            state.view,
            View::Process
                | View::Tools
                | View::Subtasks
                | View::Canvas
                | View::Changes
                | View::Prompts
        ) {
            body = body.child(self.event_controls(doc, p, cx));
        }
        let Some(scroll) = state
            .scroll
            .clone()
            .filter(|_| !state.page.cards.is_empty())
        else {
            return body.child(notice(match state.view {
                View::Prompts => self.t("本会话没有用户 Prompt", "No user prompts in this session"),
                View::Changes => self.t("没有可识别的文件修改记录", "No file change records found"),
                View::Subtasks => self.t("没有识别到子任务调用", "No subtask calls found"),
                View::Tools => self.t("没有识别到工具事件", "No tool activity found"),
                _ => self.t("没有对应记录", "No matching records"),
            }));
        };
        let events = list(
            scroll.clone(),
            cx.processor(move |ui, i: usize, _, cx| {
                ui.transcript_card(i, p, cx).into_any_element()
            }),
        )
        .h_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .py(px(6.));
        body = body.child(
            col()
                .id("transcript-select-area")
                .flex_1()
                .w_full()
                .min_h_0()
                .min_w_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, _, _, cx| {
                        if ui.sessions.transcript.has_selection() {
                            ui.sessions.transcript.clear_selection();
                            cx.notify();
                        }
                    }),
                )
                .child(crate::session_history::scroll::pane(
                    "transcript-scroll",
                    scroll,
                    events,
                    p,
                )),
        );
        let start = state.page.start;
        let end = start + state.page.cards.len();
        let total = state.indices.len();
        if start != 0 || end < total {
            body = body.child(
                row()
                    .flex_none()
                    .justify_center()
                    .gap(px(8.))
                    .py(px(3.))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(
                        p.icon_button("history-earlier", BACK)
                            .tooltip(p.tip(self.t("上一页", "Previous page")))
                            .when(start == 0, |el| el.opacity(0.35).cursor_default())
                            .when(start != 0, |el| {
                                el.on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.read_detail_page(start.saturating_sub(PAGE), cx)
                                }))
                            }),
                    )
                    .child(text(format!("{}–{end} / {total}", start + 1), 12., p.sub))
                    .child(
                        p.icon_button("history-later", ARROW)
                            .tooltip(p.tip(self.t("下一页", "Next page")))
                            .when(end == total, |el| el.opacity(0.35).cursor_default())
                            .when(end < total, |el| {
                                el.on_click(
                                    cx.listener(move |ui, _, _, cx| ui.read_detail_page(end, cx)),
                                )
                            }),
                    ),
            );
        }
        body
    }

    fn event_controls(&self, doc: &Document, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.transcript;
        let summary = match state.view {
            View::Canvas => format!(
                "{} {}  ·  {} {}",
                doc.turns,
                self.t("轮对话", "turns"),
                doc.calls,
                self.t("次调用", "calls")
            ),
            View::Tools => format!(
                "{} {}  ·  {} {}",
                doc.calls,
                self.t("次调用", "calls"),
                doc.errors,
                self.t("条异常", "errors")
            ),
            View::Changes => format!(
                "{} {} · {}",
                doc.changes,
                self.t("条变更", "changes"),
                self.t(
                    "来自历史记录，并非当前磁盘状态",
                    "Historical, not the working tree"
                )
            ),
            View::Prompts => format!(
                "{} · {}",
                self.t("本会话 Prompt", "Session prompts"),
                state.indices.len()
            ),
            View::Subtasks => format!(
                "{} · {}",
                self.t("主会话中的子任务调用", "Subtasks in parent session"),
                state.indices.len()
            ),
            _ => format!(
                "{} {}  ·  {} {}",
                doc.events.len(),
                self.t("条事件", "events"),
                doc.errors,
                self.t("条异常", "errors")
            ),
        };
        let mut bar = row()
            .flex_none()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .gap(px(4.))
            .py(px(6.))
            .child(text(summary, 12., p.sub).flex_1().min_w_0().truncate());
        if matches!(state.view, View::Process | View::Canvas) {
            for (i, (filter, name)) in [
                (Filter::All, self.t("全部", "All")),
                (Filter::Errors, self.t("异常", "Errors")),
                (Filter::Files, self.t("文件", "Files")),
                (Filter::Tools, self.t("工具", "Tools")),
            ]
            .into_iter()
            .enumerate()
            {
                bar = bar.child(
                    row()
                        .id(("event-filter", i))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded_md()
                        .cursor_pointer()
                        .when(state.filter == filter, |el| el.bg(rgb(p.active)))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(text(
                            name,
                            12.,
                            if filter == state.filter {
                                p.accent
                            } else {
                                p.sub
                            },
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.transcript.filter = filter;
                            ui.rebuild_transcript(None, false, cx);
                        })),
                );
            }
        }
        if state.view == View::Canvas {
            for (i, (delta, glyph)) in [(-1, MINUS), (1, ADD)].into_iter().enumerate() {
                let zoom = (state.zoom + delta).clamp(-2, 4);
                bar = bar.child(
                    p.icon_button(("canvas-zoom", i), glyph)
                        .size(px(24.))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.transcript.zoom = zoom;
                            if let Some(scroll) = &ui.sessions.transcript.scroll {
                                scroll.remeasure();
                            }
                            cx.notify();
                        })),
                );
            }
            bar = bar.child(text(format!("{}%", 100 + state.zoom * 10), 11., p.muted));
        }
        bar
    }

    fn transcript_card(&self, i: usize, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.transcript;
        let Some(doc) = &state.doc else { return div() };
        let Some(card) = state.page.cards.get(i) else {
            return div();
        };
        let index = card.index;
        let event = &doc.events[index];
        let (label, glyph, ink) = event.kind.appearance(self, p);
        let position = state.page.start + i;
        let matched = state.hits.binary_search(&position).is_ok();
        let focus = state.focused == Some(position);
        let open = state.expanded == Some(index);
        let compact = matches!(
            state.view,
            View::Process | View::Canvas | View::Subtasks | View::Tools
        );
        let canvas = state.view == View::Canvas;
        let user = event.kind == Kind::User;
        let chat = matches!(state.view, View::Conversation | View::Raw) && event.kind.message();
        let thread = matches!(state.view, View::Process | View::Subtasks | View::Canvas);
        let jump = !matches!(state.view, View::Raw | View::Conversation);
        let indent = if canvas {
            let lane = match event.kind {
                Kind::User => 0.,
                Kind::Assistant => 24.,
                Kind::Change => 68.,
                _ => 48.,
            };
            lane * (1. + f32::from(state.zoom) / 10.)
        } else if state.view == View::Subtasks {
            18.
        } else {
            0.
        };
        let mut header = row().min_w_0().gap(px(7.)).flex_none().when(!chat, |line| {
            line.child(icon(glyph, 14., ink))
                .child(text(label, 12., ink).font_weight(FontWeight::SEMIBOLD))
                .child(text(format!("#{}", index + 1), 11., p.muted))
        });
        if canvas {
            header = header.child(p.badge(format!("{} {}", self.t("轮", "Turn"), event.turn)));
        }
        header = header
            .when(!chat, |line| {
                line.child(text(&card.label, 12., p.text).flex_1().min_w_0().truncate())
            })
            .child(text(&event.time, 11., p.muted));
        if chat
            && !user
            && let Some([in_t, out_t, cache_t]) = event.usage
        {
            let mut summary = format!(
                "in {} / out {}",
                super::super::report::format_thousands(u128::from(in_t)),
                super::super::report::format_thousands(u128::from(out_t)),
            );
            if cache_t > 0 {
                summary.push_str(&format!(
                    " / cache {}",
                    super::super::report::format_thousands(u128::from(cache_t))
                ));
            }
            if let Some(model) = event.model.as_deref() {
                header = header.child(
                    text(summary, 11., p.muted)
                        .id(("turn-usage", index))
                        .tooltip(p.tip(model.to_owned())),
                );
            } else {
                header = header.child(text(summary, 11., p.muted));
            }
        }
        header = header
            .when(jump, |line| {
                line.child(
                    p.icon_button(("jump-event", index), EXTERNAL)
                        .size(px(24.))
                        .tooltip(p.tip(self.t("定位到原文", "Jump to transcript")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.set_detail_view(View::Raw, Some(index), cx);
                        })),
                )
            })
            .child(
                p.icon_button(("copy-event", index), COPY)
                    .size(px(24.))
                    .tooltip(p.tip(self.t("复制完整内容", "Copy full text")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.detail_text(index, true, cx);
                    })),
            );
        let border = if chat && user {
            crate::settings::mix(p.panel, p.green, 48)
        } else if chat {
            crate::settings::mix(p.panel, p.line, 32)
        } else {
            p.line
        };
        let mut bubble = col()
            .when(!chat, |el| el.w_full())
            .max_w_full()
            .min_w_0()
            .text_color(rgb(p.text))
            .overflow_hidden()
            .px(px(12.))
            .py(px(8.))
            .gap(px(5.))
            .border_1()
            .rounded(px(if chat { 7. } else { 10. }))
            .when(chat, |card| card.shadow_sm())
            .border_color(rgb(if focus {
                p.accent
            } else if matched {
                p.blue
            } else {
                border
            }))
            .bg(rgb(if chat && user {
                crate::settings::mix(p.panel, p.green, 43)
            } else {
                p.panel
            }));
        let mut header = Some(header);
        if !chat {
            bubble = bubble.children(header.take());
        }
        let (content, truncated) = Self::visible_fragment(card, state, compact, open);
        let size = if canvas {
            12. * (1. + f32::from(state.zoom) / 10.)
        } else if compact {
            12.
        } else {
            13.
        };
        let mut block_seq = 0usize;
        let mut next_block = || {
            let id = block_seq;
            block_seq += 1;
            id
        };
        if chat {
            let normalized = (chat && user)
                .then(|| super::super::sidebar::format_history_title(content, self.prefs.lang));
            let display = normalized.as_deref().unwrap_or(content);
            let mono = self.prefs.appearance.mono_font();
            for block in super::markdown::parse(display, p) {
                match block {
                    MdBlock::Heading { level, content: run } => {
                        let block_id = next_block();
                        let h_size = size
                            * match level {
                                1 => 1.38,
                                2 => 1.24,
                                3 => 1.12,
                                _ => 1.05,
                            };
                        let (highlights, fonts) = run.highlight_ranges(mono, p);
                        bubble = bubble.child(
                            selectable_text(
                                position,
                                block_id,
                                &run.text,
                                highlights,
                                fonts,
                                None,
                                p.text,
                                h_size,
                                h_size * 1.45,
                                state,
                                p,
                                cx,
                            )
                            .font_weight(FontWeight::SEMIBOLD),
                        );
                    }
                    MdBlock::Paragraph {
                        content: run,
                        quote,
                        indent,
                    } => {
                        let block_id = next_block();
                        let (highlights, fonts) = run.highlight_ranges(mono, p);
                        let piece = selectable_text(
                            position,
                            block_id,
                            &run.text,
                            highlights,
                            fonts,
                            None,
                            if quote { p.sub } else { p.text },
                            size,
                            size * 1.62,
                            state,
                            p,
                            cx,
                        );
                        if quote || indent > 0 {
                            bubble = bubble.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .when(indent > 0, |el| {
                                        el.pl(px((indent.min(6) as f32) * 14.))
                                    })
                                    .when(quote, |el| {
                                        el.border_l_2()
                                            .border_color(rgb(p.accent))
                                            .pl(px(10.))
                                    })
                                    .child(piece),
                            );
                        } else {
                            bubble = bubble.child(piece);
                        }
                    }
                    MdBlock::Code {
                        language,
                        content: run,
                    } => {
                        let block_id = next_block();
                        let (highlights, fonts) = run.highlight_ranges(mono, p);
                        let code_size = (size - 1.).max(11.);
                        bubble = bubble.child(
                            col()
                                .w_full()
                                .min_w_0()
                                .p(px(9.))
                                .my(px(2.))
                                .bg(rgb(p.bg))
                                .border_1()
                                .border_color(rgb(p.line))
                                .rounded_md()
                                .gap(px(5.))
                                .when(!language.is_empty(), |el| {
                                    el.child(text(language, 10.5, p.muted).truncate())
                                })
                                .child(selectable_text(
                                    position,
                                    block_id,
                                    &run.text,
                                    highlights,
                                    fonts,
                                    Some(mono.to_owned()),
                                    p.text,
                                    code_size,
                                    code_size * 1.5,
                                    state,
                                    p,
                                    cx,
                                )),
                        );
                    }
                    MdBlock::TableRow { header, cells } => {
                        let cell_size = (size - 0.5).max(11.5);
                        bubble = bubble.child(
                            row()
                                .w_full()
                                .min_w_0()
                                .items_start()
                                .border_b_1()
                                .border_color(rgb(p.line))
                                .when(header, |el| {
                                    el.bg(rgb(p.rail)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .children(cells.into_iter().map(|cell_run| {
                                    let block_id = next_block();
                                    let (highlights, fonts) = cell_run.highlight_ranges(mono, p);
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .px(px(7.))
                                        .py(px(4.))
                                        .child(selectable_text(
                                            position,
                                            block_id,
                                            &cell_run.text,
                                            highlights,
                                            fonts,
                                            None,
                                            p.text,
                                            cell_size,
                                            cell_size * 1.5,
                                            state,
                                            p,
                                            cx,
                                        ))
                                })),
                        );
                    }
                    MdBlock::Rule => {
                        bubble =
                            bubble.child(div().w_full().h(px(1.)).my(px(4.)).bg(rgb(p.line)));
                    }
                }
            }
        } else if event.kind == Kind::Change && content.lines().take(241).count() <= 240 {
            let block_id = next_block();
            let mono = self.prefs.appearance.mono_font().to_owned();
            let mut diff_text = String::with_capacity(content.len());
            let mut diff_highlights = Vec::new();
            for (idx, line) in content.lines().enumerate() {
                if idx > 0 {
                    diff_text.push('\n');
                }
                let start = diff_text.len();
                diff_text.push_str(line);
                let color = match line.as_bytes().first() {
                    Some(b'+') => p.green,
                    Some(b'-') => p.red,
                    Some(b'@') => p.blue,
                    _ => p.sub,
                };
                if start < diff_text.len() {
                    diff_highlights.push((
                        start..diff_text.len(),
                        HighlightStyle {
                            color: Some(rgb(color).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            bubble = bubble.child(
                col()
                    .w_full()
                    .min_w_0()
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .p(px(8.))
                    .child(selectable_text(
                        position,
                        block_id,
                        &diff_text,
                        diff_highlights,
                        Vec::new(),
                        Some(mono),
                        p.sub,
                        12.,
                        18.,
                        state,
                        p,
                        cx,
                    )),
            );
        } else {
            let block_id = next_block();
            let formatted = if matches!(event.kind, Kind::Call | Kind::Task) {
                super::markdown::format_tool_body(content)
            } else {
                std::borrow::Cow::Borrowed(content)
            };
            let mono = (!event.kind.message() && !compact)
                .then(|| self.prefs.appearance.mono_font().to_owned());
            bubble = bubble.child(selectable_text(
                position,
                block_id,
                formatted.as_ref(),
                Vec::new(),
                Vec::new(),
                mono,
                p.text,
                size,
                size * 1.55,
                state,
                p,
                cx,
            ));
        }
        if open || truncated {
            let mut actions = row().gap(px(6.)).justify_end();
            if open
                && let Some(full) = &state.full
                && full.len() > PART
            {
                let parts = full.len().div_ceil(PART);
                for (n, glyph) in [
                    (state.part.saturating_sub(1), BACK),
                    ((state.part + 1).min(parts - 1), ARROW),
                ] {
                    if n != state.part {
                        actions = actions.child(
                            p.icon_button(("event-part", n), glyph)
                                .size(px(23.))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    let state = &mut ui.sessions.transcript;
                                    state.part = n;
                                    if let Some(scroll) = &state.scroll {
                                        scroll.remeasure();
                                        scroll.scroll_to(gpui::ListOffset {
                                            item_ix: i,
                                            offset_in_item: px(0.),
                                        });
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
                actions =
                    actions.child(text(format!("{}/{}", state.part + 1, parts), 11., p.muted));
            }
            actions = actions.child(
                p.button(
                    ("show-event", index),
                    if open {
                        self.t("收起", "Collapse")
                    } else {
                        self.t("展开全文", "Expand")
                    },
                )
                .h(px(24.))
                .on_click(cx.listener(move |ui, _, _, cx| ui.detail_text(index, false, cx))),
            );
            bubble = bubble.child(actions);
        }
        if let Some(header) = header {
            let avatar = || {
                row()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(rgb(crate::settings::mix(p.panel, ink, 12)))
                    .border_1()
                    .border_color(rgb(p.line))
                    .overflow_hidden()
                    .child(crate::artwork::image(
                        if user { "history/user" } else { "history/ai" },
                        32.,
                    ))
            };
            let stack = col()
                .min_w_0()
                .max_w(px(780.))
                .gap(px(8.))
                .when(user, |el| el.items_end())
                .when(!user, |el| el.items_start())
                .child(header)
                .child(bubble);
            return row()
                .w_full()
                .items_start()
                .gap(px(11.))
                .px(px(17.))
                .py(px(10.))
                .when(user, |line| line.justify_end())
                .when(!user, |line| line.child(avatar()))
                .child(
                    col()
                        .min_w_0()
                        .max_w(gpui::relative(0.72))
                        .when(user, |el| el.items_end())
                        .child(stack),
                )
                .when(user, |line| line.child(avatar()));
        }
        row()
            .w_full()
            .px(px(12.))
            .py(px(5.))
            .items_stretch()
            .when(thread, |r| {
                r.child(
                    col()
                        .w(px(14.))
                        .flex_none()
                        .items_center()
                        .mr(px(6.))
                        .child(div().w(px(1.)).h(px(14.)).bg(rgb(p.line)))
                        .child(dot(ink))
                        .child(div().w(px(1.)).flex_1().bg(rgb(p.line))),
                )
            })
            .child(col().flex_1().min_w_0().pl(px(indent)).child(bubble))
    }

    fn visible_fragment<'a>(
        card: &'a Card,
        state: &'a Transcript,
        compact: bool,
        open: bool,
    ) -> (&'a str, bool) {
        if open && let Some(full) = &state.full {
            let start = full.floor_char_boundary((state.part * PART).min(full.len()));
            let end = full.floor_char_boundary(((state.part + 1) * PART).min(full.len()));
            return (&full[start..end], false);
        }
        let text = &card.body;
        let limit = if open || state.view == View::Conversation {
            text.len()
        } else if state.view == View::Raw && state.query.is_empty() {
            raw_preview_length(text)
        } else if compact {
            260
        } else {
            3800
        };
        let range = document::snippet(text, &state.query, limit);
        let clipped = card.clipped || range.len() != text.len();
        (&text[range], clipped)
    }
}

fn raw_preview_length(body: &str) -> usize {
    let head = body
        .split_inclusive('\n')
        .take(5)
        .map(str::len)
        .sum::<usize>();
    let limit = body.char_indices().nth(900).map_or(body.len(), |(i, _)| i);
    if body.lines().take(8).count() >= 8 || body.len() > limit {
        head.min(limit)
    } else {
        body.len()
    }
}
