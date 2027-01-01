use super::*;

// ============================================================================
// Diff / Patch 整行着底色与语义高亮
// ============================================================================

fn is_diff_lang(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("diff") || lang.eq_ignore_ascii_case("patch")
}

#[derive(Clone)]
struct DiffLineTint {
    row_rect: Bounds<Pixels>,
    bg: gpui::Rgba,
    bar: Option<gpui::Rgba>,
}

pub(super) fn diff_highlights_and_tints(
    code: &str,
    p: Theme,
) -> (
    Vec<(Range<usize>, HighlightStyle)>,
    Vec<Option<(gpui::Rgba, Option<gpui::Rgba>)>>,
) {
    let light = p.light_surface();
    let add_bg = rgba((p.green << 8) | if light { 0x24 } else { 0x2c });
    let add_bar = rgba((p.green << 8) | 0xcc);
    let add_ink = crate::settings::mix(p.text, p.green, if light { 80 } else { 68 });

    let del_bg = rgba((p.red << 8) | if light { 0x20 } else { 0x28 });
    let del_bar = rgba((p.red << 8) | 0xcc);
    let del_ink = crate::settings::mix(p.text, p.red, if light { 80 } else { 68 });

    let hunk_bg = rgba((p.blue << 8) | if light { 0x18 } else { 0x24 });
    let header_bg = rgba((p.text << 8) | if light { 0x0a } else { 0x10 });

    let mut marks = Vec::new();
    let mut tints = Vec::new();
    let mut offset = 0usize;

    for raw_line in code.split('\n') {
        let len = raw_line.len();
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let range = offset..(offset + line.len());

        if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff --git") {
            tints.push(Some((header_bg, None)));
            if range.start < range.end {
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(p.sub).into()),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                ));
            }
        } else if line.starts_with("index ")
            || line.starts_with("new file")
            || line.starts_with("deleted file")
            || line.starts_with("rename ")
            || line.starts_with("similarity ")
        {
            tints.push(None);
            if range.start < range.end {
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(p.muted).into()),
                        ..Default::default()
                    },
                ));
            }
        } else if line.starts_with("@@") {
            tints.push(Some((hunk_bg, None)));
            if range.start < range.end {
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(p.blue).into()),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                ));
            }
        } else if line.starts_with('+') {
            tints.push(Some((add_bg, Some(add_bar))));
            if range.start < range.end {
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(add_ink).into()),
                        ..Default::default()
                    },
                ));
            }
        } else if line.starts_with('-') {
            tints.push(Some((del_bg, Some(del_bar))));
            if range.start < range.end {
                marks.push((
                    range,
                    HighlightStyle {
                        color: Some(rgb(del_ink).into()),
                        ..Default::default()
                    },
                ));
            }
        } else {
            tints.push(None);
        }

        offset += len + 1;
    }

    (marks, tints)
}

// ============================================================================
// RichTextElement 绘制与交互
// ============================================================================

pub(super) fn inline_code_color(p: Theme) -> u32 {
    if p.light_surface() {
        crate::settings::mix(p.text, p.blue, 32)
    } else {
        crate::settings::mix(p.text, p.blue, 22)
    }
}

fn inline_code_bg(p: Theme) -> u32 {
    if p.light_surface() {
        crate::settings::mix(p.bg, p.blue, 8)
    } else {
        crate::settings::mix(p.bg, p.text, 8)
    }
}

fn inline_code_border(p: Theme) -> gpui::Rgba {
    rgba((p.line << 8) | if p.light_surface() { 0x48 } else { 0x38 })
}

fn selection_bg(p: Theme) -> gpui::Rgba {
    rgba((p.blue << 8) | if p.light_surface() { 0x36 } else { 0x52 })
}

#[derive(Default)]
struct LinkTooltipState {
    active: Rc<RefCell<Option<LinkActiveTooltip>>>,
    hovered: Rc<Cell<Option<usize>>>,
}

enum LinkActiveTooltip {
    Waiting {
        _task: gpui::Task<()>,
    },
    Visible {
        tooltip: AnyTooltip,
        range: Range<usize>,
    },
}

struct RichTextPrepaint {
    hitbox: Hitbox,
    diff_tints: Vec<DiffLineTint>,
    pill_rects: Vec<Bounds<Pixels>>,
    kbd_rects: Vec<Bounds<Pixels>>,
    sel_rects: Vec<Bounds<Pixels>>,
    icons: Vec<AnyElement>,
    tooltip_state: Option<LinkTooltipState>,
}

/// 具备选区绘制、行内代码/按键胶囊底框、Diff 整行背景、文件图标预排与链接点击/悬停提示的文本元素。
struct RichTextElement {
    id: ElementId,
    tab_id: u64,
    seg: SegId,
    styled: StyledText,
    raw_text: SharedString,
    code_pills: Vec<Range<usize>>,
    kbd_pills: Vec<Range<usize>>,
    line_tints: Vec<Option<(gpui::Rgba, Option<gpui::Rgba>)>>,
    links: Vec<LinkSpan>,
    sel_range: Option<Range<usize>>,
    dragging: bool,
    registry: VisibleRegistry,
    ui: Entity<Workspace>,
    p: Theme,
}

impl RichTextElement {
    fn link_at(&self, layout: &TextLayout, pos: Point<Pixels>) -> Option<(usize, &LinkSpan)> {
        if self.links.is_empty() {
            return None;
        }
        let ix = layout.index_for_position(pos).ok()?;
        self.links
            .iter()
            .enumerate()
            .find(|(_, link)| link.range.contains(&ix))
    }
}

impl Element for RichTextElement {
    type RequestLayoutState = ();
    type PrepaintState = RichTextPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
        let layout = self.styled.layout().clone();
        self.registry.register(VisibleSeg {
            id: self.seg,
            geometry: SegGeometry::Text(layout.clone()),
            bounds,
            len: self.raw_text.len(),
            text: self.raw_text.clone(),
        });

        let mut diff_tints = Vec::new();
        if !self.line_tints.is_empty() {
            let lh = layout.line_height();
            let mut line_y = bounds.origin.y;
            for (line_ix, wrapped) in layout.line_layouts().into_iter().enumerate() {
                let rows = (wrapped.wrap_boundaries().len() + 1) as f32;
                let row_h = lh * rows;
                if let Some(Some((bg, bar))) = self.line_tints.get(line_ix) {
                    diff_tints.push(DiffLineTint {
                        row_rect: Bounds::new(
                            point(bounds.left() - px(12.), line_y),
                            size(bounds.size.width + px(24.), row_h),
                        ),
                        bg: *bg,
                        bar: *bar,
                    });
                }
                line_y += row_h;
            }
        }

        let mut pill_rects = Vec::new();
        for pill in &self.code_pills {
            pill_rects.extend(range_rects(&layout, bounds, pill.clone()));
        }
        let mut kbd_rects = Vec::new();
        for pill in &self.kbd_pills {
            kbd_rects.extend(range_rects(&layout, bounds, pill.clone()));
        }
        let sel_rects = self
            .sel_range
            .as_ref()
            .map(|r| range_rects(&layout, bounds, r.clone()))
            .unwrap_or_default();

        let mut icons = Vec::new();
        for link in &self.links {
            let Some(prefix) = &link.icon_prefix else {
                continue;
            };
            let LinkTarget::File {
                raw,
                icon_name,
                is_dir,
                ..
            } = &link.target
            else {
                continue;
            };
            let rects = range_rects(&layout, bounds, prefix.clone());
            if let Some(rect) = rects.first() {
                let icon_size = (f32::from(rect.size.width) - 3.0).clamp(10.0, 20.0);
                let mut icon_el = if *is_dir || raw.ends_with(['/', '\\']) {
                    crate::artwork::folder(icon_name, false, icon_size).into_any_element()
                } else {
                    crate::artwork::file(icon_name, icon_size).into_any_element()
                };
                let origin = point(
                    rect.origin.x,
                    rect.origin.y + (rect.size.height - px(icon_size)) / 2.,
                );
                let room = gpui::size(px(icon_size).into(), px(icon_size).into());
                icon_el.prepaint_as_root(origin, room, window, cx);
                icons.push(icon_el);
            }
        }

        let tooltip_state = if self.links.is_empty() {
            None
        } else {
            window.with_optional_element_state::<LinkTooltipState, _>(global_id, |prev, window| {
                let state = prev.flatten().unwrap_or_default();
                let mouse = window.mouse_position();
                let still_visible = match state.active.borrow().as_ref() {
                    Some(LinkActiveTooltip::Visible { tooltip, range })
                        if bounds.contains(&mouse)
                            && layout
                                .index_for_position(mouse)
                                .is_ok_and(|ix| range.contains(&ix)) =>
                    {
                        Some(tooltip.clone())
                    }
                    _ => None,
                };
                if let Some(tooltip) = still_visible {
                    window.set_tooltip(tooltip);
                } else if matches!(
                    state.active.borrow().as_ref(),
                    Some(LinkActiveTooltip::Visible { .. })
                ) {
                    *state.active.borrow_mut() = None;
                }
                let ret = LinkTooltipState {
                    active: state.active.clone(),
                    hovered: state.hovered.clone(),
                };
                (Some(ret), Some(state))
            })
        };

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        RichTextPrepaint {
            hitbox,
            diff_tints,
            pill_rects,
            kbd_rects,
            sel_rects,
            icons,
            tooltip_state,
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for tint in &prepaint.diff_tints {
            window.paint_quad(fill(tint.row_rect, tint.bg));
            if let Some(bar_col) = tint.bar {
                window.paint_quad(fill(
                    Bounds::new(
                        tint.row_rect.origin,
                        size(px(2.5), tint.row_rect.size.height),
                    ),
                    bar_col,
                ));
            }
        }

        let pill_bg = rgb(inline_code_bg(self.p));
        let pill_border = inline_code_border(self.p);
        for rect in &prepaint.pill_rects {
            let inset = Bounds::new(
                point(rect.origin.x + px(0.5), rect.origin.y + px(2.)),
                size(
                    (rect.size.width - px(1.)).max(px(0.)),
                    (rect.size.height - px(4.)).max(px(0.)),
                ),
            );
            window.paint_quad(
                fill(inset, pill_bg)
                    .corner_radii(px(4.5))
                    .border_widths(px(1.))
                    .border_color(pill_border),
            );
        }

        if !prepaint.kbd_rects.is_empty() {
            let light = self.p.light_surface();
            let kbd_bg = rgb(crate::settings::mix(
                self.p.bg,
                self.p.text,
                if light { 5 } else { 10 },
            ));
            let kbd_border = rgb(crate::settings::mix(
                self.p.bg,
                self.p.text,
                if light { 28 } else { 30 },
            ));
            let kbd_widths = Edges {
                top: px(1.),
                right: px(1.),
                bottom: px(2.),
                left: px(1.),
            };
            for rect in &prepaint.kbd_rects {
                let inset = Bounds::new(
                    point(rect.origin.x + px(0.5), rect.origin.y + px(1.5)),
                    size(
                        (rect.size.width - px(1.)).max(px(0.)),
                        (rect.size.height - px(3.)).max(px(0.)),
                    ),
                );
                window.paint_quad(
                    fill(inset, kbd_bg)
                        .corner_radii(px(4.))
                        .border_widths(kbd_widths)
                        .border_color(kbd_border),
                );
            }
        }

        let sel_bg = selection_bg(self.p);
        for rect in &prepaint.sel_rects {
            window.paint_quad(fill(*rect, sel_bg));
        }

        let layout = self.styled.layout().clone();
        let _ = layout.paint_foreground(window, cx);

        for icon_el in &mut prepaint.icons {
            icon_el.paint(window, cx);
        }

        let mouse = window.mouse_position();
        if prepaint.hitbox.is_hovered(window) {
            let over_link = !self.dragging && self.link_at(&layout, mouse).is_some();
            window.set_cursor_style(
                if over_link {
                    CursorStyle::PointingHand
                } else {
                    CursorStyle::IBeam
                },
                &prepaint.hitbox,
            );
        }

        if let Some(tooltip_state) = &prepaint.tooltip_state {
            let hitbox = prepaint.hitbox.clone();
            let layout_move = layout.clone();
            let links_move = self.links.clone();
            let active = tooltip_state.active.clone();
            let hovered = tooltip_state.hovered.clone();
            let p = self.p;
            let dragging = self.dragging;
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let hit = (hitbox.is_hovered(window) && !dragging)
                    .then(|| {
                        layout_move
                            .index_for_position(event.position)
                            .ok()
                            .and_then(|ix| {
                                links_move
                                    .iter()
                                    .enumerate()
                                    .find(|(_, l)| l.range.contains(&ix))
                            })
                    })
                    .flatten();
                if let Some((link_ix, link)) = hit {
                    if hovered.get() != Some(link_ix) {
                        hovered.set(Some(link_ix));
                        let range = link.range.clone();
                        let tip_label = link.target.tip_text();
                        let weak_active = Rc::downgrade(&active);
                        let layout_check = layout_move.clone();
                        let range_check = range.clone();
                        let task = window.spawn(cx, async move |cx| {
                            cx.background_executor().timer(TOOLTIP_DELAY).await;
                            let Some(active) = weak_active.upgrade() else {
                                return;
                            };
                            let _ = cx.update(|window, cx| {
                                let pos = window.mouse_position();
                                if !bounds.contains(&pos)
                                    || !layout_check
                                        .index_for_position(pos)
                                        .is_ok_and(|ix| range_check.contains(&ix))
                                {
                                    *active.borrow_mut() = None;
                                    return;
                                }
                                let view = (p.tip(tip_label))(window, cx);
                                let check_layout = layout_check.clone();
                                let check_range = range_check.clone();
                                *active.borrow_mut() = Some(LinkActiveTooltip::Visible {
                                    tooltip: AnyTooltip {
                                        view,
                                        mouse_position: pos,
                                        check_visible_and_update: Rc::new(move |_, window, _| {
                                            let pos = window.mouse_position();
                                            bounds.contains(&pos)
                                                && check_layout
                                                    .index_for_position(pos)
                                                    .is_ok_and(|ix| check_range.contains(&ix))
                                        }),
                                    },
                                    range: range_check,
                                });
                                window.refresh();
                            });
                        });
                        *active.borrow_mut() = Some(LinkActiveTooltip::Waiting { _task: task });
                    }
                } else if hovered.take().is_some() || active.borrow().is_some() {
                    *active.borrow_mut() = None;
                    window.refresh();
                }
            });
        }

        let hitbox = prepaint.hitbox.clone();
        let links = self.links.clone();
        let ui = self.ui.clone();
        let raw_text = self.raw_text.clone();
        let tab_id = self.tab_id;
        let seg = self.seg;
        let tooltip_active = prepaint.tooltip_state.as_ref().map(|s| s.active.clone());
        let tooltip_hovered = prepaint.tooltip_state.as_ref().map(|s| s.hovered.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox.is_hovered(window)
            {
                return;
            }
            if let Some(h) = &tooltip_hovered {
                h.take();
            }
            if let Some(a) = &tooltip_active
                && a.borrow().is_some()
            {
                *a.borrow_mut() = None;
            }
            cx.stop_propagation();
            let (Ok(ix) | Err(ix)) = layout.index_for_position(event.position);
            let link = layout
                .index_for_position(event.position)
                .ok()
                .and_then(|ok| {
                    links
                        .iter()
                        .find(|l| l.range.contains(&ok))
                        .map(|l| (l.range.clone(), l.target.clone()))
                });
            ui.update(cx, |ui, cx| {
                ui.chat_selection_down(
                    tab_id,
                    seg,
                    ix,
                    event.click_count,
                    event.modifiers.shift,
                    event.position,
                    link,
                    &raw_text,
                    window,
                    cx,
                );
            });
        });
    }
}

fn seg_element_id(tab_id: u64, seg: SegId) -> ElementId {
    ElementId::Name(
        format!(
            "chat-seg-{tab_id}-{}-{}-{}-{}-{}",
            seg.row, seg.item, seg.block, seg.cell, seg.sub
        )
        .into(),
    )
}

#[allow(clippy::too_many_arguments)]
fn make_rich_element(
    tab_id: u64,
    view: &View,
    seg: SegId,
    rich: &RichText,
    base_bold: bool,
    mono: &str,
    p: Theme,
    cx: &Context<Workspace>,
) -> RichTextElement {
    let highlights = rich.build_highlights(base_bold, p);
    let mut fonts: Vec<_> = rich
        .code_runs
        .iter()
        .map(|r| (r.clone(), SharedString::from(mono.to_owned())))
        .chain(rich.links.iter().filter_map(|l| {
            l.icon_prefix
                .as_ref()
                .filter(|r| r.start < r.end)
                .map(|r| (r.clone(), SharedString::from(mono.to_owned())))
        }))
        .collect();
    fonts.sort_by_key(|(r, _)| (r.start, r.end));
    let mut styled = StyledText::new(rich.display.clone()).with_highlights(highlights);
    if !fonts.is_empty() {
        styled = styled.with_font_family_overrides(fonts);
    }
    let sel_range = view
        .selection
        .as_ref()
        .and_then(|s| s.range_for(seg, rich.display.len()));
    let dragging = view
        .selection
        .as_ref()
        .is_some_and(|s| s.dragging && s.active);
    RichTextElement {
        id: seg_element_id(tab_id, seg),
        tab_id,
        seg,
        styled,
        raw_text: rich.display.clone().into(),
        code_pills: rich.code_pills.clone(),
        kbd_pills: rich.kbd_pills.clone(),
        line_tints: Vec::new(),
        links: rich.links.clone(),
        sel_range,
        dragging,
        registry: view.selection_registry.clone(),
        ui: cx.entity(),
        p,
    }
}

/// 将普通只读文本（用户提问、思考、命令输出、提示卡片）接入对话划选系统。
#[allow(clippy::too_many_arguments)]
pub(in crate::conversation) fn plain_selectable(
    tab_id: u64,
    view: &View,
    row_ix: usize,
    item_id: u64,
    block_ix: usize,
    text: String,
    p: Theme,
    cx: &Context<Workspace>,
) -> AnyElement {
    let seg = SegId::new(row_ix, item_id, block_ix, 0, 0);
    let sel_range = view
        .selection
        .as_ref()
        .and_then(|s| s.range_for(seg, text.len()));
    let dragging = view
        .selection
        .as_ref()
        .is_some_and(|s| s.dragging && s.active);
    RichTextElement {
        id: seg_element_id(tab_id, seg),
        tab_id,
        seg,
        styled: StyledText::new(text.clone()),
        raw_text: text.into(),
        code_pills: Vec::new(),
        kbd_pills: Vec::new(),
        line_tints: Vec::new(),
        links: Vec::new(),
        sel_range,
        dragging,
        registry: view.selection_registry.clone(),
        ui: cx.entity(),
        p,
    }
    .into_any_element()
}

fn block_top_margin(prev: Option<&Block>, current: &Block) -> f32 {
    let Some(prev) = prev else {
        return 0.;
    };
    match &current.kind {
        BlockKind::Heading(1 | 2) => 16.,
        BlockKind::Heading(_) => 12.,
        _ if current.marker.is_some() => {
            if prev.marker.is_some() {
                4.
            } else {
                7.
            }
        }
        _ if matches!(prev.kind, BlockKind::Heading(_)) => 5.,
        _ if prev.marker.is_some() => 10.,
        _ => 10.,
    }
}

fn heading_style(level: u8) -> (f32, f32) {
    match level {
        1 => (18.5, 26.),
        2 => (16., 23.),
        3 => (14.8, 22.),
        4 => (14., 21.),
        _ => (13.5, 20.),
    }
}

pub(super) fn table_widths(rows: &[Block], scale: f32) -> Vec<f32> {
    let body = BODY_SIZE * scale;
    let min_w = (84. * scale).round();
    let max_w = (380. * scale).round();
    let columns = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    (0..columns)
        .map(|column| {
            let chars = rows
                .iter()
                .filter_map(|row| row.cells.get(column))
                .map(|cell| {
                    cell.display
                        .lines()
                        .map(UnicodeWidthStr::width)
                        .max()
                        .unwrap_or(0)
                })
                .max()
                .unwrap_or(0);
            (chars as f32 * body * 0.62 + 24.).clamp(min_w, max_w)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn render_rich_flow(
    tab_id: u64,
    view: &View,
    row_ix: usize,
    item_id: u64,
    block_ix: usize,
    cell_ix: usize,
    rich: &RichText,
    base_bold: bool,
    size: f32,
    scale: f32,
    mono: &str,
    p: Theme,
    cx: &Context<Workspace>,
) -> AnyElement {
    if !rich.has_flow_widgets() {
        return div()
            .w_full()
            .min_w_0()
            .child(make_rich_element(
                tab_id,
                view,
                SegId::new(row_ix, item_id, block_ix, cell_ix, 0),
                rich,
                base_bold,
                mono,
                p,
                cx,
            ))
            .into_any_element();
    }
    let mut lines: Vec<Vec<AnyElement>> = vec![Vec::new()];
    let script_size = (size * 0.74).max(10.);
    let script_lh = (script_size * 1.15).max(12.);
    for (sub_ix, piece) in rich.pieces().into_iter().enumerate() {
        match piece {
            RichPiece::Text(part) => {
                let seg = SegId::new(row_ix, item_id, block_ix, cell_ix, sub_ix);
                lines.last_mut().unwrap().push(
                    div()
                        .flex_none()
                        .max_w_full()
                        .child(make_rich_element(
                            tab_id, view, seg, &part, base_bold, mono, p, cx,
                        ))
                        .into_any_element(),
                );
            }
            RichPiece::Formula(source) => {
                let px_size = (size * scale).round().clamp(8., 72.) as u8;
                lines.last_mut().unwrap().push(
                    math::element(source, false, px_size, p.text)
                        .flex_none()
                        .into_any_element(),
                );
            }
            RichPiece::Script { text: s_txt, sup } => {
                lines.last_mut().unwrap().push(
                    div()
                        .flex_none()
                        .text_size(gpui::rems(script_size / 16.))
                        .line_height(gpui::rems(script_lh / 16.))
                        .text_color(rgb(p.sub))
                        .when(sup, |d| d.pb(px(5.)))
                        .when(!sup, |d| d.pt(px(5.)))
                        .child(s_txt)
                        .into_any_element(),
                );
            }
            RichPiece::Break => {
                lines.push(Vec::new());
            }
        }
    }
    if lines.len() == 1 {
        return row()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .children(lines.into_iter().next().unwrap())
            .into_any_element();
    }
    let line_h = (size * 1.55).max(20.);
    col()
        .w_full()
        .min_w_0()
        .children(lines.into_iter().map(|items| {
            row()
                .w_full()
                .min_w_0()
                .min_h(gpui::rems(line_h / 16.))
                .flex_wrap()
                .items_center()
                .children(items)
        }))
        .into_any_element()
}

fn wrap_quotes_and_list(mut content: Div, block: &Block, p: Theme) -> Div {
    let quote_line = crate::settings::mix(p.bg, p.text, 22);
    for _ in 0..block.quote.min(8) {
        content = div()
            .w_full()
            .min_w_0()
            .border_l_2()
            .border_color(rgb(quote_line))
            .pl(px(12.))
            .text_color(rgb(p.sub))
            .child(content);
    }
    if let Some(marker) = &block.marker {
        let marker_el = match marker {
            ListMarker::Bullet(depth) => {
                let glyph = match depth {
                    1 => "•",
                    2 => "◦",
                    _ => "▪",
                };
                row()
                    .flex_none()
                    .w(gpui::rems(14. / 16.))
                    .justify_center()
                    .mr(px(4.))
                    .text_color(rgb(p.muted))
                    .child(glyph)
            }
            ListMarker::Ordered(s) => {
                let width = (s.chars().count().max(2) as f32 * 7.8 + 6.).clamp(20., 44.);
                div()
                    .flex_none()
                    .w(gpui::rems(width / 16.))
                    .pr(px(5.))
                    .text_color(rgb(p.muted))
                    .child(s.clone())
            }
            ListMarker::Task(checked) => div()
                .flex_none()
                .w(gpui::rems(18. / 16.))
                .pr(px(5.))
                .text_color(rgb(if *checked { p.accent } else { p.muted }))
                .child(if *checked { "☑" } else { "☐" }),
        };
        content = row()
            .w_full()
            .min_w_0()
            .items_start()
            .child(marker_el)
            .child(div().flex_1().min_w_0().child(content));
    } else if block.continuation {
        content = content.pl(gpui::rems(18. / 16.));
    }
    if block.indent > 0 {
        content = content.pl(px(block.indent.min(6) as f32 * 20.));
    }
    content
}

fn callout_meta(ui: &Workspace, kind: CalloutKind, p: Theme) -> (u32, &'static str, &'static str) {
    match kind {
        CalloutKind::Note => (p.blue, "Info", ui.t("说明", "Note")),
        CalloutKind::Tip => (p.green, "Sparkles", ui.t("建议", "Tip")),
        CalloutKind::Important => (
            crate::settings::mix(p.blue, p.red, 38),
            "CircleAlert",
            ui.t("重要", "Important"),
        ),
        CalloutKind::Warning => {
            let amber = crate::settings::mix(
                p.accent,
                if p.light_surface() {
                    0xd97706
                } else {
                    0xf59e0b
                },
                55,
            );
            (amber, "AlertTriangle", ui.t("警告", "Warning"))
        }
        CalloutKind::Caution => (p.red, "ShieldAlert", ui.t("注意", "Caution")),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_code_card(
    ui: &Workspace,
    tab_id: u64,
    view: &View,
    row_ix: usize,
    item_id: u64,
    block_ix: usize,
    language: &str,
    raw: &str,
    mono: &str,
    p: Theme,
    cx: &Context<Workspace>,
) -> Div {
    let copy_label = ui.t("复制", "Copy");
    let code_text = raw.trim_end_matches('\n').to_owned();
    let seg = SegId::new(row_ix, item_id, block_ix, 0, 0);
    let fold_key = block_fold_key(item_id, block_ix);
    let code_bg = crate::settings::mix(p.bg, p.text, 3);

    // 1. Mermaid 图表优先尝试原生渲染，提供「图表 / 源码」切换与放大查看。
    let mut mermaid_fallback: Option<&'static str> = None;
    let mut mermaid_kind_tag: Option<&'static str> = None;
    let mut mermaid_diagram: Option<Arc<mermaid::Diagram>> = None;
    if mermaid::is_mermaid_lang(language) {
        match mermaid::parse(&code_text) {
            Ok(diag) => {
                mermaid_kind_tag = Some(mermaid::diagram_kind_label(&diag));
                mermaid_diagram = Some(Arc::new(diag));
            }
            Err(mermaid::MermaidError::Unsupported(_)) => {
                mermaid_fallback = Some(ui.t(
                    "暂不支持此图表，已显示源码",
                    "Unsupported diagram, showing source",
                ));
            }
            Err(mermaid::MermaidError::TooLarge) => {
                mermaid_fallback =
                    Some(ui.t("图表过大，已显示源码", "Diagram too large, showing source"));
            }
            Err(mermaid::MermaidError::ParseFailed) => {
                mermaid_fallback = Some(ui.t(
                    "语法未识别，已显示源码",
                    "Unrecognized syntax, showing source",
                ));
            }
        }
    }

    let show_mermaid_diagram =
        mermaid_diagram.is_some() && !view.folded(Fold::MermaidSource, fold_key, false);

    let header_action = |action_id: ElementId| {
        row()
            .id(action_id)
            .h(px(20.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(crate::settings::mix(p.bg, p.text, 8))))
    };

    let copy_id = ElementId::Name(format!("chat-code-copy-{tab_id}-{item_id}-{block_ix}").into());
    let scroll_id =
        ElementId::Name(format!("chat-code-scroll-{tab_id}-{item_id}-{block_ix}").into());
    let copy_code = code_text.clone();
    let zoom_source = code_text.clone();

    let mut header = row()
        .h(px(30.))
        .pl(px(12.))
        .pr(px(6.))
        .gap(px(6.))
        .border_b_1()
        .border_color(rgb(p.line))
        .child(
            text(
                if language.is_empty() {
                    "text"
                } else {
                    language
                },
                11.,
                p.muted,
            )
            .flex_none(),
        )
        .when_some(mermaid_kind_tag, |el, kind_tag| {
            el.child(
                text(kind_tag, 10.5, p.muted)
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(rgb(crate::settings::mix(p.bg, p.text, 6))),
            )
        })
        .when_some(mermaid_fallback, |el, note| {
            el.child(text(note, 11., p.muted).min_w_0().truncate())
        })
        .child(div().flex_1().min_w_0());

    if mermaid_diagram.is_some() {
        let diag_id =
            ElementId::Name(format!("chat-mermaid-diag-{tab_id}-{item_id}-{block_ix}").into());
        let src_id =
            ElementId::Name(format!("chat-mermaid-src-{tab_id}-{item_id}-{block_ix}").into());
        let zoom_id =
            ElementId::Name(format!("chat-mermaid-zoom-{tab_id}-{item_id}-{block_ix}").into());

        let seg_bar = p
            .segmented()
            .child(
                p.segment(diag_id, ui.t("图表", "Diagram"), show_mermaid_diagram)
                    .h(px(20.))
                    .px(px(7.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.chat_fold(tab_id, row_ix, Fold::MermaidSource, fold_key, false);
                        cx.notify();
                    })),
            )
            .child(
                p.segment(src_id, ui.t("源码", "Source"), !show_mermaid_diagram)
                    .h(px(20.))
                    .px(px(7.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.chat_fold(tab_id, row_ix, Fold::MermaidSource, fold_key, true);
                        cx.notify();
                    })),
            );
        header = header.child(seg_bar);

        if show_mermaid_diagram {
            let z_src = zoom_source.clone();
            header = header.child(
                header_action(zoom_id)
                    .child(icon("Maximize2", 11.5, p.muted))
                    .child(text(ui.t("放大", "Zoom"), 11., p.muted))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.open_mermaid_zoom(z_src.clone(), cx);
                    })),
            );
        }
    }

    header = header.child(
        header_action(copy_id)
            .child(icon(COPY, 12., p.muted))
            .child(text(copy_label, 11., p.muted))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
                ui.show(ui.t("代码已复制", "Code copied"), cx);
            })),
    );

    let body = if show_mermaid_diagram && let Some(diagram) = mermaid_diagram {
        let ui_font: SharedString = ui.interface_font().to_owned().into();
        let canvas_id =
            ElementId::Name(format!("chat-mermaid-canvas-{tab_id}-{item_id}-{block_ix}").into());
        let click_id =
            ElementId::Name(format!("chat-mermaid-hit-{tab_id}-{item_id}-{block_ix}").into());
        div()
            .id(scroll_id)
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .bg(rgb(mix_code_surface(p)))
            .child(
                row()
                    .id(click_id)
                    .min_w_full()
                    .justify_center()
                    .p(px(12.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.open_mermaid_zoom(zoom_source.clone(), cx);
                    }))
                    .child(mermaid::mermaid_element(
                        canvas_id,
                        diagram,
                        ui.ui_font_scale(),
                        ui_font,
                        p,
                    )),
            )
    } else {
        let code_el: AnyElement = if crate::conversation::box_grid::has_box_drawing(&code_text) {
            crate::conversation::box_grid::box_grid_element(
                seg_element_id(tab_id, seg),
                tab_id,
                view,
                seg,
                code_text.into(),
                language,
                mono.to_owned().into(),
                p,
                cx,
            )
        } else {
            let (marks, line_tints) = if is_diff_lang(language) {
                diff_highlights_and_tints(&code_text, p)
            } else {
                (highlight::code(&code_text, language, p), Vec::new())
            };
            let sel_range = view
                .selection
                .as_ref()
                .and_then(|s| s.range_for(seg, code_text.len()));
            let dragging = view
                .selection
                .as_ref()
                .is_some_and(|s| s.dragging && s.active);
            let styled = StyledText::new(code_text.clone()).with_highlights(marks);
            RichTextElement {
                id: seg_element_id(tab_id, seg),
                tab_id,
                seg,
                styled,
                raw_text: code_text.into(),
                code_pills: Vec::new(),
                kbd_pills: Vec::new(),
                line_tints,
                links: Vec::new(),
                sel_range,
                dragging,
                registry: view.selection_registry.clone(),
                ui: cx.entity(),
                p,
            }
            .into_any_element()
        };

        div()
            .id(scroll_id)
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .whitespace_nowrap()
                    .px(px(12.))
                    .py(px(10.))
                    .font_family(mono.to_owned())
                    .text_size(gpui::rems(CODE_SIZE / 16.))
                    .line_height(gpui::rems(CODE_LINE / 16.))
                    .text_color(rgb(p.text))
                    .child(code_el),
            )
    };

    col()
        .w_full()
        .min_w_0()
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(code_bg))
        .overflow_hidden()
        .child(header)
        .child(body)
}

fn mix_code_surface(p: Theme) -> u32 {
    crate::settings::mix(p.bg, p.text, 2)
}

/// 渲染一条回复的全部 Markdown 块（仅负责正文区域，不动外围轮次装饰）。
#[allow(clippy::too_many_arguments)]
pub(in crate::conversation) fn render_blocks(
    ui: &Workspace,
    tab_id: u64,
    view: &View,
    row_ix: usize,
    item_id: u64,
    blocks: &[Block],
    p: Theme,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let resolved = view.resolved_blocks(item_id, blocks);
    let mono = ui.prefs.appearance.mono_font().to_owned();
    let mut flat_ix = 0usize;
    let body = render_block_slice(
        ui,
        tab_id,
        view,
        row_ix,
        item_id,
        &resolved,
        &mut flat_ix,
        &mono,
        p,
        cx,
    );
    body.when(blocks.last().is_some_and(|block| block.truncated), |el| {
        el.child(
            text(
                ui.t(
                    "回复过长，仅显示部分内容。",
                    "Long reply: only part of the message is shown.",
                ),
                12.,
                p.muted,
            )
            .mt(px(6.)),
        )
    })
    .id(("chat-md", (tab_id << 32 | item_id) as usize))
}

#[allow(clippy::too_many_arguments)]
fn render_block_slice(
    ui: &Workspace,
    tab_id: u64,
    view: &View,
    row_ix: usize,
    item_id: u64,
    blocks: &[Block],
    flat_ix: &mut usize,
    mono: &str,
    p: Theme,
    cx: &Context<Workspace>,
) -> Div {
    let scale = ui.ui_font_scale();
    let mut out = col().w_full().min_w_0();
    let mut index = 0usize;
    while index < blocks.len() {
        let prev = index.checked_sub(1).and_then(|i| blocks.get(i));
        let top = block_top_margin(prev, &blocks[index]);

        if matches!(
            blocks[index].kind,
            BlockKind::TableHead | BlockKind::TableRow
        ) {
            let start = index;
            index += 1;
            while index < blocks.len() && matches!(blocks[index].kind, BlockKind::TableRow) {
                index += 1;
            }
            let table_slice = &blocks[start..index];
            let base_flat = *flat_ix;
            *flat_ix += table_slice.len();
            let widths = table_widths(table_slice, scale);
            let total_w = widths.iter().sum::<f32>();
            let head_bg = crate::settings::mix(p.bg, p.text, 4);
            let stripe_bg = crate::settings::mix(p.bg, p.text, 2);

            let table_card = col()
                .flex_none()
                .w(px(total_w))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(p.line))
                .overflow_hidden()
                .children(table_slice.iter().enumerate().map(|(row_off, block)| {
                    let block_ix = base_flat + row_off;
                    let is_head = matches!(block.kind, BlockKind::TableHead);
                    let is_last = row_off + 1 == table_slice.len();
                    row()
                        .w_full()
                        .items_stretch()
                        .text_size(gpui::rems(13.5 / 16.))
                        .line_height(gpui::rems(20. / 16.))
                        .text_color(rgb(p.text))
                        .when(!is_last, |el| el.border_b_1().border_color(rgb(p.line)))
                        .when(is_head, |el| {
                            el.bg(rgb(head_bg)).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!is_head && row_off % 2 == 1, |el| el.bg(rgb(stripe_bg)))
                        .children(block.cells.iter().enumerate().map(|(col_ix, cell)| {
                            let w = widths.get(col_ix).copied().unwrap_or(120.);
                            let align = block.alignments.get(col_ix).copied();
                            let last_col = col_ix + 1 == widths.len();
                            let inner = render_rich_flow(
                                tab_id, view, row_ix, item_id, block_ix, col_ix, cell, is_head,
                                13.5, scale, mono, p, cx,
                            );
                            let aligned = match align {
                                Some(Alignment::Center) => {
                                    row().w_full().min_w_0().justify_center().child(inner)
                                }
                                Some(Alignment::Right) => {
                                    row().w_full().min_w_0().justify_end().child(inner)
                                }
                                _ => div().w_full().min_w_0().child(inner),
                            };
                            div()
                                .flex_none()
                                .w(px(w))
                                .px(px(10.))
                                .py(px(6.))
                                .when(!last_col, |el| el.border_r_1().border_color(rgb(p.line)))
                                .whitespace_normal()
                                .child(aligned)
                        }))
                }));

            let scroll_id =
                ElementId::Name(format!("chat-table-{tab_id}-{item_id}-{base_flat}").into());
            let wrapped = wrap_quotes_and_list(
                div().w_full().min_w_0().child(
                    div()
                        .id(scroll_id)
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .child(table_card),
                ),
                &blocks[start],
                p,
            );
            out = out.child(wrapped.when(top > 0., |el| el.mt(px(top))));
            continue;
        }

        let block_ix = *flat_ix;
        *flat_ix += 1;
        let block = &blocks[index];
        index += 1;

        let element = match &block.kind {
            BlockKind::Rule => div()
                .w_full()
                .py(px(4.))
                .child(div().w_full().h(px(1.)).bg(rgb(p.line))),
            BlockKind::DisplayMath { source } => {
                let px_size = (16. * scale).round().clamp(8., 72.) as u8;
                col()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .py(px(6.))
                    .child(math::element(source.clone(), true, px_size, p.text))
            }
            BlockKind::Code { language, raw } => render_code_card(
                ui, tab_id, view, row_ix, item_id, block_ix, language, raw, mono, p, cx,
            ),
            BlockKind::Callout { kind, body } => {
                let (accent, glyph, label) = callout_meta(ui, *kind, p);
                let light = p.light_surface();
                let card_bg = crate::settings::mix(p.bg, accent, if light { 6 } else { 9 });
                let soft_border = crate::settings::mix(p.line, accent, 38);
                let body_el = render_block_slice(
                    ui, tab_id, view, row_ix, item_id, body, flat_ix, mono, p, cx,
                );
                col()
                    .w_full()
                    .min_w_0()
                    .relative()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(soft_border))
                    .bg(rgb(card_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(rgb(accent)),
                    )
                    .child(
                        col()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.))
                            .pl(px(14.))
                            .pr(px(12.))
                            .py(px(9.))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(icon(glyph, 14., accent))
                                    .child(
                                        text(label, 12.5, accent).font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .when(!body.is_empty(), |el| el.child(body_el)),
                    )
            }
            BlockKind::Details {
                summary,
                default_open,
                body,
            } => {
                let fold_key = block_fold_key(item_id, block_ix);
                let open = view.folded(Fold::Details, fold_key, *default_open);
                let toggle_id =
                    ElementId::Name(format!("chat-details-{tab_id}-{item_id}-{block_ix}").into());
                let summary_display = if summary.display.is_empty() {
                    default_summary_rich()
                } else {
                    summary.clone()
                };
                let summary_el = render_rich_flow(
                    tab_id,
                    view,
                    row_ix,
                    item_id,
                    block_ix,
                    0,
                    &summary_display,
                    false,
                    BODY_SIZE,
                    scale,
                    mono,
                    p,
                    cx,
                );
                let body_el = if open && !body.is_empty() {
                    Some(render_block_slice(
                        ui, tab_id, view, row_ix, item_id, body, flat_ix, mono, p, cx,
                    ))
                } else {
                    advance_flat_ix(body, flat_ix);
                    None
                };

                col()
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(crate::settings::mix(p.bg, p.text, 2)))
                    .overflow_hidden()
                    .child(
                        row()
                            .id(toggle_id)
                            .w_full()
                            .min_w_0()
                            .min_h(px(34.))
                            .px(px(12.))
                            .py(px(6.))
                            .gap(px(6.))
                            .items_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(crate::settings::mix(p.bg, p.text, 5))))
                            .when(open && !body.is_empty(), |el| {
                                el.border_b_1().border_color(rgb(p.line))
                            })
                            .child(
                                icon(if open { DOWN } else { CHEVRON }, 12., p.muted).flex_none(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(gpui::rems(BODY_SIZE / 16.))
                                    .line_height(gpui::rems(BODY_LINE / 16.))
                                    .text_color(rgb(p.text))
                                    .whitespace_normal()
                                    .child(summary_el),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |ui, _, _, cx| {
                                    let suppress = ui
                                        .chat(tab_id)
                                        .and_then(|v| v.selection.as_ref())
                                        .is_some_and(|s| s.active || s.pending_link.is_some());
                                    if !suppress {
                                        ui.chat_fold(
                                            tab_id,
                                            row_ix,
                                            Fold::Details,
                                            fold_key,
                                            !open,
                                        );
                                        cx.notify();
                                    }
                                }),
                            ),
                    )
                    .when_some(body_el, |el, inner| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(12.))
                                .py(px(10.))
                                .child(inner),
                        )
                    })
            }
            BlockKind::Heading(level) => {
                let (size, lh) = heading_style(*level);
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(gpui::rems(size / 16.))
                    .line_height(gpui::rems(lh / 16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .whitespace_normal()
                    .child(render_rich_flow(
                        tab_id,
                        view,
                        row_ix,
                        item_id,
                        block_ix,
                        0,
                        &block.rich,
                        true,
                        size,
                        scale,
                        mono,
                        p,
                        cx,
                    ))
            }
            BlockKind::Paragraph => div()
                .w_full()
                .min_w_0()
                .text_size(gpui::rems(BODY_SIZE / 16.))
                .line_height(gpui::rems(BODY_LINE / 16.))
                .text_color(rgb(p.text))
                .whitespace_normal()
                .child(render_rich_flow(
                    tab_id,
                    view,
                    row_ix,
                    item_id,
                    block_ix,
                    0,
                    &block.rich,
                    false,
                    BODY_SIZE,
                    scale,
                    mono,
                    p,
                    cx,
                )),
            BlockKind::TableHead | BlockKind::TableRow => div(),
        };

        let wrapped = wrap_quotes_and_list(element, block, p);
        let bottom = matches!(block.kind, BlockKind::Heading(_)).then_some(2.);
        out = out.child(
            wrapped
                .when(top > 0., |el| el.mt(px(top)))
                .when_some(bottom, |el, mb| el.mb(px(mb))),
        );
    }
    out
}
