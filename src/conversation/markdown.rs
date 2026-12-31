//! 对话模式专用 Markdown 解析与渲染器：排版层级、行内代码/按键胶囊、文件引用智能识别、
//! GFM 提示块、安全 HTML（换行/折叠块/上下标）、Diff 着色、Mermaid 图表与跨块划选高亮。
use super::{
    Fold, View,
    file_index::{self, FileIndex},
    mermaid,
    selection::{ChatSelection, SegGeometry, SegId, VisibleRegistry, VisibleSeg, range_rects},
};
use crate::{
    style::*,
    terminal_view::markdown::{highlight, math},
    workspace::Workspace,
};
use gpui::{
    AnyElement, AnyTooltip, App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Div,
    Edges, Element, ElementId, Entity, FontStyle, FontWeight, GlobalElementId, HighlightStyle,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, SharedString, Stateful, StrikethroughStyle, StyledText,
    TextLayout, UnderlineStyle, Window, div, fill, point, prelude::*, px, rgb, rgba, size,
};
use percent_encoding::percent_decode_str;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Duration,
};
use unicode_width::UnicodeWidthStr;

const MAX_BYTES: usize = 256 * 1024;
const MAX_BLOCKS: usize = 512;
const MAX_EVENTS: usize = 32 * 1024;
const MAX_LINKS: usize = 2048;
const MAX_URL_BYTES: usize = 4096;
const MAX_FORMULAS: usize = 64;
const MAX_HTML_DEPTH: usize = 4;
const NBSP: &str = "\u{00A0}";
const ICON_PAD: &str = "\u{00A0}\u{00A0}";
const TOOLTIP_DELAY: Duration = Duration::from_millis(450);

const BODY_SIZE: f32 = 14.;
const BODY_LINE: f32 = 22.5;
const CODE_SIZE: f32 = 13.;
const CODE_LINE: f32 = 20.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl From<BlockQuoteKind> for CalloutKind {
    fn from(kind: BlockQuoteKind) -> Self {
        match kind {
            BlockQuoteKind::Note => Self::Note,
            BlockQuoteKind::Tip => Self::Tip,
            BlockQuoteKind::Important => Self::Important,
            BlockQuoteKind::Warning => Self::Warning,
            BlockQuoteKind::Caution => Self::Caution,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LinkTarget {
    External(String),
    File {
        raw: String,
        icon_name: String,
        line: Option<usize>,
        is_dir: bool,
    },
}

impl LinkTarget {
    fn is_file(&self) -> bool {
        matches!(self, Self::File { .. })
    }

    fn tip_text(&self) -> String {
        match self {
            Self::External(url) => url.clone(),
            Self::File { raw, line, .. } => match line {
                Some(line) => format!("{raw}:{line}"),
                None => raw.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LinkSpan {
    pub range: Range<usize>,
    pub icon_prefix: Option<Range<usize>>,
    pub target: LinkTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FormulaSpan {
    pub range: Range<usize>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ScriptSpan {
    pub range: Range<usize>,
    pub text: String,
    pub sup: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CodeSpan {
    pill: Range<usize>,
    code: Range<usize>,
    style: SpanStyle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SpanStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    link: bool,
    file_link: bool,
    code_ink: bool,
    kbd: bool,
}

impl SpanStyle {
    fn is_plain(self) -> bool {
        self == Self::default()
    }
}

#[derive(Clone, Copy, Default)]
struct StyleStackState {
    bold: usize,
    italic: usize,
    strike: usize,
    kbd: usize,
    link: bool,
    file_link: bool,
}

impl StyleStackState {
    fn to_span(self, code_ink: bool) -> SpanStyle {
        SpanStyle {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            link: self.link,
            file_link: self.file_link,
            code_ink,
            kbd: self.kbd > 0 && !code_ink,
        }
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct RichText {
    pub(super) display: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
    code_pills: Vec<Range<usize>>,
    kbd_pills: Vec<Range<usize>>,
    code_runs: Vec<Range<usize>>,
    code_spans: Vec<CodeSpan>,
    links: Vec<LinkSpan>,
    pub(super) formulas: Vec<FormulaSpan>,
    scripts: Vec<ScriptSpan>,
    skip_copy: Vec<Range<usize>>,
}

#[derive(Clone)]
pub(super) enum RichPiece {
    Text(RichText),
    Formula(String),
    Script { text: String, sup: bool },
    Break,
}

fn push_split_lines(part: RichText, out: &mut Vec<RichPiece>) {
    if !part.display.contains('\n') {
        if !part.display.is_empty() {
            out.push(RichPiece::Text(part));
        }
        return;
    }
    let mut start = 0usize;
    while let Some(rel_nl) = part.display[start..].find('\n') {
        let nl = start + rel_nl;
        if start < nl {
            out.push(RichPiece::Text(part.slice_piece(start..nl)));
        }
        out.push(RichPiece::Break);
        start = nl + 1;
    }
    if start < part.display.len() {
        out.push(RichPiece::Text(part.slice_piece(start..part.display.len())));
    }
}

fn rebase_ranges(ranges: &[Range<usize>], slice: Range<usize>) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter_map(|r| {
            let s = r.start.max(slice.start);
            let e = r.end.min(slice.end);
            (s < e).then(|| (s - slice.start)..(e - slice.start))
        })
        .collect()
}

impl RichText {
    fn push(&mut self, value: &str, style: SpanStyle) {
        if value.is_empty() {
            return;
        }
        let start = self.display.len();
        self.display.push_str(value);
        if !style.is_plain() {
            self.spans.push((start..self.display.len(), style));
        }
    }

    fn push_skip(&mut self, value: &str) -> Range<usize> {
        let start = self.display.len();
        self.display.push_str(value);
        let range = start..self.display.len();
        self.skip_copy.push(range.clone());
        range
    }

    fn push_code(&mut self, value: &str, state: StyleStackState) {
        if state.file_link {
            // 文件链接内的反引号只保留文本样式，不套灰底胶囊，与 AGY 对齐。
            self.push(value, state.to_span(false));
            return;
        }
        if state.kbd > 0 {
            self.push(value, state.to_span(false));
            return;
        }
        let pill_start = self.display.len();
        self.push_skip(NBSP);
        let code_start = self.display.len();
        self.push(value, state.to_span(true));
        let code_end = self.display.len();
        self.push_skip(NBSP);
        let pill_end = self.display.len();
        let pill = pill_start..pill_end;
        self.code_pills.push(pill.clone());
        if code_start < code_end {
            let code = code_start..code_end;
            self.code_runs.push(code.clone());
            if !state.link {
                self.code_spans.push(CodeSpan {
                    pill,
                    code,
                    style: state.to_span(false),
                });
            }
        }
    }

    /// 剥离行内代码/按键胶囊前后填充的 NBSP 与文件图标占位，只保留真实可读文本。
    pub(crate) fn copy_slice(&self, range: Range<usize>) -> String {
        let lo = self
            .display
            .floor_char_boundary(range.start.min(self.display.len()));
        let hi = self
            .display
            .ceil_char_boundary(range.end.min(self.display.len()));
        if lo >= hi {
            return String::new();
        }
        if self.skip_copy.is_empty() {
            return self.display[lo..hi].to_owned();
        }
        let mut out = String::with_capacity(hi - lo);
        let mut cursor = lo;
        for skip in &self.skip_copy {
            if skip.end <= cursor {
                continue;
            }
            if skip.start >= hi {
                break;
            }
            if cursor < skip.start {
                out.push_str(&self.display[cursor..skip.start]);
            }
            cursor = skip.end.min(hi);
        }
        if cursor < hi {
            out.push_str(&self.display[cursor..hi]);
        }
        out
    }

    fn slice_piece(&self, slice: Range<usize>) -> Self {
        let lo = self
            .display
            .floor_char_boundary(slice.start.min(self.display.len()));
        let hi = self
            .display
            .ceil_char_boundary(slice.end.min(self.display.len()));
        let slice = lo..hi;
        let spans = self
            .spans
            .iter()
            .filter_map(|(r, style)| {
                let s = r.start.max(slice.start);
                let e = r.end.min(slice.end);
                (s < e).then(|| ((s - slice.start)..(e - slice.start), *style))
            })
            .collect();
        let code_spans = self
            .code_spans
            .iter()
            .filter_map(|cs| {
                let ps = cs.pill.start.max(slice.start);
                let pe = cs.pill.end.min(slice.end);
                let cs_s = cs.code.start.max(slice.start);
                let cs_e = cs.code.end.min(slice.end);
                (ps < pe && cs_s < cs_e).then(|| CodeSpan {
                    pill: (ps - slice.start)..(pe - slice.start),
                    code: (cs_s - slice.start)..(cs_e - slice.start),
                    style: cs.style,
                })
            })
            .collect();
        let links = self
            .links
            .iter()
            .filter_map(|link| {
                let s = link.range.start.max(slice.start);
                let e = link.range.end.min(slice.end);
                if s >= e {
                    return None;
                }
                let icon_prefix = link.icon_prefix.as_ref().and_then(|p| {
                    let ps = p.start.max(slice.start);
                    let pe = p.end.min(slice.end);
                    (ps < pe).then(|| (ps - slice.start)..(pe - slice.start))
                });
                Some(LinkSpan {
                    range: (s - slice.start)..(e - slice.start),
                    icon_prefix,
                    target: link.target.clone(),
                })
            })
            .collect();
        Self {
            display: self.display[slice.clone()].to_owned(),
            spans,
            code_pills: rebase_ranges(&self.code_pills, slice.clone()),
            kbd_pills: rebase_ranges(&self.kbd_pills, slice.clone()),
            code_runs: rebase_ranges(&self.code_runs, slice.clone()),
            code_spans,
            links,
            formulas: Vec::new(),
            scripts: Vec::new(),
            skip_copy: rebase_ranges(&self.skip_copy, slice),
        }
    }

    pub(super) fn has_flow_widgets(&self) -> bool {
        !self.formulas.is_empty() || !self.scripts.is_empty()
    }

    pub(super) fn pieces(&self) -> Vec<RichPiece> {
        if !self.has_flow_widgets() {
            return vec![RichPiece::Text(self.clone())];
        }
        enum Token {
            Formula(Range<usize>, String),
            Script(Range<usize>, String, bool),
        }
        impl Token {
            fn start(&self) -> usize {
                match self {
                    Self::Formula(r, _) | Self::Script(r, _, _) => r.start,
                }
            }
        }
        let mut tokens = Vec::with_capacity(self.formulas.len() + self.scripts.len());
        for f in &self.formulas {
            tokens.push(Token::Formula(f.range.clone(), f.source.clone()));
        }
        for s in &self.scripts {
            tokens.push(Token::Script(s.range.clone(), s.text.clone(), s.sup));
        }
        tokens.sort_by_key(Token::start);

        let mut out = Vec::with_capacity(tokens.len() * 2 + 1);
        let mut cursor = 0usize;
        for tok in tokens {
            let (range, piece) = match tok {
                Token::Formula(r, s) => (r, RichPiece::Formula(s)),
                Token::Script(r, s, sup) => (r, RichPiece::Script { text: s, sup }),
            };
            let start = range.start.min(self.display.len());
            if cursor < start {
                push_split_lines(self.slice_piece(cursor..start), &mut out);
            }
            out.push(piece);
            cursor = cursor.max(range.end.min(self.display.len()));
        }
        if cursor < self.display.len() {
            push_split_lines(self.slice_piece(cursor..self.display.len()), &mut out);
        }
        out
    }

    /// 构造严格有序、互不重叠、且与 `code_runs` 及图标占位边界对齐的高亮段。
    /// GPUI 的 `apply_font_family_overrides` 仅对完整落在 override 范围内的 `TextRun` 生效。
    fn build_highlights(&self, base_bold: bool, p: Theme) -> Vec<(Range<usize>, HighlightStyle)> {
        let has_icon = self.links.iter().any(|l| l.icon_prefix.is_some());
        if self.spans.is_empty() && self.code_runs.is_empty() && !has_icon {
            return Vec::new();
        }
        let len = self.display.len();
        let mut points = Vec::with_capacity(self.spans.len() * 2 + self.code_runs.len() * 2 + 4);
        for (r, _) in &self.spans {
            if r.start < r.end && r.end <= len {
                points.push(r.start);
                points.push(r.end);
            }
        }
        for r in &self.code_runs {
            if r.start < r.end && r.end <= len {
                points.push(r.start);
                points.push(r.end);
            }
        }
        for link in &self.links {
            if let Some(r) = &link.icon_prefix
                && r.start < r.end
                && r.end <= len
            {
                points.push(r.start);
                points.push(r.end);
            }
        }
        points.sort_unstable();
        points.dedup();
        if points.len() < 2 {
            return Vec::new();
        }

        let code_color = inline_code_color(p);
        let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for win in points.windows(2) {
            let (a, b) = (win[0], win[1]);
            if a >= b {
                continue;
            }
            let in_mono = self.code_runs.iter().any(|r| r.start <= a && b <= r.end)
                || self
                    .links
                    .iter()
                    .filter_map(|l| l.icon_prefix.as_ref())
                    .any(|r| r.start <= a && b <= r.end);
            let mut merged = SpanStyle::default();
            let mut any = in_mono;
            for (r, st) in &self.spans {
                if r.start <= a && b <= r.end {
                    any = true;
                    merged.bold |= st.bold;
                    merged.italic |= st.italic;
                    merged.strike |= st.strike;
                    merged.link |= st.link;
                    merged.file_link |= st.file_link;
                    merged.code_ink |= st.code_ink;
                    merged.kbd |= st.kbd;
                }
            }
            if !any {
                continue;
            }
            let color = if merged.link {
                Some(rgb(p.blue).into())
            } else if merged.code_ink {
                Some(rgb(code_color).into())
            } else if merged.kbd {
                Some(rgb(p.text).into())
            } else {
                None
            };
            let font_weight = if merged.bold || base_bold {
                Some(FontWeight::SEMIBOLD)
            } else if merged.file_link || merged.kbd {
                Some(FontWeight::MEDIUM)
            } else {
                None
            };
            let underline = (merged.link && !merged.file_link).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(rgba((p.blue << 8) | 0x88).into()),
                wavy: false,
            });
            let style = HighlightStyle {
                color,
                font_weight,
                font_style: merged.italic.then_some(FontStyle::Italic),
                strikethrough: merged.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
                underline,
                ..Default::default()
            };
            if style != HighlightStyle::default() || in_mono {
                out.push((a..b, style));
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ListMarker {
    Bullet(usize),
    Ordered(String),
    Task(bool),
}

#[derive(Clone, Debug)]
pub(crate) enum BlockKind {
    Paragraph,
    Heading(u8),
    Code {
        language: String,
        raw: String,
    },
    DisplayMath {
        source: String,
    },
    Callout {
        kind: CalloutKind,
        body: Vec<Block>,
    },
    Details {
        summary: RichText,
        default_open: bool,
        body: Vec<Block>,
    },
    TableHead,
    TableRow,
    Rule,
}

impl Default for BlockKind {
    fn default() -> Self {
        Self::Paragraph
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Block {
    truncated: bool,
    kind: BlockKind,
    rich: RichText,
    cells: Vec<RichText>,
    alignments: Vec<Alignment>,
    marker: Option<ListMarker>,
    indent: usize,
    continuation: bool,
    quote: usize,
}

pub(crate) fn is_windows_drive_path(text: &str) -> bool {
    matches!(
        text.as_bytes(),
        [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic()
    )
}

fn decode_percent(s: &str) -> Option<String> {
    for (i, _) in s.match_indices('%') {
        if !s
            .as_bytes()
            .get(i + 1..i + 3)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    let decoded = percent_decode_str(s).decode_utf8().ok()?;
    (!decoded.contains(char::is_control)).then(|| decoded.into_owned())
}

fn parse_line_fragment(frag: &str) -> Option<usize> {
    let trimmed = frag.trim();
    let rest = trimmed.strip_prefix(['L', 'l']).unwrap_or(trimmed);
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<usize>().ok().filter(|&n| n > 0)
}

fn split_line_suffix(path: &str) -> Option<(String, Option<usize>)> {
    let skip = if is_windows_drive_path(path) { 2 } else { 0 };
    let Some(colon) = path[skip..].find(':').map(|i| i + skip) else {
        return Some((path.to_owned(), None));
    };
    let rest = &path[colon + 1..];
    let digits_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let line = rest[..digits_end]
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)?;
    let tail = &rest[digits_end..];
    if !tail.is_empty()
        && !tail
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '-'))
    {
        return None;
    }
    Some((path[..colon].to_owned(), Some(line)))
}

fn icon_name_for_path(raw: &str) -> String {
    raw.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(raw)
        .to_owned()
}

pub(super) fn classify_link(href: &str) -> Option<LinkTarget> {
    let href = href.trim();
    if href.is_empty()
        || href.len() > MAX_URL_BYTES
        || href.chars().any(char::is_control)
        || href.starts_with('#')
        || href.starts_with('?')
        || href.starts_with("//")
        || href.starts_with("\\\\")
    {
        return None;
    }

    if !is_windows_drive_path(href)
        && let Ok(parsed) = url::Url::parse(href)
    {
        match parsed.scheme() {
            "http" | "https" | "mailto" => {
                return Some(LinkTarget::External(parsed.to_string()));
            }
            "file" => {
                if !matches!(parsed.host_str(), None | Some("") | Some("localhost")) {
                    return None;
                }
                let line = parsed.fragment().and_then(parse_line_fragment);
                let raw = match parsed.to_file_path() {
                    Ok(path) => path.to_string_lossy().into_owned(),
                    Err(()) => {
                        let decoded = decode_percent(parsed.path())?;
                        let trimmed = decoded
                            .strip_prefix('/')
                            .filter(|s| is_windows_drive_path(s))
                            .unwrap_or(&decoded);
                        trimmed.to_owned()
                    }
                };
                if raw.is_empty()
                    || raw.chars().any(char::is_control)
                    || raw.contains(['*', '?', '|', '<', '>', '"'])
                {
                    return None;
                }
                let icon_name = icon_name_for_path(&raw);
                let is_dir = raw.ends_with(['/', '\\']);
                return Some(LinkTarget::File {
                    raw,
                    icon_name,
                    line,
                    is_dir,
                });
            }
            "vscode" | "vscode-insiders" | "cursor" => {
                if parsed.host_str() != Some("file") {
                    return None;
                }
                let decoded = decode_percent(parsed.path())?;
                let trimmed = decoded
                    .strip_prefix('/')
                    .filter(|s| is_windows_drive_path(s))
                    .unwrap_or(&decoded);
                let (raw, colon_line) = split_line_suffix(trimmed)?;
                let frag_line = parsed.fragment().and_then(parse_line_fragment);
                if raw.is_empty()
                    || raw.starts_with("//")
                    || raw.starts_with("\\\\")
                    || raw.chars().any(char::is_control)
                    || raw.contains(['*', '?', '|', '<', '>', '"'])
                {
                    return None;
                }
                let icon_name = icon_name_for_path(&raw);
                let is_dir = raw.ends_with(['/', '\\']);
                return Some(LinkTarget::File {
                    raw,
                    icon_name,
                    line: frag_line.or(colon_line),
                    is_dir,
                });
            }
            _ => return None,
        }
    }

    let (path_part, frag) = href.split_once('#').unwrap_or((href, ""));
    let frag_line = (!frag.is_empty())
        .then(|| parse_line_fragment(frag))
        .flatten();
    let decoded = decode_percent(path_part)?;
    let (raw, colon_line) = split_line_suffix(&decoded)?;
    if raw.is_empty()
        || raw.starts_with("//")
        || raw.starts_with("\\\\")
        || raw.contains(['*', '?', '|', '<', '>', '"'])
    {
        return None;
    }
    let icon_name = icon_name_for_path(&raw);
    let is_dir = raw.ends_with(['/', '\\']);
    Some(LinkTarget::File {
        raw,
        icon_name,
        line: frag_line.or(colon_line),
        is_dir,
    })
}

fn push_autolinks(rich: &mut RichText, value: &str, style: SpanStyle, link_budget: &mut usize) {
    static CANDIDATES: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)https?://[^\s<>。，、；：！？（）【】《》“”‘’「」『』]+|www\.[^\s<>。，、；：！？（）【】《》“”‘’「」『』]+|[a-z0-9._+\-]+@[a-z0-9](?:[a-z0-9.\-]*[a-z0-9])?\.[a-z]{2,}",
        )
        .expect("autolink pattern is valid")
    });
    let mut cursor = 0usize;
    for candidate in CANDIDATES.find_iter(value) {
        let start = candidate.start();
        let Some((range, url)) = bare_autolink(value, start..candidate.end()) else {
            continue;
        };
        if url.len() > *link_budget || rich.links.len() >= MAX_LINKS {
            break;
        }
        *link_budget -= url.len();
        rich.push(&value[cursor..start], style);
        let mut linked = style;
        linked.link = true;
        linked.file_link = false;
        let link_start = rich.display.len();
        rich.push(&value[range.clone()], linked);
        rich.links.push(LinkSpan {
            range: link_start..rich.display.len(),
            icon_prefix: None,
            target: LinkTarget::External(url),
        });
        cursor = range.end;
    }
    rich.push(&value[cursor..], style);
}

fn bare_autolink(value: &str, mut range: Range<usize>) -> Option<(Range<usize>, String)> {
    let raw = &value[range.clone()];
    let lower = raw.to_ascii_lowercase();
    let web =
        lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.");
    let before = value[..range.start].chars().next_back();
    if before.is_some_and(|c| {
        c.is_alphanumeric() || matches!(c, '_' | '@' | '/' | ':' | '.' | '+' | '-')
    }) {
        return None;
    }
    if web {
        let text = &value[range.clone()];
        let mut extra_closing = text
            .matches(')')
            .count()
            .saturating_sub(text.matches('(').count());
        loop {
            let text = &value[range.clone()];
            let last = text.chars().next_back()?;
            if matches!(
                last,
                '.' | ',' | ':' | '!' | '?' | '*' | '_' | '~' | '\'' | '"'
            ) || (last == ')' && extra_closing > 0)
            {
                if last == ')' {
                    extra_closing -= 1;
                }
                range.end -= last.len_utf8();
            } else if last == ';' {
                let entity = text.rfind('&').filter(|at| {
                    let name = &text[at + 1..text.len() - 1];
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())
                });
                range.end = entity.map_or(range.end - 1, |at| range.start + at);
            } else {
                break;
            }
        }
    } else if value[range.end..]
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '@'))
    {
        return None;
    }
    let text = &value[range.clone()];
    let destination = if lower.starts_with("www.") {
        format!("http://{text}")
    } else if web {
        text.to_owned()
    } else {
        format!("mailto:{text}")
    };
    let parsed = url::Url::parse(&destination).ok()?;
    if !matches!(parsed.scheme(), "http" | "https" | "mailto") {
        return None;
    }
    if web {
        let host = parsed.host_str()?;
        let labels: Vec<_> = host.split('.').collect();
        if labels.len() < 2
            || labels.iter().any(|label| label.is_empty())
            || labels.iter().rev().take(2).any(|label| label.contains('_'))
        {
            return None;
        }
    }
    Some((range, parsed.to_string()))
}

fn ordered_marker(number: u64, depth: usize) -> String {
    if depth == 2 && number > 0 {
        let mut number = number;
        let mut letters = Vec::new();
        while number > 0 {
            number -= 1;
            letters.push((b'a' + (number % 26) as u8) as char);
            number /= 26;
        }
        format!("{}.", letters.into_iter().rev().collect::<String>())
    } else if depth >= 3 && (1..=3999).contains(&number) {
        let mut number = number;
        let mut roman = String::new();
        for (value, digits) in [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ] {
            while number >= value {
                roman.push_str(digits);
                number -= value;
            }
        }
        format!("{roman}.")
    } else {
        format!("{number}.")
    }
}

mod parser;
use parser::default_summary_rich;
pub(crate) use parser::parse;

mod citations;
pub(super) use citations::resolve_blocks_for_index;

// ============================================================================
// 划选复制文本抽取（与渲染严格共享递归先序 flat_ix）
// ============================================================================

fn advance_flat_ix(blocks: &[Block], flat_ix: &mut usize) {
    for block in blocks {
        *flat_ix += 1;
        match &block.kind {
            BlockKind::Callout { body, .. } | BlockKind::Details { body, .. } => {
                advance_flat_ix(body, flat_ix);
            }
            _ => {}
        }
    }
}

fn block_fold_key(item_id: u64, flat_ix: usize) -> u64 {
    item_id.rotate_left(17) ^ ((flat_ix as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// 抽取指定 `Body::Reply` 块的选区文本。
pub(super) fn extract_blocks_selection(
    view: &View,
    row_ix: usize,
    item_id: u64,
    blocks: &[Block],
    sel: &ChatSelection,
    out: &mut Vec<String>,
) {
    let mut flat_ix = 0usize;
    extract_block_slice(view, row_ix, item_id, blocks, &mut flat_ix, sel, out);
}

fn extract_block_slice(
    view: &View,
    row_ix: usize,
    item_id: u64,
    blocks: &[Block],
    flat_ix: &mut usize,
    sel: &ChatSelection,
    out: &mut Vec<String>,
) {
    let (start, end) = sel.ordered();
    for block in blocks {
        let block_ix = *flat_ix;
        *flat_ix += 1;
        match &block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) => {
                extract_rich_line(
                    row_ix,
                    item_id,
                    block_ix,
                    0,
                    &block.rich,
                    sel,
                    start,
                    end,
                    out,
                );
            }
            BlockKind::Code { language, raw } => {
                let code = raw.trim_end_matches('\n');
                let seg = SegId::new(row_ix, item_id, block_ix, 0, 0);
                let is_mermaid_diagram = mermaid::is_mermaid_lang(language)
                    && mermaid::parse(code).is_ok()
                    && !view.folded(
                        Fold::MermaidSource,
                        block_fold_key(item_id, block_ix),
                        false,
                    );
                if is_mermaid_diagram {
                    if start.seg <= seg && seg < end.seg {
                        out.push(format!("```mermaid\n{code}\n```"));
                    }
                } else if let Some(range) = sel.range_for(seg, code.len()) {
                    let lo = code.floor_char_boundary(range.start);
                    let hi = code.ceil_char_boundary(range.end);
                    if lo < hi {
                        out.push(code[lo..hi].to_owned());
                    }
                }
            }
            BlockKind::TableHead | BlockKind::TableRow => {
                let mut row_cells = Vec::new();
                for (cell_ix, cell) in block.cells.iter().enumerate() {
                    let mut cell_parts = Vec::new();
                    extract_rich_line(
                        row_ix,
                        item_id,
                        block_ix,
                        cell_ix,
                        cell,
                        sel,
                        start,
                        end,
                        &mut cell_parts,
                    );
                    if !cell_parts.is_empty() {
                        row_cells.push(cell_parts.join(""));
                    }
                }
                if !row_cells.is_empty() {
                    out.push(row_cells.join("\t"));
                }
            }
            BlockKind::DisplayMath { source } => {
                let seg = SegId::new(row_ix, item_id, block_ix, 0, 0);
                if start.seg <= seg && seg < end.seg {
                    out.push(format!("$$\n{source}\n$$"));
                }
            }
            BlockKind::Callout { body, .. } => {
                extract_block_slice(view, row_ix, item_id, body, flat_ix, sel, out);
            }
            BlockKind::Details {
                summary,
                default_open,
                body,
            } => {
                extract_rich_line(row_ix, item_id, block_ix, 0, summary, sel, start, end, out);
                let fold_key = block_fold_key(item_id, block_ix);
                if view.folded(Fold::Details, fold_key, *default_open) {
                    extract_block_slice(view, row_ix, item_id, body, flat_ix, sel, out);
                } else {
                    advance_flat_ix(body, flat_ix);
                }
            }
            BlockKind::Rule => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_rich_line(
    row_ix: usize,
    item_id: u64,
    block_ix: usize,
    cell_ix: usize,
    rich: &RichText,
    sel: &ChatSelection,
    start: super::selection::ChatPoint,
    end: super::selection::ChatPoint,
    out: &mut Vec<String>,
) {
    if !rich.has_flow_widgets() {
        let seg = SegId::new(row_ix, item_id, block_ix, cell_ix, 0);
        if let Some(range) = sel.range_for(seg, rich.display.len()) {
            let text = rich.copy_slice(range);
            if !text.is_empty() {
                out.push(text);
            }
        }
        return;
    }
    let mut buf = String::new();
    for (sub_ix, piece) in rich.pieces().into_iter().enumerate() {
        let seg = SegId::new(row_ix, item_id, block_ix, cell_ix, sub_ix);
        match piece {
            RichPiece::Text(part) => {
                if let Some(range) = sel.range_for(seg, part.display.len()) {
                    buf.push_str(&part.copy_slice(range));
                }
            }
            RichPiece::Formula(source) => {
                if start.seg <= seg && seg < end.seg {
                    buf.push('$');
                    buf.push_str(&source);
                    buf.push('$');
                }
            }
            RichPiece::Script { text, .. } => {
                if start.seg <= seg && seg < end.seg {
                    buf.push_str(&text);
                }
            }
            RichPiece::Break => {
                if start.seg <= seg && seg < end.seg {
                    buf.push('\n');
                }
            }
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
}

mod render;
use render::inline_code_color;
#[cfg(test)]
use render::{diff_highlights_and_tints, table_widths};
pub(super) use render::{plain_selectable, render_blocks};

#[cfg(test)]
mod tests;
