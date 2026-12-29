//! 详情正文的划选与复制。StyledText 不带选区，这里用「事件、正文块、字节」记录两端，
//! 滚动、补页和倒序都不会让选区漂移。
use super::{Transcript, document::Card, render};
use crate::{
    style::{Theme, row},
    workspace::Workspace,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Div, Element, ElementId,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, StyledText, Task, TextLayout, Window, canvas, point, prelude::*, px, rgb,
};
use std::{cell::RefCell, ops::Range, rc::Rc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

type Styles = Vec<(Range<usize>, HighlightStyle)>;
/// 当前驻留页内的卡片位置、块序号、字节偏移；元组顺序即阅读顺序。
type Place = (usize, usize, usize);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Grain {
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    event: usize,
    block: usize,
    range: Range<usize>,
}

struct Painted {
    event: usize,
    block: usize,
    text: SharedString,
    layout: TextLayout,
    bounds: Bounds<Pixels>,
}

type Frame = Rc<RefCell<Vec<Painted>>>;

#[derive(Default)]
pub(super) struct Selection {
    /// 按下处与当前处；单击留下两个空区间，供 Shift 单击续选。
    ends: Option<[Span; 2]>,
    grain: Grain,
    drag: Option<(Point<Pixels>, Task<()>)>,
    frame: Frame,
}

impl Selection {
    pub(super) fn clear(&mut self) {
        self.ends = None;
        self.drag = None;
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 上一帧的排版结果不能参与本帧命中。
    pub(super) fn begin_frame(&self) {
        self.frame.borrow_mut().clear();
    }

    /// 任一端已被翻页淘汰时，中间正文不再完整，不留下只能复制一半的选区。
    pub(super) fn retain(&mut self, cards: &[Card]) {
        if self.ends.as_ref().is_some_and(|ends| {
            ends.iter()
                .any(|end| !cards.iter().any(|card| card.index == end.event))
        }) {
            self.clear();
        }
    }

    pub(super) fn places(&self, cards: &[Card]) -> Option<(Place, Place)> {
        let [a, b] = self.ends.as_ref()?;
        let locate = |span: &Span| {
            let card = cards.iter().position(|card| card.index == span.event)?;
            Some((
                (card, span.block, span.range.start),
                (card, span.block, span.range.end),
            ))
        };
        let (a, b) = (locate(a)?, locate(b)?);
        let (start, end) = (a.0.min(b.0), a.1.max(b.1));
        (start < end).then_some((start, end))
    }

    pub(super) fn text(
        &self,
        key: (usize, usize),
        value: String,
        styles: Styles,
        fonts: Vec<(Range<usize>, SharedString)>,
        selected: Range<usize>,
        p: Theme,
    ) -> gpui::AnyElement {
        let value = SharedString::from(value);
        let styles = overlay(
            styles,
            selected,
            HighlightStyle {
                color: Some(rgb(p.text).into()),
                background_color: Some(rgb(ink(p)).into()),
                ..Default::default()
            },
        );
        Body {
            text: StyledText::new(value.clone())
                .with_highlights(styles)
                .with_font_family_overrides(fonts),
            value,
            key,
            frame: self.frame.clone(),
        }
        .into_any_element()
    }

    fn hit(&self, at: Point<Pixels>, grain: Grain) -> Option<(Span, bool)> {
        let frame = self.frame.borrow();
        let block = frame.iter().min_by_key(|block| {
            if at.y < block.bounds.top() {
                block.bounds.top() - at.y
            } else {
                (at.y - block.bounds.bottom()).max(px(0.))
            }
        })?;
        let offset = block.offset(at, grain == Grain::Char);
        let range = match grain {
            Grain::Char => offset..offset,
            Grain::Word => word(&block.text, offset),
            Grain::Line => line(&block.text, offset),
        };
        Some((
            Span {
                event: block.event,
                block: block.block,
                range,
            },
            block.bounds.contains(&at),
        ))
    }
}

pub(super) fn ink(p: Theme) -> u32 {
    crate::settings::mix(p.panel, p.blue, 34)
}

/// 返回该块被选中的字节区间，不相交时为空。
pub(super) fn covered(
    places: Option<(Place, Place)>,
    card: usize,
    block: usize,
    len: usize,
) -> Range<usize> {
    let Some((start, end)) = places else {
        return 0..0;
    };
    let edge =
        |place: Place, before: usize, after: usize| match (card, block).cmp(&(place.0, place.1)) {
            std::cmp::Ordering::Less => before,
            std::cmp::Ordering::Equal => place.2.min(len),
            std::cmp::Ordering::Greater => after,
        };
    edge(start, len, 0)..edge(end, len, 0)
}

/// 取一条消息中选中的文字。选区一端常落在相邻块的边界上，这样的块不带进换行；中间的空行保留。
fn pick(texts: &[String], card: usize, (start, end): (Place, Place)) -> String {
    let mut lines = Vec::new();
    for (block, text) in texts.iter().enumerate() {
        let at = (card, block);
        if at < (start.0, start.1) || at > (end.0, end.1) {
            continue;
        }
        let range = covered(Some((start, end)), card, block, text.len());
        let edge = at == (start.0, start.1) || at == (end.0, end.1);
        if !edge || !range.is_empty() {
            lines.push(text.get(range).unwrap_or_default());
        }
    }
    lines.join("\n")
}

/// 跨消息以空行分隔，没有选中文字的消息不留下空行。
fn join(parts: impl Iterator<Item = String>) -> String {
    let mut result = String::new();
    for part in parts.filter(|part| !part.is_empty()) {
        if !result.is_empty() {
            result.truncate(result.trim_end_matches('\n').len());
            result.push_str("\n\n");
        }
        result.push_str(&part);
    }
    result
}

/// 选区覆盖在排版和搜索样式之上。with_highlights 要求区间有序且不重叠。
fn overlay(styles: Styles, selected: Range<usize>, style: HighlightStyle) -> Styles {
    if selected.is_empty() {
        return styles;
    }
    let mut result = Vec::with_capacity(styles.len() + 3);
    let mut next = selected.start;
    for (range, base) in styles {
        let start = range.start.max(selected.start);
        let end = range.end.min(selected.end);
        if start >= end {
            if range.start >= selected.end && next < selected.end {
                result.push((next..selected.end, style));
                next = selected.end;
            }
            result.push((range, base));
            continue;
        }
        if range.start < start {
            result.push((range.start..start, base));
        }
        if next < start {
            result.push((next..start, style));
        }
        result.push((start..end, base.highlight(style)));
        next = end;
        if end < range.end {
            result.push((end..range.end, base));
        }
    }
    if next < selected.end {
        result.push((next..selected.end, style));
    }
    result
}

fn line(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

fn word(text: &str, at: usize) -> Range<usize> {
    let line = line(text, at);
    text[line.clone()]
        .split_word_bound_indices()
        .map(|(offset, s)| line.start + offset..line.start + offset + s.len())
        .find(|r| r.contains(&at) || at == line.end && r.end == line.end)
        .unwrap_or(line)
}

impl Painted {
    fn offset(&self, at: Point<Pixels>, closest: bool) -> usize {
        let height = self.layout.line_height();
        let lines = self.layout.line_layouts();
        let mut top = self.bounds.top();
        let mut start = 0;
        for (n, line) in lines.iter().enumerate() {
            let size = line.size(height).height;
            if at.y < top + size || n + 1 == lines.len() {
                // 行内坐标限制在本行，指针在文字上方或下方时仍落到首行或末行。
                let local = point(
                    at.x - self.bounds.left(),
                    (at.y - top).min(size - px(1.)).max(px(0.)),
                );
                let index = if closest {
                    line.closest_index_for_position(local, height)
                } else {
                    line.index_for_position(local, height)
                };
                let (Ok(index) | Err(index)) = index;
                return self.text.floor_char_boundary(start + index);
            }
            top += size;
            start += line.len() + 1;
        }
        0
    }
}

/// 只登记真正进入预绘的正文；列表为测量高度而渲染的离屏行没有坐标。
struct Body {
    text: StyledText,
    value: SharedString,
    key: (usize, usize),
    frame: Frame,
}

impl Element for Body {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.text.prepaint(id, inspector, bounds, state, window, cx);
        self.frame.borrow_mut().push(Painted {
            event: self.key.0,
            block: self.key.1,
            text: self.value.clone(),
            layout: self.text.layout().clone(),
            bounds,
        });
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        self.text
            .paint(id, inspector, bounds, state, &mut (), window, cx);
    }
}

impl Transcript {
    /// 按显示内容取字，跨消息以空行分隔；原始 Markdown 仍由消息的复制按钮提供。
    pub(super) fn selected_text(&self) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let (start, end) = self.selection.places(&self.page.cards)?;
        let cards = self.page.cards.iter().enumerate();
        let text = join(cards.take(end.0 + 1).skip(start.0).map(|(i, card)| {
            let kind = doc.events[card.index].kind;
            pick(&render::texts(self, card, kind), i, (start, end))
        }));
        (!text.is_empty()).then_some(text)
    }

    fn aim(&mut self) -> bool {
        let (Some((pointer, _)), Some(scroll)) = (&self.selection.drag, &self.scroll) else {
            return false;
        };
        let view = scroll.viewport_bounds();
        let at = point(
            pointer.x,
            pointer.y.min(view.bottom() - px(1.)).max(view.top()),
        );
        let Some((span, _)) = self.selection.hit(at, self.selection.grain) else {
            return false;
        };
        match &mut self.selection.ends {
            Some(ends) if ends[1] != span => {
                ends[1] = span;
                true
            }
            _ => false,
        }
    }

    /// 拖到正文上下边缘之外时继续滚动，返回是否真的移动。
    fn edge_scroll(&self) -> bool {
        let (Some((pointer, _)), Some(scroll)) = (&self.selection.drag, &self.scroll) else {
            return false;
        };
        let view = scroll.viewport_bounds();
        let over = f32::from(if pointer.y < view.top() {
            pointer.y - view.top()
        } else {
            (pointer.y - view.bottom()).max(px(0.))
        });
        let passed = -f32::from(scroll.scroll_px_offset_for_scrollbar().y);
        let left = f32::from(scroll.max_offset_for_scrollbar().y) - passed;
        let step = edge_step(over).clamp(-passed.max(0.), left.max(0.));
        scroll.scroll_by(px(step));
        step != 0.
    }

    fn visible(&self) -> Option<Range<usize>> {
        let first = self.scroll.as_ref()?.logical_scroll_top().item_ix;
        let event = self.selection.frame.borrow().last()?.event;
        let last = self.page.cards.iter().position(|c| c.index == event)?;
        Some(first..last + 1)
    }
}

fn edge_step(over: f32) -> f32 {
    if over == 0. {
        0.
    } else {
        over.signum() * (4. + over.abs() * 0.3).min(48.)
    }
}

impl Workspace {
    pub(super) fn selectable_transcript(
        &self,
        content: impl IntoElement,
        cx: &Context<Self>,
    ) -> Div {
        let view = cx.entity();
        // 拖动可能离开正文甚至窗口，移动和松开不能依赖元素命中。
        let track = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |ui, cx| ui.drag_transcript(e, cx));
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        view.update(cx, |ui, _| ui.sessions.transcript.selection.drag = None);
                    }
                });
            },
        )
        .absolute()
        .size_0();
        row()
            .flex_1()
            .h_full()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ui, e, _, cx| ui.press_transcript(e, cx)),
            )
            .child(content)
            .child(track)
    }

    fn press_transcript(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        let grain = match e.click_count {
            0 | 1 => Grain::Char,
            2 => Grain::Word,
            _ => Grain::Line,
        };
        let Some((span, inside)) = state.selection.hit(e.position, grain) else {
            return;
        };
        // 连点消息上的按钮不应选中邻近文字。
        if grain != Grain::Char && !inside {
            return;
        }
        state.selection.grain = grain;
        match &mut state.selection.ends {
            Some(ends) if e.modifiers.shift => ends[1] = span,
            ends => *ends = Some([span.clone(), span]),
        }
        let follow = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                if !this
                    .update(cx, |ui, cx| ui.follow_transcript_drag(cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        });
        state.selection.drag = Some((e.position, follow));
        // 搜索框的全选让位给正文选区，焦点和回车跳转保持不变。
        if let Some(field) = self.sessions.field {
            self.sessions.field_mut(field).collapse_selection();
        }
        cx.notify();
    }

    fn drag_transcript(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let state = &mut self.sessions.transcript;
        let Some((pointer, _)) = &mut state.selection.drag else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            state.selection.drag = None;
            return;
        }
        *pointer = e.position;
        if state.aim() {
            cx.notify();
        }
    }

    // 滚轮和边缘滚动后指针没有移动，也要按新位置更新选区。
    fn follow_transcript_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let state = &mut self.sessions.transcript;
        if !state.selection.dragging() {
            return false;
        }
        let scrolled = state.edge_scroll();
        let moved = state.aim();
        if scrolled && let Some(visible) = state.visible() {
            self.prefetch_detail(&visible, cx);
        }
        if scrolled || moved {
            cx.notify();
        }
        true
    }

    pub(in crate::session_history) fn copy_transcript_selection(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = self.sessions.transcript.selected_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show(self.t("已复制选区", "Selection copied"), cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{View, decode::Kind, document::Page};
    use super::*;
    use gpui::Hsla;

    fn span(event: usize, block: usize, range: Range<usize>) -> Span {
        Span {
            event,
            block,
            range,
        }
    }

    fn card(index: usize, body: &str) -> Card {
        Card {
            index,
            label: String::new(),
            body: body.into(),
            clipped: false,
        }
    }

    fn select(cards: Vec<Card>, a: Span, b: Span) -> Transcript {
        Transcript {
            page: Page { start: 0, cards },
            selection: Selection {
                ends: Some([a, b]),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn selection_follows_display_order_and_covers_middle_blocks() {
        // 倒序视图中事件 7 显示在事件 3 之前；从下往上拖与从上往下拖结果相同。
        let cards = vec![card(7, "one"), card(5, "two"), card(3, "three")];
        for (a, b) in [
            (span(7, 1, 2..2), span(3, 0, 4..4)),
            (span(3, 0, 4..4), span(7, 1, 2..2)),
        ] {
            let state = select(vec![], a, b);
            let places = state.selection.places(&cards);
            assert_eq!(places, Some(((0, 1, 2), (2, 0, 4))));
            assert_eq!(covered(places, 0, 0, 9), 9..9);
            assert_eq!(covered(places, 0, 1, 9), 2..9);
            assert_eq!(covered(places, 1, 6, 9), 0..9);
            assert_eq!(covered(places, 2, 0, 9), 0..4);
            assert_eq!(covered(places, 2, 1, 9), 0..0);
        }
        // 单击没有选中内容；双击后往回拖仍保留起始词。
        let click = select(vec![], span(5, 0, 1..1), span(5, 0, 1..1));
        assert_eq!(click.selection.places(&cards), None);
        let words = select(vec![], span(5, 0, 8..12), span(5, 0, 0..3));
        assert_eq!(
            words.selection.places(&cards),
            Some(((1, 0, 0), (1, 0, 12)))
        );
    }

    #[test]
    fn eviction_drops_a_selection_that_can_no_longer_be_copied_whole() {
        let mut state = select(vec![], span(1, 0, 0..0), span(9, 0, 3..3));
        state.selection.retain(&[card(1, "a"), card(9, "b")]);
        assert!(state.selection.ends.is_some());
        state.selection.retain(&[card(9, "b")]);
        assert!(state.selection.ends.is_none());
        let mut state = select(vec![], span(1, 0, 0..0), span(1, 0, 3..3));
        state.begin();
        assert!(state.selection.ends.is_none());
    }

    #[test]
    fn overlay_keeps_runs_sorted_and_lets_selection_win() {
        let color = |h: f32| HighlightStyle {
            background_color: Some(gpui::hsla(h, 1., 0.5, 1.)),
            ..Default::default()
        };
        let (base, picked) = (color(0.1), color(0.6));
        let styles = vec![(0..4, base), (6..8, base), (12..16, base), (20..22, base)];
        let hue = |(range, style): (Range<usize>, HighlightStyle)| {
            (range, style.background_color.map(|c: Hsla| c.h))
        };
        assert_eq!(
            overlay(styles.clone(), 2..14, picked)
                .into_iter()
                .map(hue)
                .collect::<Vec<_>>(),
            [
                (0..2, Some(0.1)),
                (2..4, Some(0.6)),
                (4..6, Some(0.6)),
                (6..8, Some(0.6)),
                (8..12, Some(0.6)),
                (12..14, Some(0.6)),
                (14..16, Some(0.1)),
                (20..22, Some(0.1)),
            ]
        );
        assert_eq!(
            overlay(styles.clone(), 9..11, picked)
                .into_iter()
                .map(|(range, _)| range)
                .collect::<Vec<_>>(),
            [0..4, 6..8, 9..11, 12..16, 20..22]
        );
        assert_eq!(overlay(styles.clone(), 5..5, picked).len(), styles.len());
        assert_eq!(overlay(vec![], 0..3, picked).len(), 1);
    }

    #[test]
    fn double_and_triple_click_stay_inside_the_line() {
        let text = "let foo_bar = 1;\n中文 😎 end";
        assert_eq!(&text[word(text, 6)], "foo_bar");
        assert_eq!(&text[word(text, 16)], ";");
        assert_eq!(&text[word(text, text.len())], "end");
        assert_eq!(&text[word(text, text.find('😎').unwrap())], "😎");
        assert_eq!(&text[line(text, 3)], "let foo_bar = 1;");
        assert_eq!(&text[line(text, 20)], "中文 😎 end");
        assert_eq!(line("", 0), 0..0);
        assert_eq!(word("", 0), 0..0);
    }

    #[test]
    fn copied_text_is_what_the_card_shows() {
        let chat = "# 标题\n**粗体** 与 `code`\n```rs\nfn a() {}\n\n```\n尾声";
        let state = Transcript::default();
        assert!(state.view == View::Conversation);
        assert_eq!(
            render::texts(&state, &card(0, chat), Kind::Assistant),
            ["标题", "粗体 与 code", "fn a() {}\n", "尾声"]
        );
        let state = Transcript {
            view: View::Changes,
            ..Default::default()
        };
        assert_eq!(
            render::texts(&state, &card(0, "-a\n\n+b"), Kind::Change),
            ["-a", "", "+b"]
        );
        assert_eq!(
            render::texts(&state, &card(0, "**原样**\n输出"), Kind::Result),
            ["**原样**\n输出"]
        );
    }

    #[test]
    fn messages_are_separated_once_and_empty_ends_add_nothing() {
        let texts = ["one", "", "two", "three"].map(String::from);
        let pick = |a, b| pick(&texts, 4, (a, b));
        assert_eq!(pick((4, 0, 1), (4, 3, 2)), "ne\n\ntwo\nth");
        assert_eq!(pick((4, 0, 3), (4, 3, 0)), "\ntwo");
        assert_eq!(pick((4, 2, 3), (4, 3, 5)), "three");
        assert_eq!(pick((3, 9, 9), (4, 0, 0)), "");
        assert_eq!(pick((4, 3, 5), (6, 0, 0)), "");
        assert_eq!(pick((3, 0, 0), (5, 0, 0)), "one\n\ntwo\nthree");
        let join = |parts: &[&str]| join(parts.iter().map(|part| part.to_string()));
        assert_eq!(join(&["", "a", "b\n", "c", ""]), "a\n\nb\n\nc");
        assert_eq!(join(&["", ""]), "");
        assert_eq!(join(&["fn a() {}\n"]), "fn a() {}\n");
    }

    #[test]
    fn edge_scroll_speed_grows_with_distance_and_is_bounded() {
        assert_eq!(edge_step(0.), 0.);
        assert!(edge_step(-1.) < -4. && edge_step(1.) > 4.);
        assert_eq!((edge_step(-900.), edge_step(900.)), (-48., 48.));
    }

    #[test]
    fn selection_colors_stay_readable_and_differ_from_search_marks() {
        let mut looks = crate::settings::Appearance::default();
        for index in 0..12 {
            looks.general.set_palettes(Some(index), Some(index));
            for light in [false, true] {
                let p = looks.theme(light);
                let contrast = crate::settings::contrast_ratio(p.text, ink(p));
                assert!(contrast >= 4.5, "{index} {light}: {contrast}");
                assert_ne!(ink(p), p.primary);
                assert_ne!(ink(p), p.panel);
            }
        }
    }
}
