//! 对话视图只读选区与复制引擎：支持跨段落、跨代码块、跨表格、跨消息划选与链接点击区分。
use super::{
    Fold, View,
    markdown::{self, LinkTarget},
    message::prompt_parts,
    timeline::{self, Shape},
};
use crate::{
    cli::log::{Body, Item, Tone},
    settings::ProcessDensity,
    workspace::Workspace,
};
use gpui::{
    Bounds, Canvas, ClipboardItem, Context, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, SharedString, Styled, TextLayout, Window, canvas, point, px, size,
};
use std::{
    cell::RefCell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;

/// 触发拖选的最小鼠标位移（像素），小于该阈值视为普通点击。
const DRAG_THRESHOLD: f32 = 3.;
/// 拖选靠近列表上下边缘时触发自动滚动的敏感带高度（像素）。
const AUTOSCROLL_EDGE: f32 = 24.;
/// 边缘自动滚动单次步长（像素）。
const AUTOSCROLL_STEP: f32 = 14.;

/// 对话内每个可划选文本片段的稳定逻辑坐标，全局顺序与阅读顺序一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct SegId {
    pub row: usize,
    pub item: u64,
    pub block: usize,
    pub cell: usize,
    pub sub: usize,
}

impl SegId {
    pub(super) const fn new(
        row: usize,
        item: u64,
        block: usize,
        cell: usize,
        sub: usize,
    ) -> Self {
        Self {
            row,
            item,
            block,
            cell,
            sub,
        }
    }
}

/// 对话选区的端点：定位到具体文本片段及其 UTF-8 字节偏移。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ChatPoint {
    pub seg: SegId,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectMode {
    Char,
    Word,
    Block,
}

/// 对话区当前选区与拖选状态。
#[derive(Clone, Debug)]
pub(super) struct ChatSelection {
    pub anchor: ChatPoint,
    /// 双击/三击起选时保留初始词/块尾端，往回拖时也能完整包含最初选中的词或段。
    pub anchor_end: Option<usize>,
    pub head: ChatPoint,
    pub press_pos: Point<Pixels>,
    pub dragging: bool,
    pub active: bool,
    pub mode: SelectMode,
    pub pending_link: Option<(SegId, Range<usize>, LinkTarget)>,
}

impl ChatSelection {
    /// 返回规范化后的 `(start, end)` 有序区间。
    pub(super) fn ordered(&self) -> (ChatPoint, ChatPoint) {
        let anchor_hi = ChatPoint {
            seg: self.anchor.seg,
            offset: self.anchor_end.unwrap_or(self.anchor.offset),
        };
        if self.head < self.anchor {
            (self.head, anchor_hi)
        } else if self.head < anchor_hi {
            (self.anchor, anchor_hi)
        } else {
            (self.anchor, self.head)
        }
    }

    pub(super) fn is_active(&self) -> bool {
        if !self.active {
            return false;
        }
        let (start, end) = self.ordered();
        start < end
    }

    /// 计算该片段在当前选区内被覆盖的字节区间。
    pub(super) fn range_for(&self, seg: SegId, len: usize) -> Option<Range<usize>> {
        if !self.active || len == 0 {
            return None;
        }
        let (start, end) = self.ordered();
        if start >= end || seg < start.seg || seg > end.seg {
            return None;
        }
        let lo = if seg == start.seg {
            start.offset.min(len)
        } else {
            0
        };
        let hi = if seg == end.seg {
            end.offset.min(len)
        } else {
            len
        };
        (lo < hi).then_some(lo..hi)
    }
}

#[derive(Clone)]
pub(super) enum SegGeometry {
    Text(TextLayout),
    Grid(Arc<super::box_grid::GridHitMap>),
}

/// 当前帧可见的可划选片段排版缓存。
#[derive(Clone)]
pub(super) struct VisibleSeg {
    pub id: SegId,
    pub geometry: SegGeometry,
    pub bounds: Bounds<Pixels>,
    pub len: usize,
    pub text: SharedString,
}

impl VisibleSeg {
    pub(super) fn index_for_position(&self, pos: Point<Pixels>) -> Result<usize, usize> {
        match &self.geometry {
            SegGeometry::Text(layout) => layout.index_for_position(pos),
            SegGeometry::Grid(grid) => grid.index_for_position(pos),
        }
    }
}

/// 每帧收集当前屏幕内已布局的可见文本片段。
#[derive(Clone, Default)]
pub(super) struct VisibleRegistry(Rc<RefCell<Vec<VisibleSeg>>>);

impl VisibleRegistry {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub(super) fn register(&self, seg: VisibleSeg) {
        let mut items = self.0.borrow_mut();
        if let Some(existing) = items.iter_mut().find(|item| item.id == seg.id) {
            *existing = seg;
        } else {
            items.push(seg);
        }
    }

    pub(super) fn snapshot(&self) -> Vec<VisibleSeg> {
        let mut items = self.0.borrow().clone();
        items.sort_by_key(|seg| seg.id);
        items
    }

    pub(super) fn find(&self, id: SegId) -> Option<VisibleSeg> {
        self.0.borrow().iter().find(|seg| seg.id == id).cloned()
    }
}

/// 放在消息列表之前的零尺寸画布：每帧预绘制阶段先清空上一帧的可见片段登记。
pub(super) fn clear_registry_canvas(registry: VisibleRegistry) -> Canvas<()> {
    canvas(
        move |_, _, _| {
            registry.clear();
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size(px(0.))
}

/// 按可视换行边界精确计算文本字节区间对应的屏幕像素矩形列表。
pub(super) fn range_rects(
    layout: &TextLayout,
    bounds: Bounds<Pixels>,
    range: Range<usize>,
) -> Vec<Bounds<Pixels>> {
    let mut rects = Vec::new();
    let line_height = layout.line_height();
    let mut line_origin = bounds.origin;
    let mut line_start_ix = 0usize;

    for wrapped in layout.line_layouts() {
        let hard_len = wrapped.len();
        let hard_end_ix = line_start_ix + hard_len;
        let boundaries = wrapped.wrap_boundaries();
        let visual_count = boundaries.len() + 1;

        for v_ix in 0..visual_count {
            let (v_start_local, v_start_x) = if v_ix == 0 {
                (0usize, Pixels::ZERO)
            } else {
                let b = boundaries[v_ix - 1];
                let g = &wrapped.runs()[b.run_ix].glyphs[b.glyph_ix];
                (g.index, g.position.x)
            };
            let (v_end_local, v_end_x) = if v_ix < boundaries.len() {
                let b = boundaries[v_ix];
                let g = &wrapped.runs()[b.run_ix].glyphs[b.glyph_ix];
                (g.index, g.position.x)
            } else {
                (hard_len, wrapped.unwrapped_layout.width)
            };

            let v_start = line_start_ix + v_start_local;
            let v_end = line_start_ix + v_end_local;
            if hard_len == 0 {
                if range.start <= line_start_ix && line_start_ix < range.end {
                    rects.push(Bounds::new(line_origin, size(px(6.), line_height)));
                }
            } else {
                let ov_start = range.start.max(v_start);
                let ov_end = range.end.min(v_end);
                if ov_start < ov_end {
                    let x1 = if ov_start == v_start {
                        Pixels::ZERO
                    } else {
                        wrapped
                            .unwrapped_layout
                            .x_for_index(ov_start - line_start_ix)
                            - v_start_x
                    };
                    let x2 = if ov_end == v_end {
                        v_end_x - v_start_x
                    } else {
                        wrapped
                            .unwrapped_layout
                            .x_for_index(ov_end - line_start_ix)
                            - v_start_x
                    };
                    let left = line_origin.x + x1.min(x2);
                    let width = (x2 - x1).abs();
                    if width > px(0.) {
                        rects.push(Bounds::new(
                            point(left, line_origin.y),
                            size(width, line_height),
                        ));
                    }
                }
            }
            line_origin.y += line_height;
        }
        line_start_ix = hard_end_ix + 1;
    }
    rects
}

fn clamp_offset(seg: &VisibleSeg, index: usize) -> usize {
    seg.text.floor_char_boundary(index.min(seg.len))
}

fn horizontal_distance(bounds: Bounds<Pixels>, x: Pixels) -> Pixels {
    if x < bounds.left() {
        bounds.left() - x
    } else if x > bounds.right() {
        x - bounds.right()
    } else {
        px(0.)
    }
}

/// 根据鼠标位置在当前可见片段中命中最近的文本端点（包含空白间隙和表格横带）。
pub(super) fn hit_test(
    registry: &[VisibleSeg],
    pos: Point<Pixels>,
    anchor: Option<ChatPoint>,
) -> Option<ChatPoint> {
    if registry.is_empty() {
        return None;
    }
    if let Some(seg) = registry.iter().find(|seg| seg.bounds.contains(&pos)) {
        let (Ok(ix) | Err(ix)) = seg.index_for_position(pos);
        return Some(ChatPoint {
            seg: seg.id,
            offset: clamp_offset(seg, ix),
        });
    }
    if let Some(seg) = registry
        .iter()
        .filter(|seg| pos.y >= seg.bounds.top() && pos.y <= seg.bounds.bottom())
        .min_by(|a, b| {
            horizontal_distance(a.bounds, pos.x)
                .partial_cmp(&horizontal_distance(b.bounds, pos.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    {
        let (Ok(ix) | Err(ix)) = seg.index_for_position(pos);
        return Some(ChatPoint {
            seg: seg.id,
            offset: clamp_offset(seg, ix),
        });
    }

    let first = &registry[0];
    let last = &registry[registry.len() - 1];
    if pos.y < first.bounds.top() {
        return Some(ChatPoint {
            seg: first.id,
            offset: 0,
        });
    }
    if pos.y > last.bounds.bottom() {
        return Some(ChatPoint {
            seg: last.id,
            offset: last.len,
        });
    }

    let prev = registry
        .iter()
        .rev()
        .find(|seg| seg.bounds.bottom() < pos.y);
    let next = registry.iter().find(|seg| seg.bounds.top() > pos.y);
    match (prev, next) {
        (Some(prev), Some(next)) => {
            if anchor.is_some_and(|a| a.seg >= next.id) {
                Some(ChatPoint {
                    seg: next.id,
                    offset: 0,
                })
            } else {
                Some(ChatPoint {
                    seg: prev.id,
                    offset: prev.len,
                })
            }
        }
        (Some(prev), None) => Some(ChatPoint {
            seg: prev.id,
            offset: prev.len,
        }),
        (None, Some(next)) => Some(ChatPoint {
            seg: next.id,
            offset: 0,
        }),
        (None, None) => None,
    }
}

/// 双击选词：按 Unicode 词边界切分，空格也会单独成段；末尾边界向左退一格取词。
pub(super) fn word_range(text: &str, offset: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let at = text.floor_char_boundary(offset.min(text.len()));
    let probe = if at == text.len() {
        text.floor_char_boundary(at.saturating_sub(1))
    } else {
        at
    };
    for (start, word) in text.split_word_bound_indices() {
        let end = start + word.len();
        if start <= probe && probe < end {
            return start..end;
        }
    }
    at..at
}

/// 从底层 `Snapshot` 抽取选中的纯文本；即使部分内容滚出可视区也不会丢失。
pub(super) fn extract_selected_text(
    view: &View,
    picture_word: &str,
    density: ProcessDensity,
) -> Option<String> {
    let sel = view.selection.as_ref().filter(|s| s.is_active())?;
    let snapshot = view.snapshot.as_ref()?;
    let (start, end) = sel.ordered();
    if snapshot.rows.is_empty() || start.seg.row >= snapshot.rows.len() {
        return None;
    }
    let last_row = end.seg.row.min(snapshot.rows.len() - 1);
    let mut lines: Vec<String> = Vec::new();

    for row_ix in start.seg.row..=last_row {
        let Some(row) = snapshot.rows.get(row_ix) else {
            continue;
        };
        match &row.shape {
            Shape::One(at) => {
                if let Some(item) = snapshot.item(*at) {
                    collect_item(row_ix, item, view, picture_word, density, sel, &mut lines);
                }
            }
            Shape::Steps(_) => {}
            Shape::Turn { process, reply } => {
                for part in timeline::parts(&snapshot.items, process.clone()) {
                    match part {
                        timeline::Part::Inserted(at) => {
                            if let Some(item) = snapshot.item(at) {
                                collect_item(
                                    row_ix,
                                    item,
                                    view,
                                    picture_word,
                                    density,
                                    sel,
                                    &mut lines,
                                );
                            }
                        }
                        timeline::Part::Process(seg) => {
                            let seg_key =
                                timeline::segment_key(&snapshot.items, &seg, process.end, row.key);
                            let open = view.folded(
                                Fold::Turn,
                                seg_key,
                                density == ProcessDensity::Detailed,
                            );
                            if open {
                                for sub in timeline::split(&snapshot.items, seg) {
                                    if let Shape::One(at) = sub.shape
                                        && let Some(item) = snapshot.item(at)
                                    {
                                        collect_item(
                                            row_ix,
                                            item,
                                            view,
                                            picture_word,
                                            density,
                                            sel,
                                            &mut lines,
                                        );
                                    }
                                }
                            } else {
                                for item in snapshot.items.get(seg).into_iter().flatten() {
                                    if timeline::notable(item)
                                        && (density != ProcessDensity::Concise
                                            || !matches!(item.body, Body::Mark(Tone::Notice, _)))
                                    {
                                        collect_item(
                                            row_ix,
                                            item,
                                            view,
                                            picture_word,
                                            density,
                                            sel,
                                            &mut lines,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(answer) = snapshot.item(*reply) {
                    collect_item(
                        row_ix,
                        answer,
                        view,
                        picture_word,
                        density,
                        sel,
                        &mut lines,
                    );
                }
            }
        }
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn push_plain_slice(
    row: usize,
    item: u64,
    block: usize,
    text: &str,
    sel: &ChatSelection,
    out: &mut Vec<String>,
) {
    let seg = SegId::new(row, item, block, 0, 0);
    if let Some(range) = sel.range_for(seg, text.len()) {
        let lo = text.floor_char_boundary(range.start);
        let hi = text.ceil_char_boundary(range.end);
        if lo < hi {
            out.push(text[lo..hi].to_owned());
        }
    }
}

fn collect_item(
    row_ix: usize,
    item: &Item,
    view: &View,
    picture_word: &str,
    density: ProcessDensity,
    sel: &ChatSelection,
    out: &mut Vec<String>,
) {
    match &item.body {
        Body::Prompt { .. } => {
            let (shown, _, _, _, empty) = prompt_parts(view, item, picture_word);
            if !empty && !shown.is_empty() {
                push_plain_slice(row_ix, item.id, 0, &shown, sel, out);
            }
        }
        Body::Reply { blocks, .. } => {
            let resolved = view.resolved_blocks(item.id, blocks);
            markdown::extract_blocks_selection(view, row_ix, item.id, &resolved, sel, out);
        }
        Body::Thought { text: body, .. } => {
            let open = density.shows_thinking()
                && !body.is_empty()
                && view.folded(Fold::Thought, item.id, density == ProcessDensity::Detailed);
            if open {
                push_plain_slice(row_ix, item.id, 0, body, sel, out);
            }
        }
        Body::Step(_) => {}
        Body::Command { text: body, output } => {
            if !body.is_empty() {
                push_plain_slice(row_ix, item.id, 0, body, sel, out);
            }
            if !output.is_empty() {
                push_plain_slice(row_ix, item.id, 1, output, sel, out);
            }
        }
        Body::Mark(tone, body) => {
            if !matches!(tone, Tone::Compact | Tone::Stopped) && !body.is_empty() {
                push_plain_slice(row_ix, item.id, 0, body, sel, out);
            }
        }
    }
}

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chat_selection_down(
        &mut self,
        id: u64,
        seg: SegId,
        offset: usize,
        click_count: usize,
        shift: bool,
        pos: Point<Pixels>,
        link: Option<(Range<usize>, LinkTarget)>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.focus_tab(id, cx);
        self.preedit.clear();
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let caret = view.composer.buffer.caret;
        view.composer.buffer.jump(caret, false);

        let offset = text.floor_char_boundary(offset.min(text.len()));
        let point = ChatPoint { seg, offset };
        if click_count >= 3 {
            view.selection = Some(ChatSelection {
                anchor: ChatPoint { seg, offset: 0 },
                anchor_end: Some(text.len()),
                head: ChatPoint {
                    seg,
                    offset: text.len(),
                },
                press_pos: pos,
                dragging: true,
                active: !text.is_empty(),
                mode: SelectMode::Block,
                pending_link: None,
            });
        } else if click_count == 2 {
            let wr = word_range(text, offset);
            view.selection = Some(ChatSelection {
                anchor: ChatPoint {
                    seg,
                    offset: wr.start,
                },
                anchor_end: Some(wr.end),
                head: ChatPoint {
                    seg,
                    offset: wr.end,
                },
                press_pos: pos,
                dragging: true,
                active: wr.start < wr.end,
                mode: SelectMode::Word,
                pending_link: None,
            });
        } else if shift {
            if let Some(prev) = view.selection.as_mut() {
                prev.head = point;
                prev.press_pos = pos;
                prev.dragging = true;
                prev.active = true;
                prev.mode = SelectMode::Char;
                prev.pending_link = None;
            } else {
                view.selection = Some(ChatSelection {
                    anchor: point,
                    anchor_end: None,
                    head: point,
                    press_pos: pos,
                    dragging: true,
                    active: false,
                    mode: SelectMode::Char,
                    pending_link: link.map(|(range, target)| (seg, range, target)),
                });
            }
        } else {
            view.selection = Some(ChatSelection {
                anchor: point,
                anchor_end: None,
                head: point,
                press_pos: pos,
                dragging: true,
                active: false,
                mode: SelectMode::Char,
                pending_link: link.map(|(range, target)| (seg, range, target)),
            });
        }
        cx.notify();
    }

    pub(crate) fn chat_selection_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(id) = self
            .tabs
            .iter()
            .find_map(|tab| {
                tab.chat
                    .view
                    .as_deref()
                    .is_some_and(|v| v.selection.as_ref().is_some_and(|s| s.dragging))
                    .then_some(tab.id)
            })
        else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_chat_selection_tab(id, None, cx);
            return;
        }
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let registry = view.selection_registry.snapshot();
        let vp = view.list.viewport_bounds();
        let Some(sel) = view.selection.as_mut() else {
            return;
        };
        if !sel.active {
            let moved = (f32::from(e.position.x) - f32::from(sel.press_pos.x)).abs()
                >= DRAG_THRESHOLD
                || (f32::from(e.position.y) - f32::from(sel.press_pos.y)).abs() >= DRAG_THRESHOLD;
            if !moved {
                return;
            }
            sel.active = true;
            sel.pending_link = None;
        }
        let mut changed = false;
        if let Some(hit) = hit_test(&registry, e.position, Some(sel.anchor)) {
            let next_head = match sel.mode {
                SelectMode::Char => hit,
                SelectMode::Word => {
                    if let Some(seg) = registry.iter().find(|s| s.id == hit.seg) {
                        let wr = word_range(&seg.text, hit.offset);
                        ChatPoint {
                            seg: hit.seg,
                            offset: if hit < sel.anchor { wr.start } else { wr.end },
                        }
                    } else {
                        hit
                    }
                }
                SelectMode::Block => {
                    if let Some(seg) = registry.iter().find(|s| s.id == hit.seg) {
                        ChatPoint {
                            seg: hit.seg,
                            offset: if hit < sel.anchor { 0 } else { seg.len },
                        }
                    } else {
                        hit
                    }
                }
            };
            if sel.head != next_head {
                sel.head = next_head;
                changed = true;
            }
        }
        if vp.size.height > px(0.) {
            if e.position.y < vp.top() + px(AUTOSCROLL_EDGE) {
                view.list.pause_following_tail();
                view.list.scroll_by(px(-AUTOSCROLL_STEP));
                changed = true;
            } else if e.position.y > vp.bottom() - px(AUTOSCROLL_EDGE) {
                view.list.pause_following_tail();
                view.list.scroll_by(px(AUTOSCROLL_STEP));
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn finish_chat_selection(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(id) = self
            .tabs
            .iter()
            .find_map(|tab| {
                tab.chat
                    .view
                    .as_deref()
                    .is_some_and(|v| v.selection.as_ref().is_some_and(|s| s.dragging))
                    .then_some(tab.id)
            })
        else {
            return;
        };
        self.finish_chat_selection_tab(id, Some(e.position), cx);
    }

    fn finish_chat_selection_tab(
        &mut self,
        id: u64,
        up_pos: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let registry = view.selection_registry.clone();
        let link_to_open = if let Some(sel) = view.selection.as_mut() {
            sel.dragging = false;
            if !sel.active {
                let pending = sel.pending_link.take();
                view.selection = None;
                pending.and_then(|(seg_id, range, target)| {
                    let pos = up_pos?;
                    let seg = registry.find(seg_id)?;
                    let ix = seg.index_for_position(pos).ok()?;
                    range.contains(&ix).then_some(target)
                })
            } else {
                sel.pending_link = None;
                None
            }
        } else {
            None
        };
        if let Some(target) = link_to_open {
            self.open_chat_link(id, target, cx);
        }
        cx.notify();
    }

    pub(super) fn chat_clear_selection(&mut self, id: u64) -> bool {
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        view.selection.take().is_some()
    }

    pub(super) fn chat_copy_selection(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let density = self.chat_options().density;
        let picture_word = self.picture_word();
        let selected = self
            .chat(id)
            .and_then(|view| extract_selected_text(view, picture_word, density));
        let Some(text) = selected else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show(self.t("已复制选区", "Selection copied"), cx);
        true
    }

    fn open_chat_link(&mut self, id: u64, target: LinkTarget, cx: &mut Context<Self>) {
        match target {
            LinkTarget::External(url) => cx.open_url(&url),
            LinkTarget::File { raw, line, .. } => {
                let tab = self.tab(id);
                let session = tab.and_then(|t| t.session());
                let cwd = session
                    .map(|s| s.cwd.clone())
                    .or_else(|| self.project_dir().map(Path::to_owned));
                let wsl = session.and_then(|s| s.wsl.as_ref());
                let mut targets: Vec<(PathBuf, Option<usize>)> = Vec::new();
                if markdown::is_windows_drive_path(&raw) {
                    targets.push((PathBuf::from(&raw), line));
                } else if raw.starts_with('/') {
                    if let Some(place) = wsl
                        && let Some(host) = place.host_path(&raw)
                    {
                        targets.push((host, line));
                    }
                    targets.push((PathBuf::from(&raw), line));
                } else {
                    if let Some(cwd) = &cwd {
                        targets.push((cwd.join(&raw), line));
                    }
                    if let Some(proj) = self.project_dir()
                        && cwd.as_deref() != Some(proj)
                    {
                        targets.push((proj.join(&raw), line));
                    }
                }
                if !targets.is_empty() {
                    self.open_terminal_path(id, targets, cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
