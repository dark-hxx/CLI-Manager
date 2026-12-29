//! 单行输入的文本、光标与鼠标选区。绘制和命中测试共用同一份排版结果。
use crate::{
    style::{Theme, row},
    workspace::Workspace,
};
use gpui::{
    App, Bounds, ContentMask, Context, Div, ElementInputHandler, Entity, FocusHandle,
    HighlightStyle, Hitbox, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, ShapedLine, StyledText, TextAlign, TextRun,
    UnderlineStyle, Window, canvas, div, fill, point, prelude::*, px, rems, rgb, size,
};
use std::{cell::Cell, ops::Range, rc::Rc};

#[derive(Clone, Copy, Default)]
struct Mark {
    at: usize,
    anchor: Option<usize>,
    dragging: bool,
    // 刚按下鼠标时输入框可能还没有排版，留到下一帧换算成光标位置。
    press: Option<Point<Pixels>>,
    scroll: Pixels,
    // 多行输入上次露出的光标，位置没变就不再滚动。
    revealed: Option<usize>,
}

/// 光标与选区。事件监听器跨帧持有同一份状态，重绘不会打断拖选。
#[derive(Default)]
pub(crate) struct Caret(Rc<Cell<Mark>>);

impl Clone for Caret {
    // 复制出的输入是独立草稿，不能与原输入共用光标。
    fn clone(&self) -> Self {
        Self(Rc::new(Cell::new(Mark {
            dragging: false,
            press: None,
            ..self.0.get()
        })))
    }
}

impl Caret {
    fn share(&self) -> Self {
        Self(self.0.clone())
    }

    fn update(&self, change: impl FnOnce(&mut Mark)) {
        let mut mark = self.0.get();
        change(&mut mark);
        self.0.set(mark);
    }

    pub(crate) fn at(&self, len: usize) -> usize {
        self.0.get().at.min(len)
    }

    pub(crate) fn selection(&self, len: usize) -> Range<usize> {
        let at = self.at(len);
        let anchor = self.0.get().anchor.map_or(at, |anchor| anchor.min(len));
        anchor.min(at)..anchor.max(at)
    }

    pub(crate) fn place(&self, at: usize) {
        self.update(|mark| {
            mark.at = at;
            mark.anchor = None;
            mark.press = None;
        });
    }

    fn select(&self, range: Range<usize>) {
        self.update(|mark| {
            mark.anchor = Some(range.start);
            mark.at = range.end;
            mark.press = None;
        });
    }

    fn extend(&self, at: usize) {
        self.update(|mark| {
            mark.anchor.get_or_insert(mark.at);
            mark.at = at;
        });
    }

    // 光标放在开头，长内容全选时仍从头显示。
    pub(crate) fn select_all(&self, len: usize) {
        self.update(|mark| {
            mark.anchor = Some(len);
            mark.at = 0;
            mark.press = None;
            mark.dragging = false;
        });
    }

    /// 鼠标刚激活输入框：下一帧按实际字形定位光标，并继续这次拖选。
    pub(crate) fn press(&self, position: Point<Pixels>) {
        self.update(|mark| {
            mark.press = Some(position);
            mark.anchor = None;
            mark.scroll = px(0.);
        });
    }

    fn resolve_press(&self, index: impl FnOnce(Point<Pixels>) -> usize) {
        if let Some(position) = self.0.get().press {
            self.place(index(position));
            self.update(|mark| mark.dragging = true);
        }
    }

    fn down(
        &self,
        event: &MouseDownEvent,
        at: usize,
        word: impl FnOnce(usize) -> Range<usize>,
        len: usize,
    ) {
        match event.click_count {
            2 => self.select(word(at)),
            3.. => self.select_all(len),
            _ if event.modifiers.shift => self.extend(at),
            _ => self.place(at),
        }
        // 双击后的轻微抖动不应缩小已选中的词。
        self.update(|mark| mark.dragging = event.click_count < 2);
    }
}

#[derive(Clone, Default)]
pub struct Line {
    pub query: String,
    caret: Caret,
}

impl Line {
    pub(crate) fn caret(&self) -> usize {
        self.caret.at(self.query.len())
    }

    pub(crate) fn place_caret(&mut self, byte: usize) {
        self.caret.place(self.grapheme_boundary(byte));
    }

    fn grapheme_boundary(&self, byte: usize) -> usize {
        floor(&stops(&self.query, false), byte)
    }

    pub(crate) fn selection(&self) -> Range<usize> {
        self.caret.selection(self.query.len())
    }

    pub(crate) fn selected(&self) -> bool {
        !self.selection().is_empty()
    }

    pub(crate) fn selected_text(&self) -> &str {
        &self.query[self.selection()]
    }

    /// 插入后仍会保留的长度；`measure` 决定按字节、字符还是 UTF-16 计。
    pub(crate) fn retained(&self, measure: impl Fn(&str) -> usize) -> usize {
        measure(&self.query) - measure(self.selected_text())
    }

    pub(crate) fn select_all(&mut self) {
        self.caret.select_all(self.query.len());
    }

    pub(crate) fn collapse_selection(&mut self) {
        self.caret.place(self.selection().end);
    }

    pub(crate) fn press(&mut self, position: Point<Pixels>) {
        self.caret.press(position);
    }

    pub fn from_text(query: String) -> Self {
        let mut line = Self {
            query,
            caret: Caret::default(),
        };
        line.select_all();
        line
    }

    fn remove_selection(&mut self) -> bool {
        let range = self.selection();
        self.caret.place(range.start);
        self.query.drain(range.clone());
        !range.is_empty()
    }

    pub fn insert(&mut self, input: &str, max: usize) {
        self.remove_selection();
        let at = self.caret();
        let remaining = max.saturating_sub(self.query.chars().count());
        let piece: String = input
            .chars()
            .take_while(|c| !c.is_control())
            .take(remaining)
            .collect();
        self.query.insert_str(at, &piece);
        self.caret.place(at + piece.len());
    }

    pub fn edit(&mut self, key: &str) {
        if matches!(key, "backspace" | "delete") && self.remove_selection() {
            return;
        }
        let range = self.selection();
        let at = self.caret();
        let prev = self.query[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at);
        let next = self.query[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8());
        let at = match key {
            "left" if !range.is_empty() => range.start,
            "right" if !range.is_empty() => range.end,
            "left" => prev,
            "right" => next,
            "home" => 0,
            "end" => self.query.len(),
            "backspace" => {
                self.query.drain(prev..at);
                prev
            }
            "delete" => {
                self.query.drain(at..next);
                at
            }
            _ => return,
        };
        self.caret.place(at);
    }
}

/// 原文与显示文本的边界对应表；遮罩内容不会把明文带进绘制闭包。
type Stops = Vec<(usize, usize)>;

fn stops(text: &str, mask: bool) -> Stops {
    use unicode_segmentation::UnicodeSegmentation;
    if !mask {
        return text
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([text.len()])
            .map(|at| (at, at))
            .collect();
    }
    let mut shown = 0;
    let mut stops = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        stops.push((at, shown));
        shown += if c == '\n' { 1 } else { '•'.len_utf8() };
    }
    stops.push((text.len(), shown));
    stops
}

fn floor(stops: &Stops, byte: usize) -> usize {
    stops[stops.partition_point(|(at, _)| *at <= byte).max(1) - 1].0
}

/// 输入框要显示的内容：组字已经并入文本，选区和光标换算到显示位置。
struct Shown {
    text: String,
    stops: Stops,
    composition: Range<usize>,
    // 组字期间被它盖住的选区长度。
    covered: usize,
}

impl Shown {
    fn new(text: &str, caret: &Caret, preedit: &str, mask: bool) -> Self {
        let stops = stops(text, mask);
        let mut shown = if mask { hide(text) } else { text.to_owned() };
        let mut composition = 0..0;
        let mut covered = 0;
        if !preedit.is_empty() {
            // 组字替换选区，与提交后的结果一致。
            let range = caret.selection(text.len());
            let start = Self::byte(&stops, range.start);
            let end = Self::byte(&stops, range.end);
            let piece = if mask {
                hide(preedit)
            } else {
                preedit.to_owned()
            };
            shown.replace_range(start..end, &piece);
            composition = start..start + piece.len();
            covered = end - start;
        }
        Self {
            text: shown,
            stops,
            composition,
            covered,
        }
    }

    fn byte(stops: &Stops, at: usize) -> usize {
        stops[stops
            .partition_point(|(byte, _)| *byte < at)
            .min(stops.len() - 1)]
        .1
    }

    fn cursor(&self, caret: &Caret) -> usize {
        if self.composition.is_empty() {
            Self::byte(&self.stops, caret.at(usize::MAX))
        } else {
            self.composition.end
        }
    }

    fn selection(&self, caret: &Caret) -> Range<usize> {
        if !self.composition.is_empty() {
            return 0..0;
        }
        let len = self.stops[self.stops.len() - 1].0;
        let range = caret.selection(len);
        Self::byte(&self.stops, range.start)..Self::byte(&self.stops, range.end)
    }

    fn source(&self, shown: usize) -> usize {
        let shown = if shown <= self.composition.start {
            shown
        } else {
            (shown + self.covered)
                .saturating_sub(self.composition.len())
                .max(self.composition.start)
        };
        self.stops[self.stops.partition_point(|(_, at)| *at <= shown).max(1) - 1].0
    }

    fn len(&self) -> usize {
        self.stops[self.stops.len() - 1].0
    }

    fn word(&self, at: usize, mask: bool) -> Range<usize> {
        use unicode_segmentation::UnicodeSegmentation;
        // 遮罩内容不透露词的边界；组字期间没有稳定的词。
        if mask || !self.composition.is_empty() {
            return 0..self.len();
        }
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .take_while(|word| word.start <= at)
            .last()
            .unwrap_or(0..0)
    }
}

pub(crate) fn hide(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' { c } else { '•' })
        .collect()
}

/// 鼠标事件注册在窗口上，拖出输入框后仍能继续选择。
struct Pointer {
    caret: Caret,
    shown: Rc<Shown>,
    mask: bool,
    view: Entity<Workspace>,
    focus: FocusHandle,
    // 父级还要处理同一次按下，例如展开历史参数。
    bubble: bool,
}

impl Pointer {
    fn listen(
        self,
        hitbox: Hitbox,
        index: impl Fn(Point<Pixels>) -> usize + Clone + 'static,
        window: &mut Window,
    ) {
        let Self {
            caret,
            shown,
            mask,
            view,
            focus,
            bubble,
        } = self;
        let (moving, up) = (caret.share(), caret.share());
        let (drag_view, at) = (view.clone(), index.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            let at = index(event.position);
            caret.down(event, at, |at| shown.word(at, mask), shown.len());
            window.focus(&focus, cx);
            view.update(cx, |ui, cx| {
                ui.preedit.clear();
                cx.notify();
            });
            if !bubble {
                cx.stop_propagation();
            }
        });
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx: &mut App| {
            if !phase.capture() || !moving.0.get().dragging {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                moving.update(|mark| mark.dragging = false);
                return;
            }
            let at = at(event.position);
            if at != moving.0.get().at {
                moving.extend(at);
                cx.notify(drag_view.entity_id());
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
            if phase.capture() && event.button == MouseButton::Left {
                up.update(|mark| mark.dragging = false);
            }
        });
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Input<'a> {
    pub(crate) text: &'a str,
    pub(crate) caret: &'a Caret,
    pub(crate) hint: &'a str,
    pub(crate) preedit: &'a str,
    pub(crate) mask: bool,
    pub(crate) active: bool,
    pub(crate) bubble: bool,
    pub(crate) size: f32,
}

const LINE_HEIGHT: Pixels = px(19.);

fn scroll_to(scroll: Pixels, caret: Pixels, text: Pixels, width: Pixels) -> Pixels {
    let caret_width = px(2.);
    scroll
        .min(caret)
        .max(caret + caret_width - width)
        .min(text + caret_width - width)
        .max(px(0.))
}

impl Workspace {
    pub(crate) fn text_input(&self, input: Input, p: Theme, cx: &Context<Self>) -> Div {
        let Input {
            mask,
            active,
            bubble,
            ..
        } = input;
        let preedit = if active { input.preedit } else { "" };
        let shown = Rc::new(Shown::new(input.text, input.caret, preedit, mask));
        let empty = shown.text.is_empty();
        let label = if empty { input.hint } else { &shown.text };
        let label = label.replace(['\n', '\r'], " ");
        let font_size = input.size / 16.;
        let caret = input.caret.share();
        let focus = self.focus.clone();
        let view = cx.entity();
        let owner = view.clone();
        let drawing = canvas(
            move |bounds, window, cx| {
                let font = window.text_style().font();
                let run = |len, color, underline| TextRun {
                    len,
                    font: font.clone(),
                    color: rgb(color).into(),
                    background_color: None,
                    underline,
                    strikethrough: None,
                };
                let composition = shown.composition.clone();
                let runs = if empty {
                    vec![run(label.len(), p.muted, None)]
                } else {
                    let underline = UnderlineStyle {
                        color: Some(rgb(p.accent).into()),
                        thickness: px(1.),
                        wavy: false,
                    };
                    [
                        run(composition.start, p.text, None),
                        run(composition.len(), p.accent, Some(underline)),
                        run(label.len() - composition.end, p.text, None),
                    ]
                    .into_iter()
                    .filter(|run| run.len > 0)
                    .collect()
                };
                let font_size = window.rem_size() * font_size;
                let line = window
                    .text_system()
                    .shape_line(label.into(), font_size, &runs, None);
                let index = {
                    let (line, shown) = (line.clone(), shown.clone());
                    move |position: Point<Pixels>, left: Pixels| {
                        if empty {
                            0
                        } else {
                            shown.source(line.closest_index_for_x(position.x - left))
                        }
                    }
                };
                if active {
                    caret.resolve_press(|position| index(position, bounds.left()));
                }
                let (x, width) = if empty {
                    (px(0.), px(0.))
                } else {
                    (line.x_for_index(shown.cursor(&caret)), line.width)
                };
                let scroll = if active {
                    scroll_to(caret.0.get().scroll, x, width, bounds.size.width)
                } else {
                    px(0.)
                };
                caret.update(|mark| mark.scroll = scroll);
                let origin = point(bounds.left() - scroll, bounds.top());
                let cursor = Bounds::new(
                    point(origin.x + x, bounds.top() + px(1.)),
                    size(px(1.5), px(17.)),
                );
                // 内边距也属于输入框；命中区由外层的裁剪范围收住。
                let pointer = active.then(|| {
                    owner.update(cx, |ui, _| ui.cursor = Some(cursor));
                    let pointer = Pointer {
                        caret: caret.share(),
                        shown: shown.clone(),
                        mask,
                        view: owner.clone(),
                        focus: focus.clone(),
                        bubble,
                    };
                    let hitbox =
                        window.insert_hitbox(bounds.dilate(px(12.)), HitboxBehavior::Normal);
                    (pointer, hitbox, focus)
                });
                let selection = if empty || !active {
                    0..0
                } else {
                    shown.selection(&caret)
                };
                let at = move |position| index(position, origin.x);
                (line, origin, cursor, selection, pointer, at)
            },
            move |bounds, (line, origin, cursor, selection, pointer, at), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_line(&line, origin, cursor, selection, active, p, window, cx);
                });
                if let Some((pointer, hitbox, focus)) = pointer {
                    window.handle_input(&focus, ElementInputHandler::new(cursor, view), cx);
                    pointer.listen(hitbox, at, window);
                }
            },
        )
        .flex_1()
        .min_w_0()
        .h(LINE_HEIGHT);
        row().flex_1().min_w_0().child(drawing)
    }

    /// 多行输入：自动换行，由外层 `scroll` 滚动，光标移动后保持可见。
    pub(crate) fn text_area(
        &self,
        input: Input,
        scroll: ScrollHandle,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Input {
            mask,
            active,
            bubble,
            ..
        } = input;
        let preedit = if active { input.preedit } else { "" };
        let shown = Rc::new(Shown::new(input.text, input.caret, preedit, mask));
        let empty = shown.text.is_empty();
        let selection = shown.selection(input.caret);
        let mut marks = Vec::new();
        if active && !selection.is_empty() {
            marks.push((
                selection.clone(),
                HighlightStyle {
                    background_color: Some(rgb(p.active).into()),
                    ..Default::default()
                },
            ));
        } else if !shown.composition.is_empty() {
            marks.push((
                shown.composition.clone(),
                HighlightStyle {
                    color: Some(rgb(p.accent).into()),
                    ..Default::default()
                },
            ));
        }
        let label = if empty { input.hint } else { &shown.text };
        let styled = StyledText::new(label.to_owned()).with_highlights(marks);
        let layout = styled.layout().clone();
        let caret = input.caret.share();
        let focus = self.focus.clone();
        let view = cx.entity();
        let overlay = canvas(
            move |bounds, window, cx| {
                if !active {
                    return None;
                }
                let index = {
                    let (layout, shown) = (layout.clone(), shown.clone());
                    move |position| {
                        if empty {
                            return 0;
                        }
                        shown.source(match layout.index_for_position(position) {
                            Ok(at) | Err(at) => at,
                        })
                    }
                };
                if caret.0.get().press.is_some() {
                    caret.resolve_press(&index);
                    // 高亮在本帧之前已经排好，补一帧让选区与光标一致。
                    window.on_next_frame(|window, _| window.refresh());
                }
                let at = if empty { 0 } else { shown.cursor(&caret) };
                let origin = layout.position_for_index(at).unwrap_or(bounds.origin);
                let cursor = Bounds::new(origin, size(px(1.5), layout.line_height()));
                view.update(cx, |ui, _| ui.cursor = Some(cursor));
                // 只在光标移动后露出它，不和滚轮抢位置。
                if caret.0.get().revealed != Some(at) {
                    caret.update(|mark| mark.revealed = Some(at));
                    let area = scroll.bounds();
                    let inset = px(6.);
                    let delta = if cursor.top() < area.top() + inset {
                        area.top() + inset - cursor.top()
                    } else if cursor.bottom() > area.bottom() - inset {
                        area.bottom() - inset - cursor.bottom()
                    } else {
                        px(0.)
                    };
                    if delta != px(0.) && area.size.height > px(0.) {
                        let offset = scroll.offset();
                        scroll.set_offset(point(offset.x, (offset.y + delta).min(px(0.))));
                        window.on_next_frame(|window, _| window.refresh());
                    }
                }
                let pointer = Pointer {
                    caret,
                    shown,
                    mask,
                    view: view.clone(),
                    focus: focus.clone(),
                    bubble,
                };
                let hitbox = window.insert_hitbox(bounds.dilate(px(9.)), HitboxBehavior::Normal);
                Some((cursor, pointer, hitbox, index, focus, view))
            },
            move |_, active, window, cx| {
                let Some((cursor, pointer, hitbox, index, focus, view)) = active else {
                    return;
                };
                if selection.is_empty() {
                    window.paint_quad(fill(cursor, rgb(p.accent)));
                }
                window.handle_input(&focus, ElementInputHandler::new(cursor, view), cx);
                pointer.listen(hitbox, index, window);
            },
        )
        .absolute()
        .inset_0();
        div()
            .relative()
            .flex_none()
            .w_full()
            .min_h_full()
            .whitespace_normal()
            .text_size(rems(input.size / 16.))
            .line_height(px(17.))
            .text_color(rgb(if empty { p.muted } else { p.text }))
            .child(styled)
            .child(overlay)
    }

    pub fn line_field(&self, line: &Line, placeholder: &str, p: Theme, cx: &Context<Self>) -> Div {
        self.line_field_with(line, placeholder, false, p, cx)
    }

    pub(crate) fn line_field_with(
        &self,
        line: &Line,
        placeholder: &str,
        mask: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let input = self.line_input(line, placeholder);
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
            .cursor_text()
            .child(self.text_input(Input { mask, ..input }, p, cx))
    }

    pub(crate) fn line_input<'a>(&'a self, line: &'a Line, hint: &'a str) -> Input<'a> {
        Input {
            text: &line.query,
            caret: &line.caret,
            hint,
            preedit: &self.preedit,
            mask: false,
            active: true,
            bubble: false,
            size: 13.,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_line(
    line: &ShapedLine,
    origin: Point<Pixels>,
    cursor: Bounds<Pixels>,
    selection: Range<usize>,
    active: bool,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) {
    if !selection.is_empty() {
        let start = line.x_for_index(selection.start);
        let end = line.x_for_index(selection.end);
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + start, origin.y),
                size(end - start, LINE_HEIGHT),
            ),
            rgb(p.active),
        ));
    }
    let _ = line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx);
    if active && selection.is_empty() {
        window.paint_quad(fill(cursor, rgb(p.accent)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(caret: &Caret, at: usize, clicks: usize) {
        let event = MouseDownEvent {
            click_count: clicks,
            ..Default::default()
        };
        caret.down(&event, at, |_| 0..2, 4);
    }

    fn select(line: &Line, from: usize, to: usize) {
        line.caret.place(line.grapheme_boundary(from));
        line.caret.extend(line.grapheme_boundary(to));
    }

    #[test]
    fn mouse_selection_replaces_and_deletes_grapheme_aligned_text() {
        let mut line = Line::from_text("ab中😀d".into());
        select(&line, 1, 6);
        assert_eq!(&line.query[line.selection()], "b中");
        line.insert("X", 80);
        assert_eq!(line.query, "aX😀d");
        select(&line, 1, 2);
        line.edit("delete");
        assert_eq!(line.query, "a😀d");
    }

    #[test]
    fn mouse_caret_clears_select_all_and_preserves_grapheme_boundaries() {
        let mut line = Line::from_text("中e\u{301}😀文".into());
        line.place_caret(3);
        assert!(!line.selected());
        line.insert("A", 80);
        assert_eq!(line.query, "中Ae\u{301}😀文");
        line.place_caret(6); // Inside the combining mark: stay before e + accent.
        assert_eq!(line.caret(), 4);
        line.place_caret(usize::MAX);
        assert_eq!(line.caret(), line.query.len());
        line.place_caret(0);
        line.insert("前", 80);
        assert_eq!(line.query, "前中Ae\u{301}😀文");
        line.select_all();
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
        find.select_all();
        find.insert(&"船".repeat(300), 256);
        assert_eq!(find.query, "船".repeat(256));
    }

    #[test]
    fn a_redraw_keeps_the_drag_and_a_copied_draft_has_its_own_caret() {
        let line = Line::from_text("abcd".into());
        // 每次重绘都会重新取得一份句柄，拖动状态必须仍在输入行上。
        down(&line.caret.share(), 1, 1);
        let redrawn = line.caret.share();
        assert!(redrawn.0.get().dragging);
        redrawn.extend(3);
        assert_eq!(line.selected_text(), "bc");
        let copy = line.clone();
        assert!(!copy.caret.0.get().dragging);
        redrawn.extend(0);
        assert_eq!((line.selected_text(), copy.selected_text()), ("a", "bc"));
    }

    #[test]
    fn multiple_clicks_select_a_word_or_everything_without_starting_a_drag() {
        let line = Line::from_text("ab d".into());
        down(&line.caret, 1, 2);
        assert_eq!(line.selected_text(), "ab");
        assert!(!line.caret.0.get().dragging);
        down(&line.caret, 1, 3);
        assert_eq!(line.selected_text(), "ab d");
    }

    #[test]
    fn a_press_waits_for_layout_then_starts_the_selection() {
        let mut line = Line::from_text("abcd".into());
        line.press(point(px(20.), px(0.)));
        line.caret
            .resolve_press(|at| if at.x > px(10.) { 2 } else { 0 });
        assert_eq!((line.caret(), line.selected()), (2, false));
        line.caret.extend(4);
        assert_eq!(line.selected_text(), "cd");
        // 已经处理过的按下不能在下一帧把光标拉回去。
        line.caret.resolve_press(|_| 0);
        assert_eq!(line.selected_text(), "cd");
    }

    #[test]
    fn arrows_collapse_a_selection_to_its_edges() {
        let mut line = Line::from_text("abcd".into());
        select(&line, 3, 1);
        line.edit("left");
        assert_eq!((line.caret(), line.selected()), (1, false));
        select(&line, 1, 3);
        line.edit("right");
        assert_eq!((line.caret(), line.selected()), (3, false));
        line.select_all();
        assert_eq!(line.retained(str::len), 0);
    }

    #[test]
    fn masked_and_composed_text_maps_back_to_the_source() {
        let line = Line::from_text("a中c".into());
        select(&line, 1, 4);
        let shown = Shown::new(&line.query, &line.caret, "", true);
        assert_eq!(shown.text, "•••");
        assert_eq!(shown.selection(&line.caret), 3..6);
        assert_eq!([0, 3, 6, 9].map(|at| shown.source(at)), [0, 1, 4, 5]);
        assert_eq!(shown.word(1, true), 0..5);
        // 组字盖住选区，点击其后的文字仍对应原文位置。
        let shown = Shown::new(&line.query, &line.caret, "ni", false);
        assert_eq!(
            (shown.text.as_str(), shown.cursor(&line.caret)),
            ("anic", 3)
        );
        assert_eq!([1, 2, 4].map(|at| shown.source(at)), [1, 1, 5]);
        let shown = Shown::new("cargo run 中文", &line.caret, "", false);
        assert_eq!(shown.word(7, false), 6..9);
    }

    #[test]
    fn scrolling_only_moves_to_reveal_the_caret() {
        let view = |scroll, caret| scroll_to(px(scroll), px(caret), px(600.), px(100.));
        assert_eq!(view(0., 30.), px(0.));
        assert_eq!(view(0., 600.), px(502.));
        // 在可见范围内点击不能让文字从鼠标下移开。
        assert_eq!(view(502., 520.), px(502.));
        assert_eq!(view(502., 400.), px(400.));
        assert_eq!(scroll_to(px(502.), px(10.), px(10.), px(100.)), px(0.));
    }
}
