//! 等宽单元格网格 + 矢量制表符绘制器：修复对话代码块内 ASCII/Unicode 线框图在中英文、emoji、编号符号混排时的对齐错位与纵向断线。
use super::{
    View,
    selection::{SegGeometry, SegId, VisibleRegistry, VisibleSeg},
};
use crate::{style::*, terminal_view::markdown::highlight, workspace::Workspace};
use gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementId, Entity,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    MouseButton, MouseDownEvent, PathBuilder, Pixels, Point, SharedString, TextRun, Window, fill,
    font, point, prelude::*, px, rgb, rgba, size,
};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const CODE_SIZE: f32 = 13.;
const CELL_HEIGHT: f32 = 19.;
const TAB_WIDTH: usize = 4;

fn scaled_metrics(scale: f32) -> (f32, f32) {
    let scale = scale.max(0.5);
    (CODE_SIZE * scale, (CELL_HEIGHT * scale).round())
}

/// 检测代码块中是否包含 Unicode 制表符（U+2500–U+257F）。
pub(super) fn has_box_drawing(raw: &str) -> bool {
    raw.chars().any(|ch| ('\u{2500}'..='\u{257F}').contains(&ch))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GridCell {
    pub col: usize,
    pub width: usize,
    pub text: String,
    pub src_range: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GridRow {
    pub cells: Vec<GridCell>,
    pub cols: usize,
    pub line_range: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GridDoc {
    pub rows: Vec<GridRow>,
    pub max_cols: usize,
}

#[derive(Clone)]
pub(super) struct GridHitRow {
    line_start: usize,
    line_end: usize,
    cols: usize,
    cells: Vec<(usize, usize, Option<Range<usize>>)>,
}

/// 供 `VisibleRegistry` 与鼠标选区命中使用的单元格网格索引。
#[derive(Clone)]
pub(super) struct GridHitMap {
    bounds: Bounds<Pixels>,
    cw: Pixels,
    ch: Pixels,
    text_len: usize,
    rows: Vec<GridHitRow>,
}

impl GridHitMap {
    pub(super) fn index_for_position(&self, pos: Point<Pixels>) -> Result<usize, usize> {
        if self.rows.is_empty() {
            return Err(0);
        }
        if pos.y < self.bounds.top() {
            return Err(0);
        }
        let dy = f32::from(pos.y - self.bounds.top());
        let row_ix = (dy / f32::from(self.ch)).floor().max(0.) as usize;
        if row_ix >= self.rows.len() {
            return Err(self.text_len);
        }
        let row = &self.rows[row_ix];
        let dx = f32::from(pos.x - self.bounds.left());
        if dx < 0. {
            return Err(row.line_start);
        }
        let cw_f = f32::from(self.cw).max(1.);
        let col_f = dx / cw_f;
        let col = col_f.floor().max(0.) as usize;
        if col >= row.cols {
            return Err(row.line_end);
        }

        // 先匹配真实覆盖到当前列且带源码偏移的单元格。
        for (c_col, c_w, src) in &row.cells {
            if col >= *c_col && col < *c_col + *c_w {
                if let Some(r) = src {
                    let frac = col_f - (*c_col as f32);
                    let ix = if frac >= (*c_w as f32) * 0.5 {
                        r.end
                    } else {
                        r.start
                    };
                    return Ok(ix);
                }
                // 落在补齐用的合成空隙里：向邻近真实单元格夹紧。
                let next = row
                    .cells
                    .iter()
                    .find_map(|(nc, _, ns)| (*nc > *c_col).then_some(ns.as_ref()).flatten());
                if let Some(r) = next {
                    return Ok(r.start);
                }
                let prev = row
                    .cells
                    .iter()
                    .rev()
                    .find_map(|(pc, _, ps)| (*pc < *c_col).then_some(ps.as_ref()).flatten());
                if let Some(r) = prev {
                    return Ok(r.end);
                }
                return Ok(row.line_start);
            }
        }

        let next = row
            .cells
            .iter()
            .find_map(|(nc, _, ns)| (*nc >= col).then_some(ns.as_ref()).flatten());
        if let Some(r) = next {
            return Err(r.start);
        }
        Ok(row.line_end)
    }
}

/// 在线框图语境中估算单个 Unicode 字素簇占用的等宽单元格列数。
pub(super) fn grapheme_cols(g: &str) -> usize {
    if g.is_empty() {
        return 0;
    }
    let mut chars = g.chars();
    let Some(first) = chars.next() else {
        return 1;
    };
    if chars.next().is_none() {
        if first.is_ascii() {
            return 1;
        }
        if ('\u{2500}'..='\u{259F}').contains(&first) {
            return 1;
        }
        if ('\u{2460}'..='\u{2473}').contains(&first) {
            return 2;
        }
        if first == '\u{2022}' || ('\u{2190}'..='\u{21FF}').contains(&first) {
            return 1;
        }
        if matches!(first, '✴' | '✅' | '❌' | '✨' | '⭐' | '⚠' | '⚡')
            || ('\u{1F300}'..='\u{1FAFF}').contains(&first)
            || (('\u{2600}'..='\u{27BF}').contains(&first)
                && !matches!(first, '✓' | '✔' | '✕' | '✖' | '✗' | '✘'))
        {
            return 2;
        }
        return UnicodeWidthStr::width(g).max(1);
    }
    if g.contains('\u{FE0F}') || g.chars().any(|c| c >= '\u{1F300}') {
        return 2;
    }
    UnicodeWidthStr::width(g).max(1)
}

pub(super) fn build_grid(raw: &str) -> GridDoc {
    let mut rows = Vec::new();
    let mut line_start = 0usize;
    let bytes = raw.as_bytes();

    for (idx, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            let line_end = if idx > line_start && bytes[idx - 1] == b'\r' {
                idx - 1
            } else {
                idx
            };
            rows.push(build_row(raw, line_start, line_end));
            line_start = idx + 1;
        }
    }
    let tail_end = if raw.len() > line_start && bytes[raw.len() - 1] == b'\r' {
        raw.len() - 1
    } else {
        raw.len()
    };
    rows.push(build_row(raw, line_start, tail_end));

    align_boxes(&mut rows);

    let max_cols = rows.iter().map(|r| r.cols).max().unwrap_or(1).max(1);
    GridDoc { rows, max_cols }
}

fn build_row(raw: &str, line_start: usize, line_end: usize) -> GridRow {
    let line = &raw[line_start..line_end];
    let mut cells = Vec::new();
    let mut col = 0usize;

    for (rel_off, g) in line.grapheme_indices(true) {
        let abs_start = line_start + rel_off;
        let abs_end = abs_start + g.len();
        if g == "\t" {
            let next_col = (col / TAB_WIDTH + 1) * TAB_WIDTH;
            cells.push(GridCell {
                col,
                width: next_col - col,
                text: " ".to_owned(),
                src_range: Some(abs_start..abs_end),
            });
            col = next_col;
            continue;
        }
        let width = grapheme_cols(g);
        cells.push(GridCell {
            col,
            width,
            text: g.to_owned(),
            src_range: Some(abs_start..abs_end),
        });
        col += width;
    }

    GridRow {
        cells,
        cols: col,
        line_range: line_start..line_end,
    }
}

fn single_char(cell: &GridCell) -> Option<char> {
    let mut chars = cell.text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn is_top_left(c: char) -> bool {
    matches!(c, '┌' | '╭' | '╔' | '┏')
}

fn is_top_right(c: char) -> bool {
    matches!(c, '┐' | '╮' | '╗' | '┓')
}

fn is_bot_left(c: char) -> bool {
    matches!(c, '└' | '╰' | '╚' | '┗')
}

fn is_bot_right(c: char) -> bool {
    matches!(c, '┘' | '╯' | '╝' | '┛')
}

fn is_horiz(c: char) -> bool {
    matches!(
        c,
        '─' | '═' | '━' | '┄' | '┈' | '┬' | '┴' | '╦' | '╩' | '┳' | '┻'
    )
}

fn is_plain_horiz(c: char) -> bool {
    matches!(c, '─' | '═' | '━' | '┄' | '┈')
}

fn is_wall(c: char) -> bool {
    matches!(c, '│' | '║' | '┃' | '├' | '┤' | '╠' | '╣' | '┣' | '┫')
}

fn is_space_cell(cell: &GridCell) -> bool {
    cell.text == " "
}

#[derive(Clone, Debug)]
struct BorderSpan {
    left_ix: usize,
    right_ix: usize,
    left_col: usize,
    right_col: usize,
    fill_char: char,
}

fn find_border_spans(
    row: &GridRow,
    left_pred: fn(char) -> bool,
    right_pred: fn(char) -> bool,
) -> Vec<BorderSpan> {
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < row.cells.len() {
        let Some(lc) = single_char(&row.cells[i]) else {
            i += 1;
            continue;
        };
        if !left_pred(lc) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut fill_char = None;
        let mut valid = true;
        while j < row.cells.len() {
            let Some(ch) = single_char(&row.cells[j]) else {
                valid = false;
                break;
            };
            if right_pred(ch) {
                break;
            }
            if is_horiz(ch) {
                if fill_char.is_none() && is_plain_horiz(ch) {
                    fill_char = Some(ch);
                }
                j += 1;
            } else {
                valid = false;
                break;
            }
        }
        if valid
            && j < row.cells.len()
            && j > i + 1
            && single_char(&row.cells[j]).is_some_and(right_pred)
        {
            let fill = fill_char.unwrap_or(match lc {
                '╔' => '═',
                '┏' => '━',
                _ => '─',
            });
            spans.push(BorderSpan {
                left_ix: i,
                right_ix: j,
                left_col: row.cells[i].col,
                right_col: row.cells[j].col,
                fill_char: fill,
            });
            i = j + 1;
        } else {
            i += 1;
        }
    }
    spans
}

fn find_wall_pairs(row: &GridRow, expected_k: usize) -> Option<Vec<(usize, usize)>> {
    let walls: Vec<usize> = row
        .cells
        .iter()
        .enumerate()
        .filter_map(|(ix, cell)| single_char(cell).filter(|c| is_wall(*c)).map(|_| ix))
        .collect();
    if expected_k == 1 {
        if walls.len() < 2 {
            return None;
        }
        return Some(vec![(walls[0], *walls.last().unwrap())]);
    }
    if walls.len() != expected_k * 2 {
        return None;
    }
    Some(walls.chunks_exact(2).map(|w| (w[0], w[1])).collect())
}

fn divider_fill(cells: &[GridCell]) -> Option<char> {
    if cells.is_empty() {
        return None;
    }
    let mut fill = None;
    for cell in cells {
        let ch = single_char(cell)?;
        if !is_horiz(ch) {
            return None;
        }
        if fill.is_none() && is_plain_horiz(ch) {
            fill = Some(ch);
        }
    }
    Some(fill.unwrap_or('─'))
}

fn trimmed_inner_width(cells: &[GridCell]) -> usize {
    let Some(last_non_space) = cells.iter().rposition(|c| !is_space_cell(c)) else {
        return cells.iter().map(|c| c.width).sum();
    };
    let content_w: usize = cells[..=last_non_space]
        .iter()
        .map(|c| c.width)
        .sum();
    let had_trailing_space = last_non_space + 1 < cells.len();
    content_w + usize::from(had_trailing_space)
}

fn recompute_row_cols(row: &mut GridRow) {
    let mut col = 0usize;
    for cell in &mut row.cells {
        cell.col = col;
        col += cell.width;
    }
    row.cols = col;
}

/// 对封闭的矩形框线（含并列框线与右侧标注）进行保守的右墙与角标对齐。
/// 不成对的树形结构（`├──` / `└──`）或自由制表符保持原状。
fn align_boxes(rows: &mut [GridRow]) {
    let mut r = 0usize;
    while r < rows.len() {
        let top_spans = find_border_spans(&rows[r], is_top_left, is_top_right);
        if top_spans.is_empty() {
            r += 1;
            continue;
        }
        let k = top_spans.len();
        let mut bot_row = None;
        let mut interior_pairs: Vec<Vec<(usize, usize)>> = Vec::new();
        let mut scan = r + 1;
        while scan < rows.len() {
            let bot_spans = find_border_spans(&rows[scan], is_bot_left, is_bot_right);
            if bot_spans.len() == k {
                bot_row = Some((scan, bot_spans));
                break;
            }
            let Some(pairs) = find_wall_pairs(&rows[scan], k) else {
                break;
            };
            interior_pairs.push(pairs);
            scan += 1;
        }
        let Some((bot_ix, bot_spans)) = bot_row else {
            r += 1;
            continue;
        };
        if interior_pairs.is_empty() {
            r = bot_ix + 1;
            continue;
        }

        // 为 K 个框计算各自目标内宽。
        let mut target_inner = Vec::with_capacity(k);
        for box_i in 0..k {
            let top_w = top_spans[box_i]
                .right_col
                .saturating_sub(top_spans[box_i].left_col + 1);
            let bot_w = bot_spans[box_i]
                .right_col
                .saturating_sub(bot_spans[box_i].left_col + 1);
            let mut max_w = top_w.max(bot_w);
            for (offset, pairs) in interior_pairs.iter().enumerate() {
                let (lw, rw) = pairs[box_i];
                let inner = &rows[r + 1 + offset].cells[lw + 1..rw];
                if divider_fill(inner).is_none() {
                    max_w = max_w.max(trimmed_inner_width(inner));
                }
            }
            target_inner.push(max_w);
        }

        // 计算 K 个框的新起止列。
        let mut target_left = Vec::with_capacity(k);
        let mut target_right = Vec::with_capacity(k);
        for box_i in 0..k {
            let left = if box_i == 0 {
                top_spans[0].left_col
            } else {
                let orig_gap = top_spans[box_i]
                    .left_col
                    .saturating_sub(top_spans[box_i - 1].right_col + 1)
                    .max(1);
                target_right[box_i - 1] + 1 + orig_gap
            };
            let right = left + 1 + target_inner[box_i];
            target_left.push(left);
            target_right.push(right);
        }

        // 检测各行尾随标注在源网格里是否本身按列对齐（如多行 `← ...` 说明）。
        let mut trailing_cols = Vec::new();
        let mut max_orig_trailing_col = 0usize;
        let check_trailing = |row: &GridRow, last_right_ix: usize| -> Option<usize> {
            row.cells[last_right_ix + 1..]
                .iter()
                .find(|c| !is_space_cell(c))
                .map(|c| c.col)
        };
        if let Some(c) = check_trailing(&rows[r], top_spans[k - 1].right_ix) {
            trailing_cols.push(c);
            max_orig_trailing_col = max_orig_trailing_col.max(c);
        }
        for (offset, pairs) in interior_pairs.iter().enumerate() {
            if let Some(c) = check_trailing(&rows[r + 1 + offset], pairs[k - 1].1) {
                trailing_cols.push(c);
                max_orig_trailing_col = max_orig_trailing_col.max(c);
            }
        }
        if let Some(c) = check_trailing(&rows[bot_ix], bot_spans[k - 1].right_ix) {
            trailing_cols.push(c);
            max_orig_trailing_col = max_orig_trailing_col.max(c);
        }
        let aligned_trailing_col = (!trailing_cols.is_empty()
            && trailing_cols.iter().all(|&c| c == trailing_cols[0]))
        .then(|| max_orig_trailing_col.max(target_right[k - 1] + 3));

        // 重写顶框与底框行。
        rewrite_border_row(
            &mut rows[r],
            &top_spans,
            &target_left,
            &target_right,
            &target_inner,
            aligned_trailing_col,
        );
        rewrite_border_row(
            &mut rows[bot_ix],
            &bot_spans,
            &target_left,
            &target_right,
            &target_inner,
            aligned_trailing_col,
        );

        // 重写中间内容行。
        for (offset, pairs) in interior_pairs.iter().enumerate() {
            rewrite_interior_row(
                &mut rows[r + 1 + offset],
                pairs,
                &target_left,
                &target_right,
                &target_inner,
                aligned_trailing_col,
            );
        }

        r = bot_ix + 1;
    }
}

fn synthetic_cell(text: &str) -> GridCell {
    GridCell {
        col: 0,
        width: 1,
        text: text.to_owned(),
        src_range: None,
    }
}

fn push_trailing(
    out: &mut Vec<GridCell>,
    row_cells: &[GridCell],
    after_ix: usize,
    orig_right_col: usize,
    new_right_col: usize,
    aligned_trailing_col: Option<usize>,
) {
    let rest = &row_cells[after_ix + 1..];
    if let Some(first_non_space) = rest.iter().position(|c| !is_space_cell(c)) {
        if let Some(fixed_col) = aligned_trailing_col {
            let cur_col = out.iter().map(|c| c.width).sum::<usize>();
            let pad = fixed_col.saturating_sub(cur_col).max(1);
            for _ in 0..pad {
                out.push(synthetic_cell(" "));
            }
            out.extend(rest[first_non_space..].iter().cloned());
        } else {
            let orig_gap = rest[first_non_space]
                .col
                .saturating_sub(orig_right_col + 1)
                .max(1);
            let cur_col = out.iter().map(|c| c.width).sum::<usize>();
            let target_col = new_right_col + 1 + orig_gap;
            let pad = target_col.saturating_sub(cur_col);
            for _ in 0..pad {
                out.push(synthetic_cell(" "));
            }
            out.extend(rest[first_non_space..].iter().cloned());
        }
    }
}

fn pad_to_col(out: &mut Vec<GridCell>, target_col: usize) {
    let mut cur: usize = out.iter().map(|c| c.width).sum();
    while cur < target_col {
        out.push(synthetic_cell(" "));
        cur += 1;
    }
}

fn rewrite_border_row(
    row: &mut GridRow,
    spans: &[BorderSpan],
    target_left: &[usize],
    target_right: &[usize],
    target_inner: &[usize],
    aligned_trailing_col: Option<usize>,
) {
    let mut out: Vec<GridCell> = Vec::with_capacity(row.cells.len() + 16);
    let mut prev_end = 0usize;
    for (box_i, span) in spans.iter().enumerate() {
        for cell in &row.cells[prev_end..span.left_ix] {
            let cur: usize = out.iter().map(|c| c.width).sum();
            if cur >= target_left[box_i] {
                break;
            }
            out.push(cell.clone());
        }
        pad_to_col(&mut out, target_left[box_i]);
        out.push(row.cells[span.left_ix].clone());

        let orig_inner = &row.cells[span.left_ix + 1..span.right_ix];
        let mut used = 0usize;
        for cell in orig_inner {
            if used + cell.width > target_inner[box_i] {
                break;
            }
            out.push(cell.clone());
            used += cell.width;
        }
        let fill_str = span.fill_char.to_string();
        while used < target_inner[box_i] {
            out.push(synthetic_cell(&fill_str));
            used += 1;
        }
        out.push(row.cells[span.right_ix].clone());
        prev_end = span.right_ix + 1;
    }

    let last = spans.len() - 1;
    push_trailing(
        &mut out,
        &row.cells,
        spans[last].right_ix,
        spans[last].right_col,
        target_right[last],
        aligned_trailing_col,
    );
    row.cells = out;
    recompute_row_cols(row);
}

fn rewrite_interior_row(
    row: &mut GridRow,
    pairs: &[(usize, usize)],
    target_left: &[usize],
    target_right: &[usize],
    target_inner: &[usize],
    aligned_trailing_col: Option<usize>,
) {
    let mut out: Vec<GridCell> = Vec::with_capacity(row.cells.len() + 16);
    let mut prev_end = 0usize;
    for (box_i, &(lw, rw)) in pairs.iter().enumerate() {
        for cell in &row.cells[prev_end..lw] {
            let cur: usize = out.iter().map(|c| c.width).sum();
            if cur >= target_left[box_i] {
                break;
            }
            out.push(cell.clone());
        }
        pad_to_col(&mut out, target_left[box_i]);
        out.push(row.cells[lw].clone());

        let inner = &row.cells[lw + 1..rw];
        if let Some(fill) = divider_fill(inner) {
            let mut used = 0usize;
            for cell in inner {
                if used + cell.width > target_inner[box_i] {
                    break;
                }
                out.push(cell.clone());
                used += cell.width;
            }
            let fill_str = fill.to_string();
            while used < target_inner[box_i] {
                out.push(synthetic_cell(&fill_str));
                used += 1;
            }
        } else {
            let trim_end = inner
                .iter()
                .rposition(|c| !is_space_cell(c))
                .map_or(0, |ix| ix + 1);
            let mut used = 0usize;
            for cell in &inner[..trim_end] {
                out.push(cell.clone());
                used += cell.width;
            }
            while used < target_inner[box_i] {
                out.push(synthetic_cell(" "));
                used += 1;
            }
        }
        out.push(row.cells[rw].clone());
        prev_end = rw + 1;
    }

    let last = pairs.len() - 1;
    let orig_right_col = row.cells[pairs[last].1].col;
    push_trailing(
        &mut out,
        &row.cells,
        pairs[last].1,
        orig_right_col,
        target_right[last],
        aligned_trailing_col,
    );
    row.cells = out;
    recompute_row_cols(row);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    None,
    Light,
    Heavy,
    Double,
}

impl Arm {
    fn thickness(self, light: Pixels, heavy: Pixels) -> Pixels {
        match self {
            Self::None => px(0.),
            Self::Light | Self::Double => light,
            Self::Heavy => heavy,
        }
    }
}

fn box_arms(c: char) -> Option<(Arm, Arm, Arm, Arm)> {
    use Arm::{Double as D, Heavy as H, Light as L, None as N};
    Some(match c {
        '─' => (N, L, N, L),
        '━' => (N, H, N, H),
        '│' => (L, N, L, N),
        '┃' => (H, N, H, N),
        '┌' => (N, L, L, N),
        '┍' => (N, H, L, N),
        '┎' => (N, L, H, N),
        '┏' => (N, H, H, N),
        '┐' => (N, N, L, L),
        '┑' => (N, N, L, H),
        '┒' => (N, N, H, L),
        '┓' => (N, N, H, H),
        '└' => (L, L, N, N),
        '┕' => (L, H, N, N),
        '┖' => (H, L, N, N),
        '┗' => (H, H, N, N),
        '┘' => (L, N, N, L),
        '┙' => (L, N, N, H),
        '┚' => (H, N, N, L),
        '┛' => (H, N, N, H),
        '├' => (L, L, L, N),
        '┝' => (L, H, L, N),
        '┞' => (H, L, L, N),
        '┟' => (L, L, H, N),
        '┠' => (H, L, H, N),
        '┡' => (H, H, L, N),
        '┢' => (L, H, H, N),
        '┣' => (H, H, H, N),
        '┤' => (L, N, L, L),
        '┥' => (L, N, L, H),
        '┦' => (H, N, L, L),
        '┧' => (L, N, H, L),
        '┨' => (H, N, H, L),
        '┩' => (H, N, L, H),
        '┪' => (L, N, H, H),
        '┫' => (H, N, H, H),
        '┬' => (N, L, L, L),
        '┭' => (N, L, L, H),
        '┮' => (N, H, L, L),
        '┯' => (N, H, L, H),
        '┰' => (N, L, H, L),
        '┱' => (N, L, H, H),
        '┲' => (N, H, H, L),
        '┳' => (N, H, H, H),
        '┴' => (L, L, N, L),
        '┵' => (L, L, N, H),
        '┶' => (L, H, N, L),
        '┷' => (L, H, N, H),
        '┸' => (H, L, N, L),
        '┹' => (H, L, N, H),
        '┺' => (H, H, N, L),
        '┻' => (H, H, N, H),
        '┼' => (L, L, L, L),
        '┽' => (L, L, L, H),
        '┾' => (L, H, L, L),
        '┿' => (L, H, L, H),
        '╀' => (H, L, L, L),
        '╁' => (L, L, H, L),
        '╂' => (H, L, H, L),
        '╃' => (H, L, L, H),
        '╄' => (H, H, L, L),
        '╅' => (L, L, H, H),
        '╆' => (L, H, H, L),
        '╇' => (H, H, L, H),
        '╈' => (L, H, H, H),
        '╉' => (H, L, H, H),
        '╊' => (H, H, H, L),
        '╋' => (H, H, H, H),
        '═' => (N, D, N, D),
        '║' => (D, N, D, N),
        '╒' => (N, D, L, N),
        '╓' => (N, L, D, N),
        '╔' => (N, D, D, N),
        '╕' => (N, N, L, D),
        '╖' => (N, N, D, L),
        '╗' => (N, N, D, D),
        '╘' => (L, D, N, N),
        '╙' => (D, L, N, N),
        '╚' => (D, D, N, N),
        '╛' => (L, N, N, D),
        '╜' => (D, N, N, L),
        '╝' => (D, N, N, D),
        '╞' => (L, D, L, N),
        '╟' => (D, L, D, N),
        '╠' => (D, D, D, N),
        '╡' => (L, N, L, D),
        '╢' => (D, N, D, L),
        '╣' => (D, N, D, D),
        '╤' => (N, D, L, D),
        '╥' => (N, L, D, L),
        '╦' => (N, D, D, D),
        '╧' => (L, D, N, D),
        '╨' => (D, L, N, L),
        '╩' => (D, D, N, D),
        '╪' => (L, D, L, D),
        '╫' => (D, L, D, L),
        '╬' => (D, D, D, D),
        '╴' => (N, N, N, L),
        '╵' => (L, N, N, N),
        '╶' => (N, L, N, N),
        '╷' => (N, N, L, N),
        '╸' => (N, N, N, H),
        '╹' => (H, N, N, N),
        '╺' => (N, H, N, N),
        '╻' => (N, N, H, N),
        '╼' => (N, H, N, L),
        '╽' => (L, N, H, N),
        '╾' => (N, L, N, H),
        '╿' => (H, N, L, N),
        _ => return None,
    })
}

fn paint_box_char(ch: char, raw_cell: Bounds<Pixels>, color: u32, window: &mut Window) -> bool {
    if !('\u{2500}'..='\u{259F}').contains(&ch) {
        return false;
    }
    let cell = Bounds::from_corners(
        window.pixel_snap_point(raw_cell.origin),
        window.pixel_snap_point(raw_cell.bottom_right()),
    );
    let ink = rgb(color);
    let light_t = (cell.size.height / 15.).max(px(1.));
    let heavy_t = (light_t * 1.9).max(light_t + px(1.));

    // Block Elements U+2580..=U+259F
    if ('\u{2580}'..='\u{259F}').contains(&ch) {
        match ch {
            '▀' => window.paint_quad(fill(
                Bounds::new(cell.origin, size(cell.size.width, cell.size.height * 0.5)),
                ink,
            )),
            '▁'..='█' => {
                let n = (ch as u32) - ('\u{2580}' as u32);
                if n <= 8 {
                    let h = cell.size.height * (n as f32 / 8.);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(cell.left(), cell.bottom() - h),
                            size(cell.size.width, h),
                        ),
                        ink,
                    ));
                } else {
                    // ▉..▏ (U+2589..=U+258F) -> 7/8 down to 1/8 from left
                    let frac = (16 - n) as f32 / 8.;
                    let w = (cell.size.width * frac).max(px(1.));
                    window.paint_quad(fill(
                        Bounds::new(cell.origin, size(w, cell.size.height)),
                        ink,
                    ));
                }
            }
            '▐' => {
                let w = cell.size.width * 0.5;
                window.paint_quad(fill(
                    Bounds::new(point(cell.right() - w, cell.top()), size(w, cell.size.height)),
                    ink,
                ));
            }
            '░' | '▒' | '▓' => {
                let alpha = match ch {
                    '░' => 0x40,
                    '▒' => 0x80,
                    _ => 0xbf,
                };
                window.paint_quad(fill(cell, rgba((color << 8) | alpha)));
            }
            '▔' => window.paint_quad(fill(
                Bounds::new(cell.origin, size(cell.size.width, (cell.size.height / 8.).max(px(1.)))),
                ink,
            )),
            '▕' => {
                let w = (cell.size.width / 8.).max(px(1.));
                window.paint_quad(fill(
                    Bounds::new(point(cell.right() - w, cell.top()), size(w, cell.size.height)),
                    ink,
                ));
            }
            _ => return false,
        }
        return true;
    }

    let center = window.pixel_snap_point(cell.center());
    let cx = center.x;
    let cy = center.y;

    // 圆角转角 ╭ ╮ ╯ ╰
    if matches!(ch, '╭' | '╮' | '╯' | '╰') {
        let mut path = PathBuilder::stroke(light_t);
        let (p0, p1) = match ch {
            '╭' => (point(cell.right(), cy), point(cx, cell.bottom())),
            '╮' => (point(cell.left(), cy), point(cx, cell.bottom())),
            '╯' => (point(cell.left(), cy), point(cx, cell.top())),
            _ => (point(cell.right(), cy), point(cx, cell.top())),
        };
        path.move_to(p0);
        path.curve_to(p1, center);
        if let Ok(built) = path.build() {
            window.paint_path(built, ink);
        }
        return true;
    }

    // 对角线 ╱ ╲ ╳
    if matches!(ch, '╱' | '╲' | '╳') {
        let mut path = PathBuilder::stroke(light_t);
        if matches!(ch, '╱' | '╳') {
            path.move_to(point(cell.left(), cell.bottom()));
            path.line_to(point(cell.right(), cell.top()));
        }
        if matches!(ch, '╲' | '╳') {
            path.move_to(point(cell.left(), cell.top()));
            path.line_to(point(cell.right(), cell.bottom()));
        }
        if let Ok(built) = path.build() {
            window.paint_path(built, ink);
        }
        return true;
    }

    // 虚线制表符 ┄ ┅ ┆ ┇ ┈ ┉ ┊ ┋
    if matches!(ch, '┄' | '┅' | '┆' | '┇' | '┈' | '┉' | '┊' | '┋') {
        let horiz = matches!(ch, '┄' | '┅' | '┈' | '┉');
        let count = if matches!(ch, '┄' | '┅' | '┆' | '┇') {
            3usize
        } else {
            4usize
        };
        let t = if matches!(ch, '┅' | '┇' | '┉' | '┋') {
            heavy_t
        } else {
            light_t
        };
        for i in 0..count {
            let f0 = i as f32 / count as f32;
            let f1 = (i as f32 + 0.6) / count as f32;
            if horiz {
                let x0 = cell.left() + cell.size.width * f0;
                let w = cell.size.width * (f1 - f0);
                window.paint_quad(fill(
                    Bounds::new(point(x0, cy - t * 0.5), size(w, t)),
                    ink,
                ));
            } else {
                let y0 = cell.top() + cell.size.height * f0;
                let h = cell.size.height * (f1 - f0);
                window.paint_quad(fill(
                    Bounds::new(point(cx - t * 0.5, y0), size(t, h)),
                    ink,
                ));
            }
        }
        return true;
    }

    let Some((up, right, down, left)) = box_arms(ch) else {
        return false;
    };

    let d_off = (light_t * 1.5).max(px(2.));
    let v_extent = |arm: Arm| match arm {
        Arm::None => px(0.),
        Arm::Light => light_t * 0.5,
        Arm::Heavy => heavy_t * 0.5,
        Arm::Double => d_off + light_t * 0.5,
    };
    let max_x_ext = v_extent(up).max(v_extent(down));
    let max_y_ext = v_extent(left).max(v_extent(right));

    // 上臂
    match up {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = up.thickness(light_t, heavy_t);
            let bottom = (cy + max_y_ext).min(cell.bottom());
            window.paint_quad(fill(
                Bounds::from_corners(point(cx - t * 0.5, cell.top()), point(cx + t * 0.5, bottom)),
                ink,
            ));
        }
        Arm::Double => {
            let outer = (cy + max_y_ext).min(cell.bottom());
            let inner = (cy - max_y_ext).max(cell.top());
            let left_b = if left == Arm::Double { inner } else { outer };
            let right_b = if right == Arm::Double { inner } else { outer };
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cx - d_off - light_t * 0.5, cell.top()),
                    point(cx - d_off + light_t * 0.5, left_b),
                ),
                ink,
            ));
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cx + d_off - light_t * 0.5, cell.top()),
                    point(cx + d_off + light_t * 0.5, right_b),
                ),
                ink,
            ));
        }
    }

    // 下臂
    match down {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = down.thickness(light_t, heavy_t);
            let top = (cy - max_y_ext).max(cell.top());
            window.paint_quad(fill(
                Bounds::from_corners(point(cx - t * 0.5, top), point(cx + t * 0.5, cell.bottom())),
                ink,
            ));
        }
        Arm::Double => {
            let outer = (cy - max_y_ext).max(cell.top());
            let inner = (cy + max_y_ext).min(cell.bottom());
            let left_t = if left == Arm::Double { inner } else { outer };
            let right_t = if right == Arm::Double { inner } else { outer };
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cx - d_off - light_t * 0.5, left_t),
                    point(cx - d_off + light_t * 0.5, cell.bottom()),
                ),
                ink,
            ));
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cx + d_off - light_t * 0.5, right_t),
                    point(cx + d_off + light_t * 0.5, cell.bottom()),
                ),
                ink,
            ));
        }
    }

    // 左臂
    match left {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = left.thickness(light_t, heavy_t);
            let right_x = (cx + max_x_ext).min(cell.right());
            window.paint_quad(fill(
                Bounds::from_corners(point(cell.left(), cy - t * 0.5), point(right_x, cy + t * 0.5)),
                ink,
            ));
        }
        Arm::Double => {
            let outer = (cx + max_x_ext).min(cell.right());
            let inner = (cx - max_x_ext).max(cell.left());
            let top_r = if up == Arm::Double { inner } else { outer };
            let bot_r = if down == Arm::Double { inner } else { outer };
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cell.left(), cy - d_off - light_t * 0.5),
                    point(top_r, cy - d_off + light_t * 0.5),
                ),
                ink,
            ));
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(cell.left(), cy + d_off - light_t * 0.5),
                    point(bot_r, cy + d_off + light_t * 0.5),
                ),
                ink,
            ));
        }
    }

    // 右臂
    match right {
        Arm::None => {}
        Arm::Light | Arm::Heavy => {
            let t = right.thickness(light_t, heavy_t);
            let left_x = (cx - max_x_ext).max(cell.left());
            window.paint_quad(fill(
                Bounds::from_corners(point(left_x, cy - t * 0.5), point(cell.right(), cy + t * 0.5)),
                ink,
            ));
        }
        Arm::Double => {
            let outer = (cx - max_x_ext).max(cell.left());
            let inner = (cx + max_x_ext).min(cell.right());
            let top_l = if up == Arm::Double { inner } else { outer };
            let bot_l = if down == Arm::Double { inner } else { outer };
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(top_l, cy - d_off - light_t * 0.5),
                    point(cell.right(), cy - d_off + light_t * 0.5),
                ),
                ink,
            ));
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(bot_l, cy + d_off - light_t * 0.5),
                    point(cell.right(), cy + d_off + light_t * 0.5),
                ),
                ink,
            ));
        }
    }

    true
}

fn color_for_range(range: &Range<usize>, marks: &[(Range<usize>, HighlightStyle)], default: u32) -> u32 {
    for (mr, style) in marks {
        if mr.start < range.end && mr.end > range.start
            && let Some(c) = style.color
        {
            let rgba_color: gpui::Rgba = c.into();
            return ((rgba_color.r * 255.).round() as u32) << 16
                | ((rgba_color.g * 255.).round() as u32) << 8
                | ((rgba_color.b * 255.).round() as u32);
        }
    }
    default
}

struct BoxGridLayout {
    doc: GridDoc,
    cw: Pixels,
    ch: Pixels,
    font_size: Pixels,
}

struct BoxGridPrepaint {
    hitbox: Hitbox,
    layout: BoxGridLayout,
    hit_map: Arc<GridHitMap>,
    sel_rects: Vec<Bounds<Pixels>>,
}

struct BoxGridElement {
    id: ElementId,
    tab_id: u64,
    seg: SegId,
    raw_text: SharedString,
    mono: SharedString,
    marks: Vec<(Range<usize>, HighlightStyle)>,
    sel_range: Option<Range<usize>>,
    registry: VisibleRegistry,
    ui: Entity<Workspace>,
    p: Theme,
}

impl Element for BoxGridElement {
    type RequestLayoutState = BoxGridLayout;
    type PrepaintState = BoxGridPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let scale = (f32::from(window.rem_size()) / 16.).max(0.5);
        let (code_size, cell_height) = scaled_metrics(scale);
        let doc = build_grid(&self.raw_text);
        let mono_font = font(self.mono.clone());
        let font_id = window.text_system().resolve_font(&mono_font);
        let cw_f = window
            .text_system()
            .em_advance(font_id, px(code_size))
            .map(f32::from)
            .unwrap_or(code_size * 0.56)
            .max(7.2 * scale)
            .ceil();
        let cw = px(cw_f);
        let ch = px(cell_height);
        let w = cw * (doc.max_cols as f32);
        let h = ch * (doc.rows.len().max(1) as f32);

        let style = gpui::Style {
            size: gpui::Size {
                width: w.into(),
                height: h.into(),
            },
            min_size: gpui::Size {
                width: w.into(),
                height: h.into(),
            },
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (
            layout_id,
            BoxGridLayout {
                doc,
                cw,
                ch,
                font_size: px(code_size),
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hit_rows: Vec<GridHitRow> = layout
            .doc
            .rows
            .iter()
            .map(|r| GridHitRow {
                line_start: r.line_range.start,
                line_end: r.line_range.end,
                cols: r.cols,
                cells: r
                    .cells
                    .iter()
                    .map(|c| (c.col, c.width, c.src_range.clone()))
                    .collect(),
            })
            .collect();

        let hit_map = Arc::new(GridHitMap {
            bounds,
            cw: layout.cw,
            ch: layout.ch,
            text_len: self.raw_text.len(),
            rows: hit_rows,
        });

        self.registry.register(VisibleSeg {
            id: self.seg,
            geometry: SegGeometry::Grid(hit_map.clone()),
            bounds,
            len: self.raw_text.len(),
            text: self.raw_text.clone(),
        });

        let mut sel_rects = Vec::new();
        if let Some(sel) = &self.sel_range
            && sel.start < sel.end
        {
            for (row_ix, row) in layout.doc.rows.iter().enumerate() {
                let y = bounds.top() + layout.ch * (row_ix as f32);
                if row.cells.is_empty() {
                    if sel.start <= row.line_range.start && row.line_range.start < sel.end {
                        sel_rects.push(Bounds::new(
                            point(bounds.left(), y),
                            size(px(6.), layout.ch),
                        ));
                    }
                    continue;
                }
                let mut first_col = None;
                let mut last_end = None;
                for cell in &row.cells {
                    if let Some(r) = &cell.src_range
                        && r.start < sel.end
                        && r.end > sel.start
                    {
                        if first_col.is_none() {
                            first_col = Some(cell.col);
                        }
                        last_end = Some(cell.col + cell.width);
                    }
                }
                if let (Some(c0), Some(mut c1)) = (first_col, last_end) {
                    if sel.end > row.line_range.end {
                        c1 = c1.max(row.cols);
                    }
                    if c1 > c0 {
                        sel_rects.push(Bounds::new(
                            point(bounds.left() + layout.cw * (c0 as f32), y),
                            size(layout.cw * ((c1 - c0) as f32), layout.ch),
                        ));
                    }
                }
            }
        }

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        BoxGridPrepaint {
            hitbox,
            layout: BoxGridLayout {
                doc: layout.doc.clone(),
                cw: layout.cw,
                ch: layout.ch,
                font_size: layout.font_size,
            },
            hit_map,
            sel_rects,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sel_bg = rgba((self.p.blue << 8) | if self.p.light_surface() { 0x36 } else { 0x52 });
        for rect in &prepaint.sel_rects {
            window.paint_quad(fill(*rect, sel_bg));
        }

        let cw = prepaint.layout.cw;
        let ch = prepaint.layout.ch;
        let face = font(self.mono.clone());
        let border_ink = crate::settings::mix(self.p.text, self.p.bg, 24);
        let text_ink = self.p.text;

        for (row_ix, row) in prepaint.layout.doc.rows.iter().enumerate() {
            let y = bounds.top() + ch * (row_ix as f32);
            let mut i = 0usize;
            while i < row.cells.len() {
                let cell = &row.cells[i];
                if cell.text == " " {
                    i += 1;
                    continue;
                }
                if let Some(ch_char) = single_char(cell)
                    && ('\u{2500}'..='\u{259F}').contains(&ch_char)
                {
                    let ink = cell
                        .src_range
                        .as_ref()
                        .map_or(border_ink, |r| color_for_range(r, &self.marks, border_ink));
                    let cell_bounds = Bounds::new(
                        point(bounds.left() + cw * (cell.col as f32), y),
                        size(cw * (cell.width as f32), ch),
                    );
                    if paint_box_char(ch_char, cell_bounds, ink, window) {
                        i += 1;
                        continue;
                    }
                }

                // 连续的同色 ASCII 单元格合批为一次 shape_line，保持严格等宽 cw 锁格。
                if cell.width == 1 && cell.text.is_ascii() {
                    let start_col = cell.col;
                    let color = cell
                        .src_range
                        .as_ref()
                        .map_or(text_ink, |r| color_for_range(r, &self.marks, text_ink));
                    let mut run_text = String::new();
                    let mut end_col = start_col;
                    while i < row.cells.len() {
                        let cur = &row.cells[i];
                        if cur.width != 1 || !cur.text.is_ascii() || cur.col != end_col {
                            break;
                        }
                        if cur.text == " " {
                            run_text.push(' ');
                            end_col += 1;
                            i += 1;
                            continue;
                        }
                        let c_col = cur
                            .src_range
                            .as_ref()
                            .map_or(text_ink, |r| color_for_range(r, &self.marks, text_ink));
                        if c_col != color {
                            break;
                        }
                        run_text.push_str(&cur.text);
                        end_col += 1;
                        i += 1;
                    }
                    let trimmed = run_text.trim_end_matches(' ');
                    if !trimmed.is_empty() {
                        let run = TextRun {
                            font: face.clone(),
                            len: trimmed.len(),
                            color: rgb(color).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(
                            trimmed.to_owned().into(),
                            prepaint.layout.font_size,
                            &[run],
                            Some(cw),
                        );
                        let origin = point(bounds.left() + cw * (start_col as f32), y);
                        let _ = shaped.paint(origin, ch, gpui::TextAlign::Left, None, window, cx);
                    }
                    continue;
                }

                // 非 ASCII 或宽字形（中文 / ①②③④ / emoji）：居中落格并裁剪水平溢出。
                let color = cell
                    .src_range
                    .as_ref()
                    .map_or(text_ink, |r| color_for_range(r, &self.marks, text_ink));
                let run = TextRun {
                    font: face.clone(),
                    len: cell.text.len(),
                    color: rgb(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    cell.text.clone().into(),
                    prepaint.layout.font_size,
                    &[run],
                    None,
                );
                let cell_w = cw * (cell.width as f32);
                let cell_left = bounds.left() + cw * (cell.col as f32);
                let x_pad = ((cell_w - shaped.width()) * 0.5).max(px(0.));
                let mask = ContentMask {
                    bounds: Bounds::new(point(cell_left, y), size(cell_w, ch)),
                };
                let _ = window.with_content_mask(Some(mask), |window| {
                    shaped.paint(
                        point(cell_left + x_pad, y),
                        ch,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                });
                i += 1;
            }
        }

        if prepaint.hitbox.is_hovered(window) {
            window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
        }

        let hitbox = prepaint.hitbox.clone();
        let hit_map = prepaint.hit_map.clone();
        let ui = self.ui.clone();
        let raw_text = self.raw_text.clone();
        let tab_id = self.tab_id;
        let seg = self.seg;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox.is_hovered(window)
            {
                return;
            }
            cx.stop_propagation();
            let (Ok(ix) | Err(ix)) = hit_map.index_for_position(event.position);
            ui.update(cx, |ui, cx| {
                ui.chat_selection_down(
                    tab_id,
                    seg,
                    ix,
                    event.click_count,
                    event.modifiers.shift,
                    event.position,
                    None,
                    &raw_text,
                    window,
                    cx,
                );
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn box_grid_element(
    id: ElementId,
    tab_id: u64,
    view: &View,
    seg: SegId,
    raw_text: SharedString,
    language: &str,
    mono: SharedString,
    p: Theme,
    cx: &Context<Workspace>,
) -> gpui::AnyElement {
    let marks = highlight::code(&raw_text, language, p);
    let sel_range = view
        .selection
        .as_ref()
        .and_then(|s| s.range_for(seg, raw_text.len()));
    BoxGridElement {
        id,
        tab_id,
        seg,
        raw_text,
        mono,
        marks,
        sel_range,
        registry: view.selection_registry.clone(),
        ui: cx.entity(),
        p,
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cli::log::{Body, Item, Progress, Told},
        conversation::{
            feed::Snapshot,
            markdown,
            selection::{ChatPoint, ChatSelection, SelectMode, extract_selected_text},
            timeline,
        },
        settings::ProcessDensity,
    };
    use std::sync::Arc;

    fn render_grid_text(doc: &GridDoc) -> Vec<String> {
        doc.rows
            .iter()
            .map(|row| row.cells.iter().map(|c| c.text.as_str()).collect::<String>())
            .collect()
    }

    #[test]
    fn detects_box_drawing_characters() {
        assert!(has_box_drawing("┌───┐\n│ a │\n└───┘"));
        assert!(has_box_drawing("├── src/\n└── main.rs"));
        assert!(!has_box_drawing("fn main() { println!(\"hello\"); }"));
    }

    #[test]
    fn grapheme_width_handles_cjk_circled_digits_emoji_and_bullets() {
        assert_eq!(grapheme_cols("a"), 1);
        assert_eq!(grapheme_cols("│"), 1);
        assert_eq!(grapheme_cols("▎"), 1);
        assert_eq!(grapheme_cols("•"), 1);
        assert_eq!(grapheme_cols("←"), 1);
        assert_eq!(grapheme_cols("中"), 2);
        assert_eq!(grapheme_cols("①"), 2);
        assert_eq!(grapheme_cols("④"), 2);
        assert_eq!(grapheme_cols("✴"), 2);
        assert_eq!(grapheme_cols("✨"), 2);
    }

    #[test]
    fn aligns_image1_question_box_right_walls() {
        let raw = "\
┌─────────────────────────────────────────────────┐
│ • 你希望我接下来优先做什么?                 │
│                                                 │
│   ① 修复问题      ② 开发需求      ③ 分析代码    │
│                                                 │
│   ④ 手动输入：______________________      │
└─────────────────────────────────────────────────┘";
        let doc = build_grid(raw);
        let top_right = doc.rows[0].cells.last().unwrap().col;
        for row in &doc.rows {
            let last = row.cells.last().unwrap();
            assert_eq!(last.col, top_right, "row misaligned: {:?}", row.cells);
        }
        let lines = render_grid_text(&doc);
        assert!(lines[1].contains("• 你希望我接下来优先做什么?"));
        assert!(lines[3].contains("① 修复问题"));
        assert!(lines[5].contains("④ 手动输入：______________________"));
    }

    #[test]
    fn aligns_image2_box1_border_and_trailing_annotations() {
        let raw = "\
┌─────────────────────────┐
│ • ✴  ask 工具手动输入选项   x │  ← 12px 主标题 (完整空间)
│   CLI-Manager               │  ← 10px 淡色项目名 (仅多项目时显示)
└─────────────────────────┘";
        let doc = build_grid(raw);
        let wall_col = |row: &GridRow| {
            row.cells
                .iter()
                .rev()
                .find(|c| single_char(c).is_some_and(|ch| is_wall(ch) || is_top_right(ch) || is_bot_right(ch)))
                .unwrap()
                .col
        };
        let top_right = wall_col(&doc.rows[0]);
        assert_eq!(wall_col(&doc.rows[1]), top_right);
        assert_eq!(wall_col(&doc.rows[2]), top_right);
        assert_eq!(wall_col(&doc.rows[3]), top_right);

        let arrow_col = |row: &GridRow| {
            row.cells
                .iter()
                .find(|c| c.text == "←")
                .unwrap()
                .col
        };
        assert_eq!(arrow_col(&doc.rows[1]), arrow_col(&doc.rows[2]));
        assert!(arrow_col(&doc.rows[1]) > top_right);
    }

    #[test]
    fn aligns_image2_side_by_side_boxes_independently() {
        let raw = "\
┌───────────────────────────┐ ┌─────────────────────────────┐
│▎• ✴  Antigravity 对话列表  │ │▎• ✴  ask 工具手动输入选项  x │
└───────────────────────────┘ └─────────────────────────────┘";
        let doc = build_grid(raw);
        let top_spans = find_border_spans(&doc.rows[0], is_top_left, is_top_right);
        let bot_spans = find_border_spans(&doc.rows[2], is_bot_left, is_bot_right);
        let pairs = find_wall_pairs(&doc.rows[1], 2).unwrap();
        assert_eq!(top_spans.len(), 2);
        assert_eq!(bot_spans.len(), 2);

        for k in 0..2 {
            assert_eq!(top_spans[k].left_col, bot_spans[k].left_col);
            assert_eq!(top_spans[k].right_col, bot_spans[k].right_col);
            assert_eq!(
                doc.rows[1].cells[pairs[k].0].col,
                top_spans[k].left_col
            );
            assert_eq!(
                doc.rows[1].cells[pairs[k].1].col,
                top_spans[k].right_col
            );
        }
        assert!(top_spans[0].right_col < top_spans[1].left_col);
    }

    #[test]
    fn preserves_directory_trees_without_closing_right_walls() {
        let raw = "\
├── src/
│   ├── main.rs
│   └── lib.rs
└── Cargo.toml";
        let doc = build_grid(raw);
        assert_eq!(
            render_grid_text(&doc),
            vec!["├── src/", "│   ├── main.rs", "│   └── lib.rs", "└── Cargo.toml"]
        );
    }

    #[test]
    fn grid_hit_map_and_selection_copy_preserve_exact_source_bytes() {
        let raw = "┌────────┐\n│ 中文ab │\n└────────┘";
        let doc = build_grid(raw);
        let cw = px(8.);
        let ch = px(19.);
        let bounds = Bounds::new(point(px(10.), px(20.)), size(cw * 20., ch * 3.));
        let hit_rows = doc
            .rows
            .iter()
            .map(|r| GridHitRow {
                line_start: r.line_range.start,
                line_end: r.line_range.end,
                cols: r.cols,
                cells: r
                    .cells
                    .iter()
                    .map(|c| (c.col, c.width, c.src_range.clone()))
                    .collect(),
            })
            .collect();
        let map = GridHitMap {
            bounds,
            cw,
            ch,
            text_len: raw.len(),
            rows: hit_rows,
        };
        // 第二行（row 1）里 '中' 从第 2 列开始（col 0='│', col 1=' ', col 2..4='中'）。
        let hit_zh = map
            .index_for_position(point(px(10. + 2.2 * 8.), px(20. + 1.5 * 19.)))
            .unwrap();
        assert_eq!(hit_zh, raw.find('中').unwrap());

        // 通过对话选区抽取时仍返回完整原始代码块文本。
        let md = format!("```text\n{raw}\n```");
        let item = Arc::new(Item {
            id: 0,
            at: None,
            body: Body::Reply {
                text: md.clone(),
                blocks: markdown::parse(&md).into(),
                last: true,
                by: None,
            },
        });
        let rows = timeline::rows(std::slice::from_ref(&item));
        let snapshot = Snapshot {
            items: vec![item].into(),
            rows: rows.into(),
            rounds: Arc::from([]),
            tasks: Arc::from([]),
            progress: Progress::Idle,
            active: None,
            set: Told::default(),
            model: None,
            effort: None,
            usage: None,
            speed: None,
            last_turn_ms: None,
            sent: 0,
            limited: false,
            more: false,
        };
        let mut view = View::new();
        view.snapshot = Some(snapshot);
        view.selection = Some(ChatSelection {
            anchor: ChatPoint {
                seg: SegId::new(0, 0, 0, 0, 0),
                offset: 0,
            },
            anchor_end: None,
            head: ChatPoint {
                seg: SegId::new(0, 0, 0, 0, 0),
                offset: raw.len(),
            },
            press_pos: point(px(0.), px(0.)),
            dragging: false,
            active: true,
            mode: SelectMode::Char,
            pending_link: None,
        });
        let copied = extract_selected_text(&view, "图片", ProcessDensity::Standard).unwrap();
        assert_eq!(copied, raw);
    }

    #[test]
    fn box_grid_metrics_scale_with_ui_font_size_and_clamp_floor() {
        assert_eq!(scaled_metrics(1.0), (13., 19.));
        let (large_size, large_height) = scaled_metrics(18. / 13.);
        assert!(large_size > 13.);
        assert!(large_height > 19.);
        assert_eq!(scaled_metrics(0.1), scaled_metrics(0.5));
    }
}
