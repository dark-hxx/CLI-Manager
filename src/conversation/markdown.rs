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
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, Stateful, StrikethroughStyle,
    StyledText, TextLayout, UnderlineStyle, Window, div, fill, point, prelude::*, px, rgb, rgba,
    size,
};
use percent_encoding::percent_decode_str;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
    TextMergeStream,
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
    Code { language: String, raw: String },
    DisplayMath { source: String },
    Callout { kind: CalloutKind, body: Vec<Block> },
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
    let frag_line = (!frag.is_empty()).then(|| parse_line_fragment(frag)).flatten();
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

// ============================================================================
// 白名单安全 HTML 工具函数（<br> / <kbd> / <sup> / <sub> / <details>）
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlTag {
    Br,
    KbdOpen,
    KbdClose,
    SupOpen,
    SupClose,
    SubOpen,
    SubClose,
    DetailsClose,
}

fn classify_inline_html(raw: &str) -> Option<HtmlTag> {
    let s = raw.trim();
    if s.len() > 64 || !s.starts_with('<') || !s.ends_with('>') {
        return None;
    }
    let inner = s[1..s.len() - 1].trim();
    if inner.contains('<') || inner.contains('>') {
        return None;
    }
    let (closing, rest) = match inner.strip_prefix('/') {
        Some(r) => (true, r.trim()),
        None => (false, inner),
    };
    let rest_no_self = rest.trim_end_matches('/').trim();
    let tag_name: String = rest_no_self
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    let after_name = &rest_no_self[tag_name.len()..];
    if !after_name.is_empty() && !after_name.starts_with(char::is_whitespace) {
        return None;
    }
    match (closing, tag_name.as_str()) {
        (false, "br") if after_name.trim().is_empty() => Some(HtmlTag::Br),
        (false, "kbd") => Some(HtmlTag::KbdOpen),
        (true, "kbd") if after_name.trim().is_empty() => Some(HtmlTag::KbdClose),
        (false, "sup") => Some(HtmlTag::SupOpen),
        (true, "sup") if after_name.trim().is_empty() => Some(HtmlTag::SupClose),
        (false, "sub") => Some(HtmlTag::SubOpen),
        (true, "sub") if after_name.trim().is_empty() => Some(HtmlTag::SubClose),
        (true, "details") if after_name.trim().is_empty() => Some(HtmlTag::DetailsClose),
        _ => None,
    }
}

fn map_unicode_script(text: &str, sup: bool) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let mapped = if sup {
            match ch {
                '0' => '⁰',
                '1' => '¹',
                '2' => '²',
                '3' => '³',
                '4' => '⁴',
                '5' => '⁵',
                '6' => '⁶',
                '7' => '⁷',
                '8' => '⁸',
                '9' => '⁹',
                '+' => '⁺',
                '-' => '⁻',
                '=' => '⁼',
                '(' => '⁽',
                ')' => '⁾',
                'n' => 'ⁿ',
                'i' => 'ⁱ',
                _ => return None,
            }
        } else {
            match ch {
                '0' => '₀',
                '1' => '₁',
                '2' => '₂',
                '3' => '₃',
                '4' => '₄',
                '5' => '₅',
                '6' => '₆',
                '7' => '₇',
                '8' => '₈',
                '9' => '₉',
                '+' => '₊',
                '-' => '₋',
                '=' => '₌',
                '(' => '₍',
                ')' => '₎',
                'a' => 'ₐ',
                'e' => 'ₑ',
                'o' => 'ₒ',
                'x' => 'ₓ',
                'h' => 'ₕ',
                'k' => 'ₖ',
                'l' => 'ₗ',
                'm' => 'ₘ',
                'n' => 'ₙ',
                'p' => 'ₚ',
                's' => 'ₛ',
                't' => 'ₜ',
                _ => return None,
            }
        };
        out.push(mapped);
    }
    Some(out)
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    for i in 0..=h.len() - n.len() {
        if haystack.is_char_boundary(i) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return Some(i);
        }
    }
    None
}

fn starts_with_tag_ci(s: &str, tag: &str) -> Option<usize> {
    if s.len() < tag.len() + 2 || !s.starts_with('<') {
        return None;
    }
    let after = &s[1..];
    if !after
        .as_bytes()
        .get(..tag.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(tag.as_bytes()))
    {
        return None;
    }
    let next = after.as_bytes().get(tag.len()).copied();
    if !matches!(next, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')) {
        return None;
    }
    // 查找该开标签自身的闭合 `>`。
    s.find('>')
}

fn has_open_attribute(attrs: &str) -> bool {
    attrs.split_whitespace().any(|tok| {
        let name = tok.split_once('=').map_or(tok, |(k, _)| k);
        name.eq_ignore_ascii_case("open")
    })
}

fn find_matching_details_close(s: &str) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut cursor = 0usize;
    while cursor < s.len() {
        let open_pos = find_ascii_ci(&s[cursor..], "<details")
            .filter(|&rel| {
                matches!(
                    s.as_bytes().get(cursor + rel + 8),
                    Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
                )
            })
            .map(|rel| cursor + rel);
        let close_pos = find_ascii_ci(&s[cursor..], "</details")
            .and_then(|rel| {
                let start = cursor + rel;
                let gt_rel = s[start..].find('>')?;
                let inner = s[start + 9..start + gt_rel].trim();
                inner.is_empty().then_some((start, start + gt_rel + 1))
            });

        match (open_pos, close_pos) {
            (Some(o), Some((cs, ce))) => {
                if o < cs {
                    depth += 1;
                    cursor = o + 8;
                } else {
                    depth -= 1;
                    if depth == 0 {
                        return Some((cs, ce));
                    }
                    cursor = ce;
                }
            }
            (None, Some((cs, ce))) => {
                depth -= 1;
                if depth == 0 {
                    return Some((cs, ce));
                }
                cursor = ce;
            }
            _ => return None,
        }
    }
    None
}

fn extract_summary(after_open: &str, depth: usize) -> (Option<RichText>, &str) {
    let trimmed = after_open.trim_start();
    let Some(gt) = starts_with_tag_ci(trimmed, "summary") else {
        return (None, after_open);
    };
    let content_start = gt + 1;
    let Some(close_rel) = find_ascii_ci(&trimmed[content_start..], "</summary>") else {
        return (None, after_open);
    };
    let raw_summary = trimmed[content_start..content_start + close_rel].trim();
    let summary_rich = parse_inline_rich(raw_summary, depth);
    let after = &trimmed[content_start + close_rel + "</summary>".len()..];
    (Some(summary_rich), after)
}

fn default_summary_rich() -> RichText {
    let mut r = RichText::default();
    r.push("详情", SpanStyle::default());
    r
}

struct ActiveLink {
    total_start: usize,
    label_start: usize,
    icon_prefix: Option<Range<usize>>,
    target: LinkTarget,
}

enum ContainerKind {
    PlainQuote,
    Callout { kind: CalloutKind },
    Details { summary: RichText, default_open: bool },
}

struct ContainerFrame {
    kind: ContainerKind,
    saved_blocks: Vec<Block>,
    saved_indent: usize,
    saved_quote: usize,
    saved_continuation: bool,
    saved_marker: Option<ListMarker>,
}

struct ActiveScript {
    sup: bool,
    buf: String,
    style: SpanStyle,
}

#[derive(Default)]
struct ParserState {
    blocks: Vec<Block>,
    kind: Option<BlockKind>,
    rich: RichText,
    code_buf: String,
    code_lang: String,
    html_buf: Option<String>,
    cells: Vec<RichText>,
    alignments: Vec<Alignment>,
    lists: Vec<Option<u64>>,
    pending_marker: Option<ListMarker>,
    in_item_after_first: bool,
    quote: usize,
    indent: usize,
    continuation: bool,
    style: StyleStackState,
    style_stack: Vec<StyleStackState>,
    active_link: Option<ActiveLink>,
    link_stack: Vec<Option<ActiveLink>>,
    active_kbd: Option<(usize, usize)>,
    active_script: Option<ActiveScript>,
    containers: Vec<ContainerFrame>,
    image_depth: usize,
    formula_count: usize,
    link_budget: usize,
    depth: usize,
}

impl ParserState {
    fn new(depth: usize) -> Self {
        Self {
            link_budget: 2 * MAX_BYTES,
            depth,
            ..Default::default()
        }
    }

    fn sync_context(&mut self) {
        if self.kind.is_none() {
            self.indent = self.lists.len().saturating_sub(1);
            self.continuation = !self.lists.is_empty() && self.in_item_after_first;
        }
    }

    fn ensure_paragraph(&mut self) {
        if self.kind.is_none() {
            self.sync_context();
            self.kind = Some(BlockKind::Paragraph);
        }
    }

    fn open_kbd(&mut self) {
        self.ensure_paragraph();
        self.style.kbd += 1;
        if self.active_kbd.is_none() {
            let pill_start = self.rich.push_skip(NBSP).start;
            let inner_start = self.rich.display.len();
            self.active_kbd = Some((pill_start, inner_start));
        }
    }

    fn close_kbd(&mut self) {
        if self.style.kbd == 0 {
            return;
        }
        self.style.kbd -= 1;
        if self.style.kbd == 0
            && let Some((pill_start, inner_start)) = self.active_kbd.take()
        {
            let inner_end = self.rich.display.len();
            let pill_end = self.rich.push_skip(NBSP).end;
            self.rich.kbd_pills.push(pill_start..pill_end);
            if inner_start < inner_end {
                self.rich.code_runs.push(inner_start..inner_end);
            }
        }
    }

    fn force_close_kbd(&mut self) {
        if self.active_kbd.is_some() {
            self.style.kbd = 1;
            self.close_kbd();
        }
    }

    fn open_script(&mut self, sup: bool) {
        self.ensure_paragraph();
        self.flush_script();
        self.active_script = Some(ActiveScript {
            sup,
            buf: String::new(),
            style: self.style.to_span(false),
        });
    }

    fn flush_script(&mut self) {
        let Some(script) = self.active_script.take() else {
            return;
        };
        if script.buf.is_empty() {
            return;
        }
        if let Some(unicode) = map_unicode_script(&script.buf, script.sup) {
            self.rich.push(&unicode, script.style);
        } else {
            let start = self.rich.display.len();
            self.rich.push(&script.buf, script.style);
            self.rich.scripts.push(ScriptSpan {
                range: start..self.rich.display.len(),
                text: script.buf,
                sup: script.sup,
            });
        }
    }

    fn close_script(&mut self, sup: bool) {
        if self
            .active_script
            .as_ref()
            .is_some_and(|s| s.sup == sup)
        {
            self.flush_script();
        }
    }

    fn push_container(&mut self, kind: ContainerKind) {
        self.finish_block();
        let frame = match kind {
            ContainerKind::PlainQuote => {
                self.quote += 1;
                ContainerFrame {
                    kind: ContainerKind::PlainQuote,
                    saved_blocks: Vec::new(),
                    saved_indent: 0,
                    saved_quote: 0,
                    saved_continuation: false,
                    saved_marker: None,
                }
            }
            ContainerKind::Callout { .. } | ContainerKind::Details { .. } => {
                let frame = ContainerFrame {
                    kind,
                    saved_blocks: std::mem::take(&mut self.blocks),
                    saved_indent: self.indent,
                    saved_quote: self.quote,
                    saved_continuation: self.continuation,
                    saved_marker: self.pending_marker.take(),
                };
                self.indent = 0;
                self.quote = 0;
                self.continuation = false;
                frame
            }
        };
        self.containers.push(frame);
    }

    fn pop_blockquote(&mut self) {
        self.finish_block();
        let Some(frame) = self.containers.pop() else {
            self.quote = self.quote.saturating_sub(1);
            return;
        };
        match frame.kind {
            ContainerKind::PlainQuote => {
                self.quote = self.quote.saturating_sub(1);
            }
            ContainerKind::Callout { kind } => {
                let body = std::mem::take(&mut self.blocks);
                self.blocks = frame.saved_blocks;
                self.indent = frame.saved_indent;
                self.quote = frame.saved_quote;
                self.continuation = frame.saved_continuation;
                let marker = frame.saved_marker;
                let continuation = self.continuation && marker.is_none();
                self.blocks.push(Block {
                    kind: BlockKind::Callout { kind, body },
                    marker,
                    indent: self.indent,
                    continuation,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            ContainerKind::Details { .. } => {
                // 不应在此弹出 Details，放回栈顶。
                self.containers.push(frame);
            }
        }
    }

    fn pop_details(&mut self) -> bool {
        let Some(pos) = self
            .containers
            .iter()
            .rposition(|f| matches!(f.kind, ContainerKind::Details { .. }))
        else {
            return false;
        };
        self.finish_block();
        while self.containers.len() - 1 > pos {
            match self.containers.last().map(|f| &f.kind) {
                Some(ContainerKind::PlainQuote | ContainerKind::Callout { .. }) => {
                    self.pop_blockquote();
                }
                _ => break,
            }
        }
        let Some(frame) = self.containers.pop() else {
            return false;
        };
        let ContainerKind::Details {
            summary,
            default_open,
        } = frame.kind
        else {
            return false;
        };
        let body = std::mem::take(&mut self.blocks);
        self.blocks = frame.saved_blocks;
        self.indent = frame.saved_indent;
        self.quote = frame.saved_quote;
        self.continuation = frame.saved_continuation;
        let marker = frame.saved_marker;
        let continuation = self.continuation && marker.is_none();
        self.blocks.push(Block {
            kind: BlockKind::Details {
                summary,
                default_open,
                body,
            },
            marker,
            indent: self.indent,
            continuation,
            quote: self.quote,
            ..Default::default()
        });
        true
    }

    fn has_open_details(&self) -> bool {
        self.containers
            .iter()
            .any(|f| matches!(f.kind, ContainerKind::Details { .. }))
    }

    fn finish_block(&mut self) {
        self.flush_script();
        self.force_close_kbd();
        let Some(kind) = self.kind.take() else {
            return;
        };
        let marker = self.pending_marker.take();
        if marker.is_some() {
            self.in_item_after_first = true;
        }
        let continuation = self.continuation && marker.is_none();
        match kind {
            BlockKind::Paragraph => {
                if self.rich.display.is_empty() && marker.is_none() {
                    self.rich = RichText::default();
                    return;
                }
                self.blocks.push(Block {
                    kind: BlockKind::Paragraph,
                    rich: std::mem::take(&mut self.rich),
                    marker,
                    indent: self.indent,
                    continuation,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            BlockKind::Heading(level) => {
                self.blocks.push(Block {
                    kind: BlockKind::Heading(level),
                    rich: std::mem::take(&mut self.rich),
                    marker,
                    indent: self.indent,
                    continuation,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            BlockKind::Code { .. } => {
                self.blocks.push(Block {
                    kind: BlockKind::Code {
                        language: std::mem::take(&mut self.code_lang),
                        raw: std::mem::take(&mut self.code_buf),
                    },
                    marker,
                    indent: self.indent,
                    continuation,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            BlockKind::DisplayMath { source } => {
                self.blocks.push(Block {
                    kind: BlockKind::DisplayMath { source },
                    marker,
                    indent: self.indent,
                    continuation,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            BlockKind::TableHead | BlockKind::TableRow => {
                let cells = std::mem::take(&mut self.cells);
                if !cells.is_empty() {
                    self.blocks.push(Block {
                        kind,
                        cells,
                        alignments: self.alignments.clone(),
                        marker,
                        indent: self.indent,
                        continuation,
                        quote: self.quote,
                        ..Default::default()
                    });
                }
            }
            BlockKind::Rule => {
                self.blocks.push(Block {
                    kind: BlockKind::Rule,
                    indent: self.indent,
                    quote: self.quote,
                    ..Default::default()
                });
            }
            BlockKind::Callout { .. } | BlockKind::Details { .. } => {}
        }
    }

    fn finish_all(&mut self) {
        self.finish_block();
        while let Some(top) = self.containers.last().map(|f| &f.kind) {
            match top {
                ContainerKind::PlainQuote | ContainerKind::Callout { .. } => {
                    self.pop_blockquote();
                }
                ContainerKind::Details { .. } => {
                    if !self.pop_details() {
                        break;
                    }
                }
            }
        }
    }

    fn process_html_block(&mut self, raw_html: &str) {
        let mut rest = raw_html.trim();
        while !rest.is_empty() {
            if self.depth < MAX_HTML_DEPTH
                && let Some(gt) = starts_with_tag_ci(rest, "details")
            {
                let attrs = &rest[8..gt];
                let default_open = has_open_attribute(attrs);
                let after_open = &rest[gt + 1..];
                let (summary_opt, after_summary) = extract_summary(after_open, self.depth);
                let summary = summary_opt.unwrap_or_else(default_summary_rich);

                if let Some((close_s, close_e)) = find_matching_details_close(after_summary) {
                    let inner_md = after_summary[..close_s].trim();
                    let body = if inner_md.is_empty() {
                        Vec::new()
                    } else {
                        parse_depth(inner_md, self.depth + 1)
                    };
                    self.finish_block();
                    self.sync_context();
                    let marker = self.pending_marker.take();
                    if marker.is_some() {
                        self.in_item_after_first = true;
                    }
                    let continuation = self.continuation && marker.is_none();
                    self.blocks.push(Block {
                        kind: BlockKind::Details {
                            summary,
                            default_open,
                            body,
                        },
                        marker,
                        indent: self.indent,
                        continuation,
                        quote: self.quote,
                        ..Default::default()
                    });
                    rest = after_summary[close_e..].trim();
                    continue;
                }

                // 跨空行分隔的 <details>：开启容器等待后续块与 </details>。
                self.push_container(ContainerKind::Details {
                    summary,
                    default_open,
                });
                let inner_prefix = after_summary.trim();
                if !inner_prefix.is_empty() {
                    self.blocks
                        .extend(parse_depth(inner_prefix, self.depth + 1));
                }
                return;
            }

            if self.has_open_details()
                && let Some(close_pos) = find_ascii_ci(rest, "</details")
                && let Some(gt_rel) = rest[close_pos..].find('>')
                && rest[close_pos + 9..close_pos + gt_rel].trim().is_empty()
            {
                let before = rest[..close_pos].trim();
                if !before.is_empty() {
                    self.blocks.extend(parse_depth(before, self.depth + 1));
                }
                self.pop_details();
                rest = rest[close_pos + gt_rel + 1..].trim();
                continue;
            }

            if classify_inline_html(rest) == Some(HtmlTag::Br) {
                self.ensure_paragraph();
                self.rich.push("\n", self.style.to_span(false));
                return;
            }

            // 非白名单 HTML（如 <script>、<img>、<div>）保持为安全纯文本。
            self.ensure_paragraph();
            self.rich.push(rest, self.style.to_span(false));
            self.finish_block();
            return;
        }
    }
}

fn parse_inline_rich(text: &str, depth: usize) -> RichText {
    let mut blocks = parse_depth(text, depth + 1);
    blocks.drain(..).find_map(|b| (!b.rich.display.is_empty()).then_some(b.rich)).unwrap_or_default()
}

/// 将助手回复正文解析为对话专用的 `Block` 列表。
pub(crate) fn parse(text: &str) -> Vec<Block> {
    parse_depth(text, 0)
}

fn parse_depth(text: &str, depth: usize) -> Vec<Block> {
    let mut end = text.len().min(MAX_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH;
    let mut state = ParserState::new(depth);
    let mut event_count = 0usize;
    let events = Parser::new_ext(&text[..end], options).take(MAX_EVENTS + 1);

    for event in TextMergeStream::new(events) {
        event_count += 1;
        if state.blocks.len() >= MAX_BLOCKS || event_count > MAX_EVENTS {
            break;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    state.finish_block();
                    state.sync_context();
                    state.kind = Some(BlockKind::Paragraph);
                }
                Tag::HtmlBlock => {
                    state.finish_block();
                    state.html_buf = Some(String::new());
                }
                Tag::Heading { level, .. } => {
                    state.finish_block();
                    state.sync_context();
                    state.kind = Some(BlockKind::Heading(level as u8));
                }
                Tag::CodeBlock(info) => {
                    state.finish_block();
                    state.sync_context();
                    let lang = match &info {
                        CodeBlockKind::Fenced(s) => s.split_whitespace().next().unwrap_or(""),
                        CodeBlockKind::Indented => "",
                    };
                    state.code_lang = lang.chars().take(24).collect();
                    state.code_buf.clear();
                    state.kind = Some(BlockKind::Code {
                        language: String::new(),
                        raw: String::new(),
                    });
                }
                Tag::BlockQuote(kind) => {
                    let container = match kind {
                        Some(bk) => ContainerKind::Callout {
                            kind: CalloutKind::from(bk),
                        },
                        None => ContainerKind::PlainQuote,
                    };
                    state.push_container(container);
                }
                Tag::List(start) => {
                    state.finish_block();
                    state.lists.push(start);
                }
                Tag::Item => {
                    state.finish_block();
                    state.in_item_after_first = false;
                    let ordered = state.lists.last().is_some_and(Option::is_some);
                    let depth = state
                        .lists
                        .iter()
                        .filter(|start| start.is_some() == ordered)
                        .count();
                    state.pending_marker = if let Some(Some(n)) = state.lists.last_mut() {
                        let marker = ordered_marker(*n, depth);
                        *n = n.saturating_add(1);
                        Some(ListMarker::Ordered(marker))
                    } else {
                        Some(ListMarker::Bullet(depth))
                    };
                }
                Tag::Table(alignments) => {
                    state.finish_block();
                    state.alignments = alignments;
                }
                Tag::TableHead => {
                    state.finish_block();
                    state.sync_context();
                    state.cells.clear();
                    state.kind = Some(BlockKind::TableHead);
                }
                Tag::TableRow => {
                    state.finish_block();
                    state.sync_context();
                    state.cells.clear();
                    state.kind = Some(BlockKind::TableRow);
                }
                Tag::TableCell => {
                    state.rich = RichText::default();
                }
                Tag::Strong | Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. } => {
                    state.ensure_paragraph();
                    state.style_stack.push(state.style);
                    match tag {
                        Tag::Strong => state.style.bold += 1,
                        Tag::Emphasis => state.style.italic += 1,
                        Tag::Strikethrough => state.style.strike += 1,
                        Tag::Link { dest_url, .. } => {
                            state.link_stack.push(state.active_link.take());
                            if state.image_depth == 0
                                && dest_url.len() <= state.link_budget
                                && state.rich.links.len() < MAX_LINKS
                                && let Some(target) = classify_link(dest_url.as_ref())
                            {
                                state.link_budget = state.link_budget.saturating_sub(dest_url.len());
                                let total_start = state.rich.display.len();
                                let is_file = target.is_file();
                                let icon_prefix = is_file.then(|| state.rich.push_skip(ICON_PAD));
                                let label_start = state.rich.display.len();
                                state.style.link = true;
                                state.style.file_link = is_file;
                                state.active_link = Some(ActiveLink {
                                    total_start,
                                    label_start,
                                    icon_prefix,
                                    target,
                                });
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                Tag::Image { .. } => {
                    state.ensure_paragraph();
                    state.image_depth += 1;
                    state.rich.push("▧ ", state.style.to_span(false));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::HtmlBlock => {
                    if let Some(raw_html) = state.html_buf.take() {
                        state.process_html_block(&raw_html);
                    }
                }
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock => state.finish_block(),
                TagEnd::Item => {
                    state.finish_block();
                    state.pending_marker = None;
                    state.in_item_after_first = false;
                }
                TagEnd::List(_) => {
                    state.finish_block();
                    state.lists.pop();
                }
                TagEnd::BlockQuote(_) => {
                    state.pop_blockquote();
                }
                TagEnd::TableCell => {
                    state.flush_script();
                    state.force_close_kbd();
                    state.cells.push(std::mem::take(&mut state.rich));
                }
                TagEnd::TableHead | TagEnd::TableRow => state.finish_block(),
                TagEnd::Table => state.alignments.clear(),
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    if tag == TagEnd::Link {
                        state.flush_script();
                        state.force_close_kbd();
                        if let Some(active) = state.active_link.take() {
                            let end = state.rich.display.len();
                            if end > active.label_start {
                                state.rich.links.push(LinkSpan {
                                    range: active.total_start..end,
                                    icon_prefix: active.icon_prefix,
                                    target: active.target,
                                });
                            } else if let Some(prefix) = active.icon_prefix {
                                // 空标签链接回退占用空白。
                                state.rich.display.truncate(prefix.start);
                                state.rich.skip_copy.retain(|r| r.end <= prefix.start);
                            }
                        }
                        state.active_link = state.link_stack.pop().flatten();
                    }
                    state.style = state.style_stack.pop().unwrap_or_default();
                }
                TagEnd::Image => {
                    state.image_depth = state.image_depth.saturating_sub(1);
                }
                _ => {}
            },
            Event::Text(value) if matches!(state.kind, Some(BlockKind::Code { .. })) => {
                if state.code_buf.len() < MAX_BYTES {
                    let room = MAX_BYTES - state.code_buf.len();
                    if value.len() <= room {
                        state.code_buf.push_str(&value);
                    } else {
                        let mut end = room;
                        while !value.is_char_boundary(end) {
                            end -= 1;
                        }
                        state.code_buf.push_str(&value[..end]);
                    }
                }
            }
            Event::Text(value) => {
                if let Some(script) = &mut state.active_script {
                    script.buf.push_str(&value);
                    continue;
                }
                state.ensure_paragraph();
                let span_style = state.style.to_span(false);
                if state.active_link.is_none()
                    && state.link_stack.is_empty()
                    && state.image_depth == 0
                    && state.style.kbd == 0
                {
                    push_autolinks(&mut state.rich, &value, span_style, &mut state.link_budget);
                } else {
                    state.rich.push(&value, span_style);
                }
            }
            Event::Html(value) => {
                if let Some(buf) = &mut state.html_buf {
                    if buf.len() + value.len() <= MAX_BYTES {
                        buf.push_str(&value);
                    }
                } else {
                    state.process_html_block(&value);
                }
            }
            Event::InlineHtml(value) => match classify_inline_html(&value) {
                Some(HtmlTag::Br) => {
                    if let Some(script) = &mut state.active_script {
                        script.buf.push(' ');
                    } else {
                        state.ensure_paragraph();
                        state.rich.push("\n", state.style.to_span(false));
                    }
                }
                Some(HtmlTag::KbdOpen) => state.open_kbd(),
                Some(HtmlTag::KbdClose) => state.close_kbd(),
                Some(HtmlTag::SupOpen) => state.open_script(true),
                Some(HtmlTag::SupClose) => state.close_script(true),
                Some(HtmlTag::SubOpen) => state.open_script(false),
                Some(HtmlTag::SubClose) => state.close_script(false),
                Some(HtmlTag::DetailsClose) if state.has_open_details() => {
                    state.pop_details();
                }
                _ => {
                    if let Some(script) = &mut state.active_script {
                        script.buf.push_str(&value);
                    } else {
                        state.ensure_paragraph();
                        state.rich.push(&value, state.style.to_span(false));
                    }
                }
            },
            Event::Code(value) => {
                if let Some(script) = &mut state.active_script {
                    script.buf.push_str(&value);
                } else {
                    state.ensure_paragraph();
                    state.rich.push_code(&value, state.style);
                }
            }
            Event::SoftBreak => {
                if let Some(script) = &mut state.active_script {
                    script.buf.push(' ');
                } else {
                    state.ensure_paragraph();
                    state.rich.push(" ", state.style.to_span(false));
                }
            }
            Event::HardBreak => {
                if let Some(script) = &mut state.active_script {
                    script.buf.push('\n');
                } else {
                    state.ensure_paragraph();
                    state.rich.push("\n", state.style.to_span(false));
                }
            }
            Event::Rule => {
                state.finish_block();
                state.sync_context();
                state.kind = Some(BlockKind::Rule);
                state.finish_block();
            }
            Event::TaskListMarker(checked) => {
                state.pending_marker = Some(ListMarker::Task(checked));
            }
            Event::InlineMath(value) => {
                state.flush_script();
                state.ensure_paragraph();
                if state.formula_count < MAX_FORMULAS {
                    state.formula_count += 1;
                    let start = state.rich.display.len();
                    let label = format!("${value}$");
                    state.rich.push(&label, state.style.to_span(false));
                    state.rich.formulas.push(FormulaSpan {
                        range: start..state.rich.display.len(),
                        source: value.into_string(),
                    });
                } else {
                    state
                        .rich
                        .push(&format!("${value}$"), state.style.to_span(false));
                }
            }
            Event::DisplayMath(value) => {
                state.finish_block();
                state.sync_context();
                state.kind = Some(BlockKind::DisplayMath {
                    source: value.into_string(),
                });
                state.finish_block();
            }
            // 不解析其他原始 HTML，也不发起外部图片请求。
            _ => {}
        }
    }
    state.finish_all();
    state.blocks
}

// ============================================================================
// 文件引用智能识别与同名自动消歧
// ============================================================================

struct CitationEdit {
    range: Range<usize>,
    inner_style_range: Range<usize>,
    label: String,
    target: LinkTarget,
    /// 若原本是带灰底的行内代码胶囊，重写时须从 `code_pills` / `code_runs` 移除。
    from_code_span: bool,
}

fn visit_rich_texts(blocks: &[Block], f: &mut impl FnMut(&RichText)) {
    for block in blocks {
        match &block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) => f(&block.rich),
            BlockKind::TableHead | BlockKind::TableRow => {
                for cell in &block.cells {
                    f(cell);
                }
            }
            BlockKind::Callout { body, .. } => visit_rich_texts(body, f),
            BlockKind::Details { summary, body, .. } => {
                f(summary);
                visit_rich_texts(body, f);
            }
            BlockKind::Code { .. } | BlockKind::DisplayMath { .. } | BlockKind::Rule => {}
        }
    }
}

fn visit_rich_texts_mut(blocks: &mut [Block], f: &mut impl FnMut(&mut RichText)) {
    for block in blocks {
        match &mut block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) => f(&mut block.rich),
            BlockKind::TableHead | BlockKind::TableRow => {
                for cell in &mut block.cells {
                    f(cell);
                }
            }
            BlockKind::Callout { body, .. } => visit_rich_texts_mut(body, f),
            BlockKind::Details { summary, body, .. } => {
                f(summary);
                visit_rich_texts_mut(body, f);
            }
            BlockKind::Code { .. } | BlockKind::DisplayMath { .. } | BlockKind::Rule => {}
        }
    }
}

fn normalize_key_rel(raw: &str, index: Option<&FileIndex>) -> (String, bool) {
    if let Some(idx) = index
        && let Some(resolved) = idx.resolve(raw, false)
    {
        return (resolved.rel, resolved.is_dir);
    }
    let mut norm = raw.replace('\\', "/");
    while let Some(rest) = norm.strip_prefix("./") {
        norm = rest.to_owned();
    }
    let is_dir = norm.ends_with('/');
    (norm.trim_end_matches('/').to_owned(), is_dir)
}

fn link_label_mode(label: &str, rel: &str, is_dir: bool) -> (bool, bool) {
    // 返回 (是否应按文件引用重排显示, 原标签是否已自带行号或完整目录需要显示行号)。
    let trimmed = label.trim().trim_matches('`');
    if trimmed.is_empty() {
        return (false, false);
    }
    let (path_only, has_line) = if let Some((p, _)) = trimmed.split_once("#L") {
        (p, true)
    } else if let Some((p, _)) = trimmed.split_once("#l") {
        (p, true)
    } else {
        let skip = if is_windows_drive_path(trimmed) { 2 } else { 0 };
        if let Some(col) = trimmed[skip..].find(':').map(|i| i + skip)
            && trimmed[col + 1..].chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            (&trimmed[..col], true)
        } else {
            (trimmed, false)
        }
    };
    let mut norm = path_only.replace('\\', "/");
    while let Some(rest) = norm.strip_prefix("./") {
        norm = rest.to_owned();
    }
    let norm = norm.trim_end_matches('/');
    let rel_norm = rel.trim_end_matches('/');
    if is_dir {
        let matches_dir = norm.eq_ignore_ascii_case(rel_norm)
            || (norm.contains('/')
                && rel_norm
                    .to_ascii_lowercase()
                    .ends_with(&format!("/{}", norm.to_ascii_lowercase())));
        return (matches_dir, has_line);
    }
    let leaf = rel_norm.rsplit('/').next().unwrap_or(rel_norm);
    if norm.eq_ignore_ascii_case(rel_norm)
        || (norm.contains('/')
            && rel_norm
                .to_ascii_lowercase()
                .ends_with(&format!("/{}", norm.to_ascii_lowercase())))
    {
        return (true, has_line);
    }
    if norm.eq_ignore_ascii_case(leaf) {
        // 原链接已是短文件名：只有同名冲突或自带行号时才重排。
        return (true, has_line);
    }
    (false, false)
}

fn find_plain_file_candidates(
    rich: &RichText,
    index: &FileIndex,
) -> Vec<(Range<usize>, file_index::ResolvedFileRef)> {
    static PLAIN_PATH_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"(?:[A-Za-z]:[\\/]|(?:\.{1,2}[\\/])|[A-Za-z0-9_.\-@]+(?:[\\/][A-Za-z0-9_.\-@]+)+)[\\/]*(?:#[Ll]\d+(?:-[Ll]?\d+)?|:\d+(?:[:\-]\d+)*|\(\d+(?:,\d+)?\))?"#,
        )
        .expect("plain file path pattern is valid")
    });

    let mut excluded: Vec<Range<usize>> = Vec::new();
    for l in &rich.links {
        excluded.push(l.range.clone());
    }
    for p in &rich.code_pills {
        excluded.push(p.clone());
    }
    for p in &rich.kbd_pills {
        excluded.push(p.clone());
    }
    for f in &rich.formulas {
        excluded.push(f.range.clone());
    }
    for s in &rich.scripts {
        excluded.push(s.range.clone());
    }

    let overlaps_excluded = |r: &Range<usize>| -> bool {
        excluded.iter().any(|e| e.start < r.end && r.start < e.end)
    };

    let text = rich.display.as_str();
    let mut out = Vec::new();
    for m in PLAIN_PATH_RE.find_iter(text) {
        let mut r = m.start()..m.end();
        let before = text[..r.start].chars().next_back();
        if before.is_some_and(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '@' | ':' | '/')
        }) {
            continue;
        }
        // 剥离尾部常见标点。
        while r.end > r.start {
            let sub = &text[r.clone()];
            let Some(last) = sub.chars().next_back() else {
                break;
            };
            let drop = match last {
                '.' | ',' | ';' | ':' | '!' | '?' => true,
                ')' => {
                    let extra = sub
                        .matches(')')
                        .count()
                        .saturating_sub(sub.matches('(').count());
                    extra > 0
                }
                _ => false,
            };
            if drop {
                r.end -= last.len_utf8();
            } else {
                break;
            }
        }
        if r.start >= r.end || overlaps_excluded(&r) {
            continue;
        }
        let after = text[r.end..].chars().next();
        if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '\\')) {
            continue;
        }
        let cand = &text[r.clone()];
        if let Some(resolved) = index.resolve(cand, false) {
            out.push((r, resolved));
        }
    }
    out
}

fn register_basename(
    basename_paths: &mut HashMap<String, Vec<String>>,
    rel: &str,
    is_dir: bool,
) {
    if is_dir {
        return;
    }
    let leaf = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    let list = basename_paths.entry(leaf).or_default();
    if !list.iter().any(|existing| existing.eq_ignore_ascii_case(rel)) {
        list.push(rel.to_owned());
    }
}

fn collect_edits_for_rich(
    rich: &RichText,
    index: Option<&FileIndex>,
    basename_paths: &HashMap<String, Vec<String>>,
) -> Vec<CitationEdit> {
    let mut edits = Vec::new();
    for link in &rich.links {
        let LinkTarget::File {
            raw,
            icon_name,
            line,
            is_dir,
        } = &link.target
        else {
            continue;
        };
        let label_start = link
            .icon_prefix
            .as_ref()
            .map_or(link.range.start, |p| p.end);
        let label = &rich.display[label_start..link.range.end];
        let (norm_rel, resolved_dir) = normalize_key_rel(raw, index);
        let is_dir_final = *is_dir || resolved_dir;
        let (rewrite, keep_line) = link_label_mode(label, &norm_rel, is_dir_final);
        if !rewrite {
            continue;
        }
        let shown_line = if keep_line { *line } else { None };
        let new_label =
            file_index::short_display_label(&norm_rel, is_dir_final, shown_line, basename_paths);
        if new_label == label && is_dir_final == *is_dir {
            continue;
        }
        edits.push(CitationEdit {
            range: link.range.clone(),
            inner_style_range: label_start..link.range.end,
            label: new_label,
            target: LinkTarget::File {
                raw: raw.clone(),
                icon_name: icon_name.clone(),
                line: *line,
                is_dir: is_dir_final,
            },
            from_code_span: false,
        });
    }

    if let Some(idx) = index {
        for cs in &rich.code_spans {
            let raw_code = &rich.display[cs.code.clone()];
            if let Some(resolved) = idx.resolve(raw_code, true) {
                let label = file_index::short_display_label(
                    &resolved.rel,
                    resolved.is_dir,
                    resolved.line,
                    basename_paths,
                );
                edits.push(CitationEdit {
                    range: cs.pill.clone(),
                    inner_style_range: cs.code.clone(),
                    label,
                    target: LinkTarget::File {
                        raw: resolved.abs.to_string_lossy().into_owned(),
                        icon_name: resolved.icon_name,
                        line: resolved.line,
                        is_dir: resolved.is_dir,
                    },
                    from_code_span: true,
                });
            }
        }
        for (range, resolved) in find_plain_file_candidates(rich, idx) {
            let label = file_index::short_display_label(
                &resolved.rel,
                resolved.is_dir,
                resolved.line,
                basename_paths,
            );
            edits.push(CitationEdit {
                range: range.clone(),
                inner_style_range: range,
                label,
                target: LinkTarget::File {
                    raw: resolved.abs.to_string_lossy().into_owned(),
                    icon_name: resolved.icon_name,
                    line: resolved.line,
                    is_dir: resolved.is_dir,
                },
                from_code_span: false,
            });
        }
    }

    edits.sort_by_key(|e| (e.range.start, e.range.end));
    // 剔除任何意外重叠。
    let mut non_overlapping: Vec<CitationEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if non_overlapping
            .last()
            .is_some_and(|prev| edit.range.start < prev.range.end)
        {
            continue;
        }
        non_overlapping.push(edit);
    }
    non_overlapping
}

fn apply_citation_edits(rich: &RichText, edits: &[CitationEdit]) -> RichText {
    if edits.is_empty() {
        return rich.clone();
    }
    let mut out = RichText::default();
    // 分段映射：[old_start..old_end) 对应未修改片段的 delta，便于重算 formulas / scripts / links 偏移。
    let mut unchanged_segments: Vec<(Range<usize>, usize)> = Vec::new();
    let mut replaced_ranges: Vec<Range<usize>> = Vec::with_capacity(edits.len());
    let mut replaced_links: Vec<Range<usize>> = Vec::new();
    let mut cursor = 0usize;

    for edit in edits {
        let s = edit.range.start.min(rich.display.len());
        let e = edit.range.end.min(rich.display.len());
        if cursor < s {
            let new_start = out.display.len();
            out.display.push_str(&rich.display[cursor..s]);
            unchanged_segments.push((cursor..s, new_start));
        }

        // 继承外部语义样式（加粗、斜体、删除线）。
        let mut style = SpanStyle::default();
        for (sr, st) in &rich.spans {
            if sr.start < edit.inner_style_range.end && edit.inner_style_range.start < sr.end {
                style.bold |= st.bold;
                style.italic |= st.italic;
                style.strike |= st.strike;
            }
        }
        style.link = true;
        style.file_link = true;

        let link_start = out.display.len();
        let icon_prefix = out.push_skip(ICON_PAD);
        out.push(&edit.label, style);
        let link_end = out.display.len();
        out.links.push(LinkSpan {
            range: link_start..link_end,
            icon_prefix: Some(icon_prefix),
            target: edit.target.clone(),
        });

        replaced_ranges.push(s..e);
        if !edit.from_code_span {
            replaced_links.push(s..e);
        }
        cursor = e;
    }
    if cursor < rich.display.len() {
        let new_start = out.display.len();
        out.display.push_str(&rich.display[cursor..]);
        unchanged_segments.push((cursor..rich.display.len(), new_start));
    }

    let map_unchanged = |old_range: &Range<usize>| -> Option<Range<usize>> {
        if replaced_ranges
            .iter()
            .any(|rr| rr.start < old_range.end && old_range.start < rr.end)
        {
            return None;
        }
        let seg = unchanged_segments
            .iter()
            .find(|(seg_r, _)| seg_r.start <= old_range.start && old_range.end <= seg_r.end)?;
        let off = seg.1;
        Some((off + (old_range.start - seg.0.start))..(off + (old_range.end - seg.0.start)))
    };

    for (seg_r, new_start) in &unchanged_segments {
        for (sr, st) in &rich.spans {
            let s = sr.start.max(seg_r.start);
            let e = sr.end.min(seg_r.end);
            if s < e {
                let ns = *new_start + (s - seg_r.start);
                let ne = *new_start + (e - seg_r.start);
                out.spans.push((ns..ne, *st));
            }
        }
    }

    for pill in &rich.code_pills {
        if let Some(nr) = map_unchanged(pill) {
            out.code_pills.push(nr);
        }
    }
    for pill in &rich.kbd_pills {
        if let Some(nr) = map_unchanged(pill) {
            out.kbd_pills.push(nr);
        }
    }
    for cr in &rich.code_runs {
        if let Some(nr) = map_unchanged(cr) {
            out.code_runs.push(nr);
        }
    }
    for cs in &rich.code_spans {
        if let (Some(np), Some(nc)) = (map_unchanged(&cs.pill), map_unchanged(&cs.code)) {
            out.code_spans.push(CodeSpan {
                pill: np,
                code: nc,
                style: cs.style,
            });
        }
    }
    for skip in &rich.skip_copy {
        if let Some(nr) = map_unchanged(skip) {
            out.skip_copy.push(nr);
        }
    }
    for link in &rich.links {
        if replaced_links.contains(&link.range) {
            continue;
        }
        if let Some(nr) = map_unchanged(&link.range) {
            let icon_prefix = link
                .icon_prefix
                .as_ref()
                .and_then(|p| map_unchanged(p));
            out.links.push(LinkSpan {
                range: nr,
                icon_prefix,
                target: link.target.clone(),
            });
        }
    }
    for f in &rich.formulas {
        if let Some(nr) = map_unchanged(&f.range) {
            out.formulas.push(FormulaSpan {
                range: nr,
                source: f.source.clone(),
            });
        }
    }
    for s in &rich.scripts {
        if let Some(nr) = map_unchanged(&s.range) {
            out.scripts.push(ScriptSpan {
                range: nr,
                text: s.text.clone(),
                sup: s.sup,
            });
        }
    }

    out.spans.sort_by_key(|(r, _)| (r.start, r.end));
    out.links.sort_by_key(|l| l.range.start);
    out.skip_copy.sort_by_key(|r| r.start);
    out
}

/// 将一条回复内命中工作区文件的行内代码/纯文本路径/原始路径链接升级为 AGY 风格的文件图标短引用。
pub(super) fn resolve_blocks_for_index(
    blocks: &[Block],
    index: Option<&FileIndex>,
) -> Arc<Vec<Block>> {
    let mut basename_paths: HashMap<String, Vec<String>> = HashMap::new();
    visit_rich_texts(blocks, &mut |rich| {
        for link in &rich.links {
            if let LinkTarget::File { raw, is_dir, .. } = &link.target {
                let label_start = link
                    .icon_prefix
                    .as_ref()
                    .map_or(link.range.start, |p| p.end);
                let label = &rich.display[label_start..link.range.end];
                let (norm_rel, resolved_dir) = normalize_key_rel(raw, index);
                let (rewrite, _) = link_label_mode(label, &norm_rel, *is_dir || resolved_dir);
                if rewrite {
                    register_basename(&mut basename_paths, &norm_rel, *is_dir || resolved_dir);
                }
            }
        }
        if let Some(idx) = index {
            for cs in &rich.code_spans {
                if let Some(res) = idx.resolve(&rich.display[cs.code.clone()], true) {
                    register_basename(&mut basename_paths, &res.rel, res.is_dir);
                }
            }
            for (_, res) in find_plain_file_candidates(rich, idx) {
                register_basename(&mut basename_paths, &res.rel, res.is_dir);
            }
        }
    });

    if basename_paths.is_empty() && index.is_none() {
        return Arc::new(blocks.to_vec());
    }

    let mut out = blocks.to_vec();
    visit_rich_texts_mut(&mut out, &mut |rich| {
        let edits = collect_edits_for_rich(rich, index, &basename_paths);
        if !edits.is_empty() {
            *rich = apply_citation_edits(rich, &edits);
        }
    });
    Arc::new(out)
}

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
                extract_rich_line(row_ix, item_id, block_ix, 0, &block.rich, sel, start, end, out);
            }
            BlockKind::Code { language, raw } => {
                let code = raw.trim_end_matches('\n');
                let seg = SegId::new(row_ix, item_id, block_ix, 0, 0);
                let is_mermaid_diagram = mermaid::is_mermaid_lang(language)
                    && mermaid::parse(code).is_ok()
                    && !view.folded(Fold::MermaidSource, block_fold_key(item_id, block_ix), false);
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

fn diff_highlights_and_tints(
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

        if line.starts_with("+++")
            || line.starts_with("---")
            || line.starts_with("diff --git")
        {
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

fn inline_code_color(p: Theme) -> u32 {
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
    Waiting { _task: gpui::Task<()> },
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
                let icon_size = (f32::from(rect.size.width) - 3.0).clamp(11.0, 14.0);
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
                    Bounds::new(tint.row_rect.origin, size(px(2.5), tint.row_rect.size.height)),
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
                                        check_visible_and_update: Rc::new(
                                            move |_, window, _| {
                                                let pos = window.mouse_position();
                                                bounds.contains(&pos)
                                                    && check_layout
                                                        .index_for_position(pos)
                                                        .is_ok_and(|ix| check_range.contains(&ix))
                                            },
                                        ),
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
        let tooltip_active = prepaint
            .tooltip_state
            .as_ref()
            .map(|s| s.active.clone());
        let tooltip_hovered = prepaint
            .tooltip_state
            .as_ref()
            .map(|s| s.hovered.clone());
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
            let link = layout.index_for_position(event.position).ok().and_then(|ok| {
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
pub(super) fn plain_selectable(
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

fn table_widths(rows: &[Block]) -> Vec<f32> {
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
            (chars as f32 * BODY_SIZE * 0.62 + 24.).clamp(84., 380.)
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
                let px_size = size.round().clamp(8., 72.) as u8;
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
                        .text_size(px(script_size))
                        .line_height(px(script_lh))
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
                .min_h(px(line_h))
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
                    .w(px(14.))
                    .justify_center()
                    .mr(px(4.))
                    .text_color(rgb(p.muted))
                    .child(glyph)
            }
            ListMarker::Ordered(s) => {
                let width = (s.chars().count().max(2) as f32 * 7.8 + 6.).clamp(20., 44.);
                div()
                    .flex_none()
                    .w(px(width))
                    .pr(px(5.))
                    .text_color(rgb(p.muted))
                    .child(s.clone())
            }
            ListMarker::Task(checked) => div()
                .flex_none()
                .w(px(18.))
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
        content = content.pl(px(18.));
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
                if p.light_surface() { 0xd97706 } else { 0xf59e0b },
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
                mermaid_fallback = Some(ui.t(
                    "图表过大，已显示源码",
                    "Diagram too large, showing source",
                ));
            }
            Err(mermaid::MermaidError::ParseFailed) => {
                mermaid_fallback = Some(ui.t(
                    "语法未识别，已显示源码",
                    "Unrecognized syntax, showing source",
                ));
            }
        }
    }

    let show_mermaid_diagram = mermaid_diagram.is_some()
        && !view.folded(Fold::MermaidSource, fold_key, false);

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
                if language.is_empty() { "text" } else { language },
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
        let ui_font: SharedString = ui.prefs.appearance.ui_font().to_owned().into();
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
                    .child(mermaid::mermaid_element(canvas_id, diagram, 1.0, ui_font, p)),
            )
    } else {
        let code_el: AnyElement = if super::box_grid::has_box_drawing(&code_text) {
            super::box_grid::box_grid_element(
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
                    .text_size(px(CODE_SIZE))
                    .line_height(px(CODE_LINE))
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
pub(super) fn render_blocks(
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
        ui, tab_id, view, row_ix, item_id, &resolved, &mut flat_ix, &mono, p, cx,
    );
    body.id(("chat-md", (tab_id << 32 | item_id) as usize))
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
            let widths = table_widths(table_slice);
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
                        .text_size(px(13.5))
                        .line_height(px(20.))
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
                                13.5, mono, p, cx,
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
            BlockKind::DisplayMath { source } => col()
                .w_full()
                .min_w_0()
                .items_center()
                .py(px(6.))
                .child(math::element(source.clone(), true, 16, p.text)),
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
                                        text(label, 12.5, accent)
                                            .font_weight(FontWeight::SEMIBOLD),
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
                let toggle_id = ElementId::Name(
                    format!("chat-details-{tab_id}-{item_id}-{block_ix}").into(),
                );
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
                            .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted).flex_none())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(BODY_SIZE))
                                    .line_height(px(BODY_LINE))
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
                        el.child(div().w_full().min_w_0().px(px(12.)).py(px(10.)).child(inner))
                    })
            }
            BlockKind::Heading(level) => {
                let (size, lh) = heading_style(*level);
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(size))
                    .line_height(px(lh))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .whitespace_normal()
                    .child(render_rich_flow(
                        tab_id, view, row_ix, item_id, block_ix, 0, &block.rich, true, size,
                        mono, p, cx,
                    ))
            }
            BlockKind::Paragraph => div()
                .w_full()
                .min_w_0()
                .text_size(px(BODY_SIZE))
                .line_height(px(BODY_LINE))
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

#[cfg(test)]
mod tests;
