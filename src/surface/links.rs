//! Match only the token under the pointer. Screen coordinates include scrollback.
//! AI CLIs wrap long tokens themselves; see `joint` for when such a newline is undone.
use super::*;
use crate::wsl::Place;
use alacritty_terminal::{
    grid::Row,
    index::{Column, Line, Point as CellPoint},
    term::cell::Cell,
};
use gpui::{CursorStyle, DispatchPhase, Entity, Hitbox};
use std::path::{Path, PathBuf};
use url::Url;

mod path;

const LIMIT: usize = 4096;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target {
    Web(Url),
    File {
        path: PathBuf,
        line: Option<usize>,
        /// 按硬换行拼接时，指针所在行单独识别的结果。拼接后的文件不存在才使用。
        single: Option<(PathBuf, Option<usize>)>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub target: Target,
    start: CellPoint,
    end: CellPoint,
}

fn web_url(raw: &str) -> Option<Url> {
    let (scheme, rest) = raw.split_once("://")?;
    if raw.len() > LIMIT
        || !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || rest.starts_with('/')
        || raw.contains(|c| matches!(c, '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || raw.contains(char::is_control)
        || raw.contains(char::is_whitespace)
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
}

fn trim_end(text: &str) -> &str {
    let mut end = text.trim_end_matches(['.', ',', ';', ':', '!', '?', '*']);
    for (left, right) in [('(', ')'), ('[', ']'), ('{', '}')] {
        let extra = end
            .matches(right)
            .count()
            .saturating_sub(end.matches(left).count());
        for _ in 0..extra {
            if let Some(rest) = end.strip_suffix(right) {
                end = rest;
            } else {
                break;
            }
        }
    }
    end
}

/// `cwd` 为空表示输出来自另一台机器，其中的路径不能当成本机文件，只识别网页链接。
fn resolve(
    term: &Term<impl EventListener>,
    mut at: CellPoint,
    cwd: Option<&Path>,
    wsl: Option<&Place>,
) -> Option<Link> {
    let cell = &term.grid()[at];
    if cell.flags.contains(Flags::WIDE_CHAR_SPACER) && at.column.0 > 0 {
        at.column.0 -= 1;
    }
    let cell = &term.grid()[at];
    if cell.flags.contains(Flags::HIDDEN) {
        return None;
    }
    let explicit = cell.hyperlink().is_some();
    let link = web(term, at);
    let Some(cwd) = cwd else {
        return link.filter(|link| matches!(link.target, Target::Web(_)));
    };
    link.or_else(|| (!explicit).then(|| file(term, at, cwd, wsl)).flatten())
}

fn soft_wrapped(term: &Term<impl EventListener>, line: Line) -> bool {
    term.grid()[line][term.last_column()]
        .flags
        .contains(Flags::WRAPLINE)
}

/// 本行与下一行相接时，返回本行末格和下一行首格的列号。
///
/// Claude Code、Codex 等会自行断开长链接并补缩进，终端不会留下软换行标记。
/// 只有形状符合这种断行才拼接，没有缩进的下一行一律视为独立输出。
fn joint(term: &Term<impl EventListener>, line: Line) -> Option<(Column, Column)> {
    let last = term.last_column();
    if line >= term.bottommost_line() {
        return None;
    }
    if soft_wrapped(term, line) {
        return Some((last, Column(0)));
    }
    let row: &Row<Cell> = &term.grid()[line];
    let next: &Row<Cell> = &term.grid()[line + 1];
    let blank = |cell: &Cell| cell.c == ' ' && !cell.flags.contains(Flags::WIDE_CHAR_SPACER);
    let mut columns = (0..term.columns()).map(Column);
    let indent = columns.clone().find(|&c| !blank(&row[c]))?;
    let tail = columns.clone().rfind(|&c| !blank(&row[c]))?;
    let head = columns.find(|&c| !blank(&next[c]))?;
    let (from, to) = (row[tail].hyperlink(), next[head].hyperlink());
    if from.is_some() || to.is_some() {
        // 没有 id 的 OSC 8 每次都是新链接，相等说明 CLI 声明了它们是同一个。
        return (from == to).then_some((tail, head));
    }
    let word: String = (head.0..term.columns())
        .map(|c| next[Column(c)].c)
        .take_while(|c| !c.is_whitespace())
        .collect();
    // 宽字符放不下时，最后一列会空出来。
    let full = tail == last || (tail + 1 == last && next[head].flags.contains(Flags::WIDE_CHAR));
    // Codex 只在 `-` 和 `/` 后断行，此时下一段一定放不进本行剩余的位置。
    let part = word.find(['-', '/']).map_or(word.as_str(), |i| &word[..=i]);
    let broken =
        matches!(row[tail].c, '-' | '/') && tail.0 + 1 + part.chars().count() > term.columns();
    let token = (0..tail.0)
        .rev()
        .find(|&c| blank(&row[Column(c)]))
        .map_or(0, |c| c + 1);
    let frame = |c: char| ('\u{2500}'..='\u{259f}').contains(&c);
    if !(full || broken)
        || head.0 == 0
        || head < indent
        || head.0 > token
        || frame(row[tail].c)
        || frame(next[head].c)
    {
        return None;
    }
    (!path::starts_item(&word)).then_some((tail, head))
}

/// 路径可以含空格，因此先还原整行，再从指针处判断边界。
fn file(
    term: &Term<impl EventListener>,
    at: CellPoint,
    cwd: &Path,
    wsl: Option<&Place>,
) -> Option<Link> {
    let single = file_in(term, at, cwd, wsl, false);
    let Some(mut joined) = file_in(term, at, cwd, wsl, true) else {
        return single;
    };
    if let Target::File { single: other, .. } = &mut joined.target
        && let Some(Link {
            target: Target::File { path, line, .. },
            start,
            end,
        }) = single
        && (start, end) != (joined.start, joined.end)
    {
        *other = Some((path, line));
    }
    Some(joined)
}

fn file_in(
    term: &Term<impl EventListener>,
    at: CellPoint,
    cwd: &Path,
    wsl: Option<&Place>,
    hard: bool,
) -> Option<Link> {
    let grid = term.grid();
    let last = term.last_column();
    let joint = |line| joint(term, line).filter(|_| hard || soft_wrapped(term, line));
    let rows = (LIMIT / term.columns()).max(1) as i32;
    let mut first = at.line;
    while first > term.topmost_line() && at.line - first < rows && joint(first - 1).is_some() {
        first -= 1;
    }
    let mut end = at.line;
    while end < term.bottommost_line() && end - at.line < rows && joint(end).is_some() {
        end += 1;
    }
    let mut text = String::new();
    let mut cells = Vec::new();
    let mut pointer = None;
    let mut line = first;
    let mut head = Column(0);
    while line <= end {
        let (tail, next) = (line < end)
            .then(|| joint(line))
            .flatten()
            .unwrap_or((last, Column(0)));
        for column in head.0..=tail.0 {
            let p = CellPoint::new(line, Column(column));
            let cell = &grid[p];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            if p == at {
                pointer = Some(text.len());
            }
            cells.push((text.len(), p));
            if cell.flags.contains(Flags::HIDDEN) || cell.hyperlink().is_some() {
                text.push('\0');
                continue;
            }
            text.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
        }
        line += 1;
        head = next;
    }
    let found = path::find(&text, pointer?, cwd, wsl)?;
    let start = cells.iter().find(|(i, _)| *i == found.range.start)?.1;
    let end = cells.iter().rfind(|(i, _)| *i < found.range.end)?.1;
    Some(Link {
        target: Target::File {
            path: found.path,
            line: found.line,
            single: None,
        },
        start,
        end,
    })
}

fn web(term: &Term<impl EventListener>, at: CellPoint) -> Option<Link> {
    let grid = term.grid();
    let osc = grid[at].hyperlink();
    let belongs = |p: CellPoint| {
        let cell: &Cell = &grid[p];
        if cell.flags.contains(Flags::HIDDEN) || cell.hyperlink() != osc {
            return false;
        }
        osc.is_some()
            || cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            || !(cell.c.is_whitespace()
                || cell.c.is_control()
                || "<>\"'`“”‘’《》【】（），。！？、；：".contains(cell.c))
    };
    if !belongs(at) {
        return None;
    }
    let mut start = at;
    let mut end;
    let mut count = 1;
    let mut possible_url = matches!(grid[at].c, 'h' | 'H');
    loop {
        let left = (start.column.0 > 0)
            .then(|| CellPoint::new(start.line, start.column - 1))
            .filter(|&p| belongs(p));
        let Some(prev) = left.or_else(|| {
            let line = (start.line > term.topmost_line()).then(|| start.line - 1)?;
            let (tail, head) = joint(term, line)?;
            (head == start.column)
                .then(|| CellPoint::new(line, tail))
                .filter(|&p| belongs(p))
        }) else {
            break;
        };
        start = prev;
        possible_url |= matches!(grid[start].c, 'h' | 'H');
        count += 1;
        if count > LIMIT {
            return None;
        }
    }
    // Moving across ordinary output should not allocate or scan the rest of the line.
    if osc.is_none() && !possible_url {
        return None;
    }
    let mut run = vec![start];
    end = start;
    loop {
        let right = (end.column < term.last_column())
            .then(|| CellPoint::new(end.line, end.column + 1))
            .filter(|&p| belongs(p));
        let Some(next) = right.or_else(|| {
            let (tail, head) = joint(term, end.line)?;
            (tail == end.column)
                .then(|| CellPoint::new(end.line + 1, head))
                .filter(|&p| belongs(p))
        }) else {
            break;
        };
        end = next;
        run.push(end);
        if run.len() > LIMIT {
            return None;
        }
    }
    // An explicit OSC 8 target takes precedence, even if the label looks like another URL.
    if let Some(link) = osc {
        let target = web_url(link.uri()).map(Target::Web).or_else(|| {
            path::from_uri(link.uri()).map(|(path, line)| Target::File {
                path,
                line,
                single: None,
            })
        })?;
        return Some(Link { target, start, end });
    }
    let mut text = String::new();
    let mut cells = Vec::new();
    for p in run {
        let cell = &grid[p];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        cells.push((text.len(), p));
        text.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            text.extend(extra);
        }
    }
    let lower = text.to_ascii_lowercase();
    let from = lower
        .find("http")
        .filter(|&i| i == 0 || !lower.as_bytes()[i - 1].is_ascii_alphanumeric())?;
    let raw = trim_end(&text[from..]);
    let url = web_url(raw)?;
    let start = cells.iter().find(|(i, _)| *i == from)?.1;
    let end = cells.iter().rfind(|(i, _)| *i < from + raw.len())?.1;
    (start..=end).contains(&at).then_some(Link {
        target: Target::Web(url),
        start,
        end,
    })
}

pub(super) fn at(
    term: &Term<impl EventListener>,
    geo: &Geometry,
    pos: Point<Pixels>,
    cwd: Option<&Path>,
    wsl: Option<&Place>,
) -> Option<Link> {
    if !geo.bounds.contains(&pos) {
        return None;
    }
    let (col, row, _) = geo.hit(pos);
    if col >= term.columns() || row >= term.screen_lines() || !geo.cells(col, row, 1).contains(&pos)
    {
        return None;
    }
    resolve(
        term,
        CellPoint::new(
            Line(row as i32 - term.grid().display_offset() as i32),
            Column(col),
        ),
        cwd,
        wsl,
    )
}

impl Workspace {
    pub(super) fn terminal_link(&self, id: u64, pos: Point<Pixels>) -> Option<Link> {
        let tab = self.tab(id)?;
        let session = tab.session()?;
        at(
            &session.term.lock(),
            tab.geometry.as_ref()?,
            pos,
            (!tab.is_remote()).then_some(session.cwd.as_path()),
            session.wsl.as_ref(),
        )
    }

    pub(super) fn open_terminal_link(&mut self, id: u64, link: Link, cx: &mut Context<Self>) {
        match link.target {
            Target::Web(url) => cx.open_url(url.as_str()),
            Target::File { path, line, single } => {
                let targets = std::iter::once((path, line)).chain(single).collect();
                self.open_terminal_path(id, targets, cx);
            }
        }
    }
}

pub(super) fn shortcut(mods: Modifiers) -> bool {
    !mods.shift && !mods.alt && (mods.control || (cfg!(target_os = "macos") && mods.platform))
}

#[derive(Debug)]
pub(crate) struct Gesture {
    pub(super) id: u64,
    pub(super) link: Option<(Point<Pixels>, Link)>,
}

impl Gesture {
    pub(super) fn moved(&mut self, pos: Point<Pixels>) {
        if let Some((origin, _)) = &self.link
            && ((pos.x - origin.x).abs() > px(3.) || (pos.y - origin.y).abs() > px(3.))
        {
            self.link = None;
        }
    }
}

#[derive(Default)]
pub(super) struct Highlight {
    lines: Vec<Bounds<Pixels>>,
    badge: Option<Point<Pixels>>,
}

pub(super) fn highlight(
    term: &Term<impl EventListener>,
    geo: &Geometry,
    pos: Point<Pixels>,
    cwd: Option<&Path>,
    wsl: Option<&Place>,
) -> Highlight {
    let Some(link) = at(term, geo, pos, cwd, wsl) else {
        return Highlight::default();
    };
    let offset = term.grid().display_offset() as i32;
    let first = link.start.line.0 + offset;
    let last = link.end.line.0 + offset;
    let wide = usize::from(term.grid()[link.end].flags.contains(Flags::WIDE_CHAR));
    let lines = (first.max(0)..=last.min(term.screen_lines() as i32 - 1))
        .map(|row| {
            let line = Line(row - offset);
            // 硬换行两侧的空白和缩进不属于链接。
            let col = if row == first {
                link.start.column.0
            } else {
                joint(term, line - 1).map_or(0, |(_, head)| head.0)
            };
            let end = if row == last {
                link.end.column.0 + 1 + wide
            } else {
                joint(term, line).map_or(term.columns(), |(tail, _)| tail.0 + 1)
            };
            geo.cells(col, row as usize, end - col)
        })
        .collect();
    // Use free cells next to the text, never cover a character on a crowded line.
    let width = (19. / geo.cw).ceil() as usize;
    let badge = [
        (first, link.start.column.0.checked_sub(width)),
        (last, Some(link.end.column.0 + 1 + wide)),
    ]
    .into_iter()
    .find_map(|(row, col)| {
        let col = col?;
        if row < 0 || row >= term.screen_lines() as i32 || col + width > term.columns() {
            return None;
        }
        let line = &term.grid()[Line(row - offset)];
        (col..col + width)
            .all(|i| {
                let cell = &line[Column(i)];
                cell.c == ' ' && !cell.flags.contains(Flags::WIDE_CHAR_SPACER)
            })
            .then(|| geo.cells(col, row as usize, width).center() - point(px(8.), px(8.)))
    });
    Highlight { lines, badge }
}

pub(super) fn paint(
    view: Entity<Workspace>,
    id: u64,
    hit: Hitbox,
    highlight: Highlight,
    geo: &Geometry,
    window: &mut Window,
    cx: &App,
) {
    let Highlight { lines, badge } = highlight;
    let hovered = !lines.is_empty() && hit.is_hovered(window);
    if hovered {
        let color = geo.palette.foreground;
        window.set_cursor_style(CursorStyle::PointingHand, &hit);
        for rect in &lines {
            window.paint_quad(fill(
                Bounds::new(
                    point(rect.left(), rect.bottom() - px(1.)),
                    size(rect.size.width, px(1.)),
                ),
                rgb(color),
            ));
        }
        // Paint only: the badge must not intercept the terminal's mouse events.
        if let Some(origin) = badge {
            window.paint_quad(
                fill(
                    Bounds::new(origin, size(px(16.), px(16.))),
                    rgb(geo.palette.background),
                )
                .corner_radii(px(5.))
                .border_widths(px(1.))
                .border_color(gpui::rgba(color << 8 | 0x52)),
            );
            let _ = window.paint_svg(
                Bounds::new(origin + point(px(2.), px(2.)), size(px(12.), px(12.))),
                "tree/Link2".into(),
                None,
                Default::default(),
                rgb(color).into(),
                cx,
            );
        }
    }
    // Refresh only on entering/leaving a link, not on every pixel of motion.
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || e.pressed_button.is_some() || cx.has_active_drag() {
            return;
        }
        let inside = hit.is_hovered(window);
        if hovered {
            if !inside || !lines.iter().any(|rect| rect.contains(&e.position)) {
                window.refresh();
            }
        } else if inside && view.read(cx).terminal_link(id, e.position).is_some() {
            window.refresh();
        }
    });
}
