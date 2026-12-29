//! Inline formula flow keeps ordinary text styles and link offsets local.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn local<T: Clone>(
    spans: &[(Range<usize>, T)],
    slice: Range<usize>,
) -> Vec<(Range<usize>, T)> {
    spans
        .iter()
        .filter_map(|(range, value)| {
            let start = range.start.max(slice.start);
            let end = range.end.min(slice.end);
            (start < end).then(|| (start - slice.start..end - slice.start, value.clone()))
        })
        .collect()
}

pub(super) fn flow(
    text: String,
    marks: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    formulas: Vec<Formula>,
    mono: &str,
    p: Theme,
    size: f32,
    id: u64,
    panel: u64,
    headings: &navigation::Headings,
    cx: &Context<Workspace>,
) -> Div {
    let mut container = col().w_full().min_w_0();
    let mut line = row().w_full().min_w_0().flex_wrap().items_center();
    let mut position = 0;
    let mut token = 0;
    for formula in formulas.iter().map(Some).chain(std::iter::once(None)) {
        let end = formula.map_or(text.len(), |f| f.range.start);
        for word in text[position..end].split_word_bounds() {
            let range = position..position + word.len();
            if word.contains('\n') {
                container = container.child(line);
                line = row().w_full().min_w_0().flex_wrap().items_center();
            } else {
                line = line.child(
                    paint_text(
                        word.to_owned(),
                        local(&marks, range.clone()),
                        local(&links, range),
                        Vec::new(),
                        mono,
                        p,
                        size,
                        link_id(id, token, 0),
                        panel,
                        headings,
                        cx,
                    )
                    .flex_none(),
                );
            }
            position += word.len();
            token += 1;
        }
        if let Some(formula) = formula {
            let element = math::element(
                formula.source.clone(),
                formula.display,
                size.round().clamp(8., 72.) as u8,
                p.text,
            );
            if formula.display {
                container = container.child(line).child(element);
                line = row().w_full().min_w_0().flex_wrap().items_center();
            } else {
                line = line.child(element.flex_none());
            }
            position = formula.range.end;
        }
    }
    container.child(line)
}
