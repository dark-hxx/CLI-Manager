//! 原生离线 Mermaid 图表解析、GPUI 精确测宽排版与矢量绘制（支持 flowchart/graph、sequenceDiagram、stateDiagram）。
use crate::{settings::mix, style::*};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, FontWeight, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId,
    ParentElement, PathBuilder, Pixels, Point, SharedString, ShapedLine, Size, Stateful,
    StatefulInteractiveElement, Styled, TextAlign, TextRun, Window, div, fill, font, point, px,
    rgb, rgba, size,
};
use std::{collections::HashMap, sync::Arc};

const MAX_BYTES: usize = 64 * 1024;
const MAX_NODES: usize = 128;
const MAX_EDGES: usize = 256;
const MAX_MESSAGES: usize = 256;
const MAX_SUBGRAPHS: usize = 32;
const MAX_SUBGRAPH_DEPTH: usize = 4;

const SCALE_MIN: f32 = 0.5;
const SCALE_MAX: f32 = 2.5;
const SCALE_STEP: f32 = 0.2;

/// 对话区点击「放大」后展示的 Mermaid 灯箱状态。
#[derive(Clone, Debug)]
pub(crate) struct MermaidZoom {
    pub source: String,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MermaidError {
    Unsupported(String),
    ParseFailed,
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Td,
    Bt,
    Lr,
    Rl,
}

impl Direction {
    fn from_token(tok: &str) -> Option<Self> {
        match tok.to_ascii_uppercase().as_str() {
            "TD" | "TB" => Some(Self::Td),
            "BT" => Some(Self::Bt),
            "LR" => Some(Self::Lr),
            "RL" => Some(Self::Rl),
            _ => None,
        }
    }

    fn is_horizontal(self) -> bool {
        matches!(self, Self::Lr | Self::Rl)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeShape {
    Bare,
    Rect,
    Round,
    Stadium,
    Diamond,
    Hexagon,
    Circle,
    DoubleCircle,
    Subroutine,
    Cylinder,
    Parallelogram,
    Asymmetric,
    StartState,
    EndState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EdgeStyle {
    Solid,
    Dotted,
    Thick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArrowKind {
    None,
    Forward,
    Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: NodeShape,
    pub fill_color: Option<u32>,
    pub stroke_color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowEdge {
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub style: EdgeStyle,
    pub arrow: ArrowKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowSubgraph {
    pub id: String,
    pub title: String,
    pub parent: Option<usize>,
    pub nodes: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowGraph {
    pub direction: Direction,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub subgraphs: Vec<FlowSubgraph>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqParticipant {
    pub id: String,
    pub label: String,
    pub is_actor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeqArrowKind {
    Filled,
    Open,
    Cross,
    Async,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotePos {
    LeftOf,
    RightOf,
    Over,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SeqRow {
    Message {
        from: usize,
        to: usize,
        label: String,
        dashed: bool,
        kind: SeqArrowKind,
    },
    Note {
        pos: NotePos,
        left_p: usize,
        right_p: usize,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqActivation {
    pub participant: usize,
    pub start_row: usize,
    pub end_row: usize,
    pub level: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqGroup {
    pub kind: String,
    pub label: String,
    pub start_row: usize,
    pub end_row: usize,
    pub dividers: Vec<(usize, String)>,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqGraph {
    pub participants: Vec<SeqParticipant>,
    pub rows: Vec<SeqRow>,
    pub activations: Vec<SeqActivation>,
    pub groups: Vec<SeqGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Diagram {
    Flow(FlowGraph),
    State(FlowGraph),
    Sequence(SeqGraph),
}

pub(super) fn is_mermaid_lang(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("mermaid") || lang.eq_ignore_ascii_case("mmd")
}

pub(super) fn diagram_kind_label(diagram: &Diagram) -> &'static str {
    match diagram {
        Diagram::Flow(_) => "flowchart",
        Diagram::Sequence(_) => "sequence",
        Diagram::State(_) => "state",
    }
}

fn clean_label_text(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let with_breaks = unquoted
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR />", "\n")
        .replace("<br>", "\n")
        .replace("<BR>", "\n")
        .replace("\\n", "\n");
    with_breaks
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_comment_outside_quotes(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_quote = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' && in_quote {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if !in_quote && b == b'%' && bytes.get(i + 1) == Some(&b'%') {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn preprocess(source: &str) -> Vec<String> {
    let trimmed = source.trim_start_matches('\u{feff}');
    let mut lines: Vec<&str> = trimmed.lines().collect();
    if lines.first().is_some_and(|l| l.trim() == "---")
        && let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---")
    {
        lines.drain(..=end + 1);
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut in_directive = false;
    for raw in lines {
        let mut s = raw.trim();
        if in_directive {
            if let Some(end) = s.find("}%%") {
                s = &s[end + 3..];
                in_directive = false;
            } else {
                continue;
            }
        }
        if let Some(start) = s.find("%%{") {
            let before = s[..start].trim();
            if let Some(end_rel) = s[start + 3..].find("}%%") {
                let after = s[start + 3 + end_rel + 3..].trim();
                let combined = format!("{before} {after}");
                let cleaned = strip_comment_outside_quotes(combined.trim()).trim();
                if !cleaned.is_empty() {
                    out.push(cleaned.to_owned());
                }
                continue;
            } else {
                in_directive = true;
                if !before.is_empty() {
                    out.push(before.to_owned());
                }
                continue;
            }
        }
        let cleaned = strip_comment_outside_quotes(s).trim();
        if !cleaned.is_empty() {
            out.push(cleaned.to_owned());
        }
    }
    out
}

fn split_semicolons(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_quote = false;
    let mut bracket = 0i32;
    let mut paren = 0i32;
    let mut brace = 0i32;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_quote = !in_quote,
            '[' if !in_quote => bracket += 1,
            ']' if !in_quote => bracket = (bracket - 1).max(0),
            '(' if !in_quote => paren += 1,
            ')' if !in_quote => paren = (paren - 1).max(0),
            '{' if !in_quote => brace += 1,
            '}' if !in_quote => brace = (brace - 1).max(0),
            ';' if !in_quote && bracket == 0 && paren == 0 && brace == 0 => {
                let part = line[start..i].trim();
                if !part.is_empty() {
                    out.push(part.to_owned());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = line[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
    }
    out
}

const UNSUPPORTED_HEADERS: &[&str] = &[
    "classDiagram",
    "erDiagram",
    "gantt",
    "pie",
    "journey",
    "gitGraph",
    "mindmap",
    "timeline",
    "quadrantChart",
    "requirementDiagram",
    "C4Context",
    "C4Container",
    "C4Component",
    "C4Dynamic",
    "C4Deployment",
    "sankey-beta",
    "xychart-beta",
    "block-beta",
    "kanban",
    "packet-beta",
    "architecture-beta",
    "zenuml",
];

pub(super) fn parse(source: &str) -> Result<Diagram, MermaidError> {
    if source.len() > MAX_BYTES {
        return Err(MermaidError::TooLarge);
    }
    let lines = preprocess(source);
    let Some(first) = lines.first() else {
        return Err(MermaidError::ParseFailed);
    };
    let head = first
        .split(|c: char| c.is_whitespace() || c == ';' || c == ':')
        .next()
        .unwrap_or("");
    if head.eq_ignore_ascii_case("flowchart") || head.eq_ignore_ascii_case("graph") {
        return parse_flowchart(&lines).map(Diagram::Flow);
    }
    if head.eq_ignore_ascii_case("stateDiagram") || head.eq_ignore_ascii_case("stateDiagram-v2") {
        return parse_state_diagram(&lines).map(Diagram::State);
    }
    if head.eq_ignore_ascii_case("sequenceDiagram") {
        return parse_sequence_diagram(&lines).map(Diagram::Sequence);
    }
    if let Some(known) = UNSUPPORTED_HEADERS
        .iter()
        .find(|h| h.eq_ignore_ascii_case(head))
    {
        return Err(MermaidError::Unsupported((*known).to_owned()));
    }
    Err(MermaidError::ParseFailed)
}

struct FlowBuilder {
    direction: Direction,
    nodes: Vec<FlowNode>,
    index: HashMap<String, usize>,
    edges: Vec<FlowEdge>,
    subgraphs: Vec<FlowSubgraph>,
    sub_stack: Vec<usize>,
}

impl FlowBuilder {
    fn new(direction: Direction) -> Self {
        Self {
            direction,
            nodes: Vec::new(),
            index: HashMap::new(),
            edges: Vec::new(),
            subgraphs: Vec::new(),
            sub_stack: Vec::new(),
        }
    }

    fn ensure_node(
        &mut self,
        id: &str,
        label: Option<&str>,
        shape: NodeShape,
    ) -> Result<usize, MermaidError> {
        let idx = if let Some(&existing) = self.index.get(id) {
            if shape != NodeShape::Bare && self.nodes[existing].shape == NodeShape::Bare {
                self.nodes[existing].shape = shape;
                if let Some(lbl) = label {
                    self.nodes[existing].label = clean_label_text(lbl);
                }
            }
            existing
        } else {
            if self.nodes.len() >= MAX_NODES {
                return Err(MermaidError::TooLarge);
            }
            let idx = self.nodes.len();
            let resolved_label = match label {
                Some(l) if !l.trim().is_empty() => clean_label_text(l),
                _ => id.to_owned(),
            };
            let resolved_shape = if shape == NodeShape::Bare {
                NodeShape::Rect
            } else {
                shape
            };
            self.nodes.push(FlowNode {
                id: id.to_owned(),
                label: resolved_label,
                shape: if shape == NodeShape::Bare {
                    NodeShape::Bare
                } else {
                    resolved_shape
                },
                fill_color: None,
                stroke_color: None,
            });
            self.index.insert(id.to_owned(), idx);
            idx
        };

        for &sg in &self.sub_stack {
            let list = &mut self.subgraphs[sg].nodes;
            if !list.contains(&idx) {
                list.push(idx);
            }
        }
        Ok(idx)
    }

    fn add_edge(
        &mut self,
        from: usize,
        to: usize,
        label: String,
        style: EdgeStyle,
        arrow: ArrowKind,
    ) -> Result<(), MermaidError> {
        if self.edges.len() >= MAX_EDGES {
            return Err(MermaidError::TooLarge);
        }
        self.edges.push(FlowEdge {
            from,
            to,
            label: clean_label_text(&label),
            style,
            arrow,
        });
        Ok(())
    }

    fn finish(mut self) -> FlowGraph {
        for n in &mut self.nodes {
            if n.shape == NodeShape::Bare {
                n.shape = NodeShape::Rect;
            }
        }
        FlowGraph {
            direction: self.direction,
            nodes: self.nodes,
            edges: self.edges,
            subgraphs: self.subgraphs,
        }
    }
}

fn find_delim_close(s: &str, open_len: usize, close: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let close_b = close.as_bytes();
    let mut in_quote = false;
    let mut i = open_len;
    while i + close_b.len() <= bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if !in_quote && &bytes[i..i + close_b.len()] == close_b {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_node_expr<'a>(s: &'a str, fb: &mut FlowBuilder) -> Result<Option<(usize, &'a str)>, MermaidError> {
    let s = s.trim_start();
    if s.is_empty() {
        return Ok(None);
    }
    // 识别节点 ID，停在定界符、空白、& 或边连接符之前。
    let mut id_end = 0usize;
    let mut chars = s.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch.is_whitespace() || matches!(ch, '[' | '(' | '{' | '>' | '&' | ';') {
            break;
        }
        if ch == '<' || ch == '=' {
            break;
        }
        if ch == '-' {
            let rest = &s[i..];
            if rest.starts_with("--") || rest.starts_with("-.") || rest.starts_with("->") {
                break;
            }
        }
        if ch == ':' && s[i..].starts_with(":::") {
            break;
        }
        id_end = i + ch.len_utf8();
    }
    if id_end == 0 {
        return Ok(None);
    }
    let id = &s[..id_end];
    let mut rest = &s[id_end..];

    let mut parsed_shape = NodeShape::Bare;
    let mut parsed_label: Option<String> = None;

    const DELIMS: &[(&str, &str, NodeShape)] = &[
        ("(((", ")))", NodeShape::DoubleCircle),
        ("((", "))", NodeShape::Circle),
        ("([", "])", NodeShape::Stadium),
        ("[[", "]]", NodeShape::Subroutine),
        ("[(", ")]", NodeShape::Cylinder),
        ("{{", "}}", NodeShape::Hexagon),
        ("[/", "/]", NodeShape::Parallelogram),
        ("[\\", "\\]", NodeShape::Parallelogram),
        (">", "]", NodeShape::Asymmetric),
        ("[", "]", NodeShape::Rect),
        ("(", ")", NodeShape::Round),
        ("{", "}", NodeShape::Diamond),
    ];

    for &(open, close, shape) in DELIMS {
        if rest.starts_with(open)
            && let Some(end_ix) = find_delim_close(rest, open.len(), close)
        {
            parsed_shape = shape;
            parsed_label = Some(rest[open.len()..end_ix].to_owned());
            rest = &rest[end_ix + close.len()..];
            break;
        }
    }

    // 跳过可选 :::class 后缀。
    let rest_trim = rest.trim_start();
    if let Some(after_cls) = rest_trim.strip_prefix(":::") {
        let cls_len = after_cls
            .find(|c: char| c.is_whitespace() || matches!(c, '&' | ';'))
            .unwrap_or(after_cls.len());
        rest = &after_cls[cls_len..];
    }

    let node_ix = fb.ensure_node(id, parsed_label.as_deref(), parsed_shape)?;
    Ok(Some((node_ix, rest)))
}

fn parse_node_group<'a>(
    mut s: &'a str,
    fb: &mut FlowBuilder,
) -> Result<Option<(Vec<usize>, &'a str)>, MermaidError> {
    let Some((first, mut rest)) = parse_node_expr(s, fb)? else {
        return Ok(None);
    };
    let mut group = vec![first];
    loop {
        let trimmed = rest.trim_start();
        let Some(after_amp) = trimmed.strip_prefix('&') else {
            s = rest;
            break;
        };
        let Some((next, next_rest)) = parse_node_expr(after_amp, fb)? else {
            s = rest;
            break;
        };
        group.push(next);
        rest = next_rest;
    }
    Ok(Some((group, s)))
}

struct ParsedEdge<'a> {
    style: EdgeStyle,
    arrow: ArrowKind,
    label: String,
    rest: &'a str,
}

fn parse_pipe_label<'a>(s: &'a str) -> (String, &'a str) {
    let trimmed = s.trim_start();
    if let Some(after) = trimmed.strip_prefix('|')
        && let Some(end) = after.find('|')
    {
        return (after[..end].trim().to_owned(), &after[end + 1..]);
    }
    (String::new(), s)
}

fn parse_edge_op(input: &str) -> Option<ParsedEdge<'_>> {
    let mut s = input.trim_start();
    let has_left_arrow = if let Some(after) = s.strip_prefix('<') {
        s = after;
        true
    } else {
        false
    };

    // 1. 虚线带字: `-. text .->` 或 `-. text .-`
    if s.starts_with("-.") && !s.starts_with("-.->") && !s.starts_with("-.-") {
        if let Some(end) = s[2..].find(".->") {
            let label = s[2..2 + end].trim().to_owned();
            return Some(ParsedEdge {
                style: EdgeStyle::Dotted,
                arrow: if has_left_arrow {
                    ArrowKind::Both
                } else {
                    ArrowKind::Forward
                },
                label,
                rest: &s[2 + end + 3..],
            });
        }
        if let Some(end) = s[2..].find(".-") {
            let label = s[2..2 + end].trim().to_owned();
            return Some(ParsedEdge {
                style: EdgeStyle::Dotted,
                arrow: if has_left_arrow {
                    ArrowKind::Both
                } else {
                    ArrowKind::None
                },
                label,
                rest: &s[2 + end + 2..],
            });
        }
    }

    // 2. 粗线带字: `== text ==>` 或 `== text ===`
    if s.starts_with("==") && !s.starts_with("==>") && !s.starts_with("===") {
        if let Some(end) = s[2..].find("==>") {
            let label = s[2..2 + end].trim().to_owned();
            return Some(ParsedEdge {
                style: EdgeStyle::Thick,
                arrow: if has_left_arrow {
                    ArrowKind::Both
                } else {
                    ArrowKind::Forward
                },
                label,
                rest: &s[2 + end + 3..],
            });
        }
        if let Some(end) = s[2..].find("===") {
            let label = s[2..2 + end].trim().to_owned();
            return Some(ParsedEdge {
                style: EdgeStyle::Thick,
                arrow: if has_left_arrow {
                    ArrowKind::Both
                } else {
                    ArrowKind::None
                },
                label,
                rest: &s[2 + end + 3..],
            });
        }
    }

    // 3. 实线带字: `-- text -->` 或 `-- text ---`
    if let Some(after_dash) = s.strip_prefix("--")
        && !after_dash.starts_with(['-', '>', 'x', 'o'])
    {
        let arrow_pos = after_dash.find("-->");
        let line_pos = after_dash.find("---");
        match (arrow_pos, line_pos) {
            (Some(a), l) if l.is_none_or(|lp| a <= lp) => {
                let label = after_dash[..a].trim().to_owned();
                return Some(ParsedEdge {
                    style: EdgeStyle::Solid,
                    arrow: if has_left_arrow {
                        ArrowKind::Both
                    } else {
                        ArrowKind::Forward
                    },
                    label,
                    rest: &after_dash[a + 3..],
                });
            }
            (_, Some(l)) => {
                let label = after_dash[..l].trim().to_owned();
                return Some(ParsedEdge {
                    style: EdgeStyle::Solid,
                    arrow: if has_left_arrow {
                        ArrowKind::Both
                    } else {
                        ArrowKind::None
                    },
                    label,
                    rest: &after_dash[l + 3..],
                });
            }
            _ => {}
        }
    }

    // 4. 常规连线（允许变长 `---->` / `====>`）与可选 `|label|`
    let bytes = s.as_bytes();
    if bytes.starts_with(b"-.") {
        let mut pos = 2usize;
        while bytes.get(pos) == Some(&b'.') || bytes.get(pos) == Some(&b'-') {
            pos += 1;
        }
        let arrow = if bytes.get(pos) == Some(&b'>') {
            pos += 1;
            if has_left_arrow {
                ArrowKind::Both
            } else {
                ArrowKind::Forward
            }
        } else {
            ArrowKind::None
        };
        if pos >= 3 {
            let (label, rest) = parse_pipe_label(&s[pos..]);
            return Some(ParsedEdge {
                style: EdgeStyle::Dotted,
                arrow,
                label,
                rest,
            });
        }
    }

    if bytes.starts_with(b"==") {
        let mut pos = 2usize;
        while bytes.get(pos) == Some(&b'=') {
            pos += 1;
        }
        let arrow = if bytes.get(pos) == Some(&b'>') {
            pos += 1;
            if has_left_arrow {
                ArrowKind::Both
            } else {
                ArrowKind::Forward
            }
        } else {
            ArrowKind::None
        };
        if pos >= 3 {
            let (label, rest) = parse_pipe_label(&s[pos..]);
            return Some(ParsedEdge {
                style: EdgeStyle::Thick,
                arrow,
                label,
                rest,
            });
        }
    }

    if bytes.starts_with(b"--") {
        let mut pos = 2usize;
        while bytes.get(pos) == Some(&b'-') {
            pos += 1;
        }
        let arrow = match bytes.get(pos) {
            Some(b'>' | b'x' | b'o') => {
                pos += 1;
                if has_left_arrow {
                    ArrowKind::Both
                } else {
                    ArrowKind::Forward
                }
            }
            _ => ArrowKind::None,
        };
        if pos >= 3 || matches!(arrow, ArrowKind::Forward | ArrowKind::Both) {
            let (label, rest) = parse_pipe_label(&s[pos..]);
            return Some(ParsedEdge {
                style: EdgeStyle::Solid,
                arrow,
                label,
                rest,
            });
        }
    }

    None
}

fn parse_hex_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else if hex.len() == 3 {
        let mut out = 0u32;
        for ch in hex.bytes() {
            let v = u32::from(match ch {
                b'0'..=b'9' => ch - b'0',
                b'a'..=b'f' => ch - b'a' + 10,
                b'A'..=b'F' => ch - b'A' + 10,
                _ => return None,
            });
            out = (out << 8) | (v << 4) | v;
        }
        Some(out)
    } else {
        None
    }
}

fn parse_flow_style_stmt(rest: &str, fb: &mut FlowBuilder) {
    let mut parts = rest.trim().splitn(2, char::is_whitespace);
    let Some(target) = parts.next() else {
        return;
    };
    let Some(attrs) = parts.next() else {
        return;
    };
    let Some(&idx) = fb.index.get(target) else {
        return;
    };
    for kv in attrs.split(',') {
        let Some((k, v)) = kv.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.eq_ignore_ascii_case("fill")
            && let Some(c) = parse_hex_color(val)
        {
            fb.nodes[idx].fill_color = Some(c);
        } else if key.eq_ignore_ascii_case("stroke")
            && let Some(c) = parse_hex_color(val)
        {
            fb.nodes[idx].stroke_color = Some(c);
        }
    }
}

fn parse_subgraph_header(rest: &str) -> (String, String) {
    let rest = rest.trim();
    if rest.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(open) = rest.find('[')
        && let Some(close) = find_delim_close(rest, open + 1, "]")
    {
        let id = rest[..open].trim().to_owned();
        let title = clean_label_text(&rest[open + 1..close]);
        return (if id.is_empty() { title.clone() } else { id }, title);
    }
    let clean = clean_label_text(rest);
    (clean.clone(), clean)
}

fn parse_flowchart(lines: &[String]) -> Result<FlowGraph, MermaidError> {
    let first = &lines[0];
    let mut tokens = first.split_whitespace();
    let _header = tokens.next();
    let dir = tokens
        .next()
        .and_then(|t| Direction::from_token(t.trim_end_matches(';')))
        .unwrap_or(Direction::Td);
    let mut fb = FlowBuilder::new(dir);

    // 首行分号之后若还有语句一并解析。
    let mut statements = Vec::new();
    let mut first_parts = split_semicolons(first);
    if first_parts.len() > 1 {
        statements.extend(first_parts.drain(1..));
    }
    for line in lines.iter().skip(1) {
        statements.extend(split_semicolons(line));
    }

    for stmt in statements {
        let s = stmt.trim();
        if s.is_empty() {
            continue;
        }
        let first_word = s.split_whitespace().next().unwrap_or("");
        if first_word.eq_ignore_ascii_case("subgraph") {
            if fb.subgraphs.len() < MAX_SUBGRAPHS && fb.sub_stack.len() < MAX_SUBGRAPH_DEPTH {
                let (id, title) = parse_subgraph_header(&s[first_word.len()..]);
                let parent = fb.sub_stack.last().copied();
                let sg_idx = fb.subgraphs.len();
                fb.subgraphs.push(FlowSubgraph {
                    id,
                    title,
                    parent,
                    nodes: Vec::new(),
                });
                fb.sub_stack.push(sg_idx);
            }
            continue;
        }
        if s.eq_ignore_ascii_case("end") {
            fb.sub_stack.pop();
            continue;
        }
        if first_word.eq_ignore_ascii_case("direction") {
            if fb.sub_stack.is_empty()
                && let Some(tok) = s.split_whitespace().nth(1)
                && let Some(d) = Direction::from_token(tok)
            {
                fb.direction = d;
            }
            continue;
        }
        if first_word.eq_ignore_ascii_case("style") {
            parse_flow_style_stmt(&s[first_word.len()..], &mut fb);
            continue;
        }
        if matches!(
            first_word.to_ascii_lowercase().as_str(),
            "classdef" | "class" | "linkstyle" | "click" | "acctitle" | "accdescr"
        ) {
            continue;
        }

        let Some((mut current_group, mut rest)) = parse_node_group(s, &mut fb)? else {
            continue;
        };
        while let Some(edge) = parse_edge_op(rest) {
            let Some((next_group, next_rest)) = parse_node_group(edge.rest, &mut fb)? else {
                break;
            };
            for &from in &current_group {
                for &to in &next_group {
                    fb.add_edge(from, to, edge.label.clone(), edge.style, edge.arrow)?;
                }
            }
            current_group = next_group;
            rest = next_rest;
        }
    }

    if fb.nodes.is_empty() {
        return Err(MermaidError::ParseFailed);
    }
    Ok(fb.finish())
}

fn state_node_id(
    token: &str,
    is_target: bool,
    scope: &mut Vec<(Option<usize>, Option<usize>)>,
    fb: &mut FlowBuilder,
) -> Result<usize, MermaidError> {
    if token != "[*]" {
        return fb.ensure_node(token, None, NodeShape::Round);
    }
    let depth = fb.sub_stack.len();
    if scope.len() <= depth {
        scope.resize(depth + 1, (None, None));
    }
    if is_target {
        if let Some(id) = scope[depth].1 {
            return Ok(id);
        }
        let name = format!("__state_end_{depth}");
        let idx = fb.ensure_node(&name, Some(""), NodeShape::EndState)?;
        scope[depth].1 = Some(idx);
        Ok(idx)
    } else {
        if let Some(id) = scope[depth].0 {
            return Ok(id);
        }
        let name = format!("__state_start_{depth}");
        let idx = fb.ensure_node(&name, Some(""), NodeShape::StartState)?;
        scope[depth].0 = Some(idx);
        Ok(idx)
    }
}

fn parse_state_diagram(lines: &[String]) -> Result<FlowGraph, MermaidError> {
    let mut fb = FlowBuilder::new(Direction::Td);
    let mut pseudo_scope: Vec<(Option<usize>, Option<usize>)> = vec![(None, None)];

    let mut statements = Vec::new();
    let mut first_parts = split_semicolons(&lines[0]);
    if first_parts.len() > 1 {
        statements.extend(first_parts.drain(1..));
    }
    for line in lines.iter().skip(1) {
        statements.extend(split_semicolons(line));
    }

    for stmt in statements {
        let s = stmt.trim();
        if s.is_empty() || s == "--" {
            continue;
        }
        let first_word = s.split_whitespace().next().unwrap_or("");
        if first_word.eq_ignore_ascii_case("direction") {
            if fb.sub_stack.is_empty()
                && let Some(tok) = s.split_whitespace().nth(1)
                && let Some(d) = Direction::from_token(tok)
            {
                fb.direction = d;
            }
            continue;
        }
        if first_word.eq_ignore_ascii_case("note")
            || first_word.eq_ignore_ascii_case("classdef")
            || first_word.eq_ignore_ascii_case("class")
            || first_word.eq_ignore_ascii_case("hide")
        {
            continue;
        }
        if s == "}" {
            let depth = fb.sub_stack.len();
            if depth < pseudo_scope.len() {
                pseudo_scope[depth] = (None, None);
            }
            fb.sub_stack.pop();
            continue;
        }
        if let Some(after_state) = s
            .strip_prefix("state ")
            .or_else(|| s.strip_prefix("STATE "))
        {
            let rest = after_state.trim();
            if let Some(open_brace) = rest.strip_suffix('{') {
                let header = open_brace.trim();
                let (id, title) = if let Some((lbl, id_part)) = header.rsplit_once(" as ") {
                    (id_part.trim().to_owned(), clean_label_text(lbl))
                } else {
                    let clean = clean_label_text(header);
                    (clean.clone(), clean)
                };
                if fb.subgraphs.len() < MAX_SUBGRAPHS && fb.sub_stack.len() < MAX_SUBGRAPH_DEPTH
                {
                    let sg_idx = fb.subgraphs.len();
                    let parent = fb.sub_stack.last().copied();
                    fb.subgraphs.push(FlowSubgraph {
                        id,
                        title,
                        parent,
                        nodes: Vec::new(),
                    });
                    fb.sub_stack.push(sg_idx);
                }
                continue;
            }
            if let Some((lbl, id_part)) = rest.rsplit_once(" as ") {
                let id = id_part.trim();
                if !id.is_empty() {
                    fb.ensure_node(id, Some(lbl), NodeShape::Round)?;
                }
                continue;
            }
            if let Some((id_part, stereo)) = rest.split_once("<<") {
                let id = id_part.trim();
                let shape = if stereo.to_ascii_lowercase().contains("choice") {
                    NodeShape::Diamond
                } else {
                    NodeShape::Rect
                };
                if !id.is_empty() {
                    fb.ensure_node(id, Some(id), shape)?;
                }
                continue;
            }
            continue;
        }

        if let Some((left, right_all)) = s.split_once("-->") {
            let src_tok = left.trim();
            let (dst_tok, edge_label) = match right_all.split_once(':') {
                Some((d, l)) => (d.trim(), l.trim().to_owned()),
                None => (right_all.trim(), String::new()),
            };
            if !src_tok.is_empty() && !dst_tok.is_empty() {
                let from = state_node_id(src_tok, false, &mut pseudo_scope, &mut fb)?;
                let to = state_node_id(dst_tok, true, &mut pseudo_scope, &mut fb)?;
                fb.add_edge(from, to, edge_label, EdgeStyle::Solid, ArrowKind::Forward)?;
            }
            continue;
        }

        if let Some((id_part, desc)) = s.split_once(':') {
            let id = id_part.trim();
            if !id.is_empty() && id != "[*]" && !id.contains(char::is_whitespace) {
                let idx = fb.ensure_node(id, Some(id), NodeShape::Round)?;
                let d = clean_label_text(desc);
                if !d.is_empty() {
                    let cur = &mut fb.nodes[idx].label;
                    if cur == id {
                        *cur = format!("{id}\n{d}");
                    } else {
                        cur.push('\n');
                        cur.push_str(&d);
                    }
                }
            }
        }
    }

    if fb.nodes.is_empty() {
        return Err(MermaidError::ParseFailed);
    }
    Ok(fb.finish())
}

struct SeqBuilder {
    participants: Vec<SeqParticipant>,
    p_index: HashMap<String, usize>,
    rows: Vec<SeqRow>,
    active_stacks: HashMap<usize, Vec<usize>>,
    activations: Vec<SeqActivation>,
    group_stack: Vec<SeqGroup>,
    groups: Vec<SeqGroup>,
}

impl SeqBuilder {
    fn new() -> Self {
        Self {
            participants: Vec::new(),
            p_index: HashMap::new(),
            rows: Vec::new(),
            active_stacks: HashMap::new(),
            activations: Vec::new(),
            group_stack: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn ensure_participant(
        &mut self,
        id: &str,
        label: Option<&str>,
        is_actor: bool,
    ) -> Result<usize, MermaidError> {
        if let Some(&idx) = self.p_index.get(id) {
            if let Some(l) = label {
                self.participants[idx].label = clean_label_text(l);
            }
            if is_actor {
                self.participants[idx].is_actor = true;
            }
            return Ok(idx);
        }
        if self.participants.len() >= MAX_NODES {
            return Err(MermaidError::TooLarge);
        }
        let idx = self.participants.len();
        self.participants.push(SeqParticipant {
            id: id.to_owned(),
            label: label.map_or_else(|| id.to_owned(), clean_label_text),
            is_actor,
        });
        self.p_index.insert(id.to_owned(), idx);
        Ok(idx)
    }

    fn activate(&mut self, p_idx: usize, row: usize) {
        self.active_stacks.entry(p_idx).or_default().push(row);
    }

    fn deactivate(&mut self, p_idx: usize, row: usize) {
        if let Some(stack) = self.active_stacks.get_mut(&p_idx)
            && let Some(start_row) = stack.pop()
        {
            self.activations.push(SeqActivation {
                participant: p_idx,
                start_row,
                end_row: row.max(start_row),
                level: stack.len(),
            });
        }
    }

    fn finish(mut self) -> SeqGraph {
        let end = self.rows.len().saturating_sub(1);
        for (p_idx, stack) in std::mem::take(&mut self.active_stacks) {
            for (level, start_row) in stack.into_iter().enumerate() {
                self.activations.push(SeqActivation {
                    participant: p_idx,
                    start_row,
                    end_row: end.max(start_row),
                    level,
                });
            }
        }
        while let Some(mut g) = self.group_stack.pop() {
            g.end_row = self.rows.len();
            self.groups.push(g);
        }
        self.groups.sort_by_key(|g| (g.depth, g.start_row));
        SeqGraph {
            participants: self.participants,
            rows: self.rows,
            activations: self.activations,
            groups: self.groups,
        }
    }
}

const SEQ_ARROWS: &[(&str, bool, SeqArrowKind)] = &[
    ("-->>", true, SeqArrowKind::Filled),
    ("->>", false, SeqArrowKind::Filled),
    ("--x", true, SeqArrowKind::Cross),
    ("-x", false, SeqArrowKind::Cross),
    ("--)", true, SeqArrowKind::Async),
    ("-)", false, SeqArrowKind::Async),
    ("-->", true, SeqArrowKind::Open),
    ("->", false, SeqArrowKind::Open),
];

fn find_seq_arrow(s: &str) -> Option<(usize, usize, bool, SeqArrowKind)> {
    let mut best: Option<(usize, usize, bool, SeqArrowKind)> = None;
    for &(tok, dashed, kind) in SEQ_ARROWS {
        if let Some(pos) = s.find(tok)
            && best.is_none_or(|(b_pos, b_len, _, _)| {
                pos < b_pos || (pos == b_pos && tok.len() > b_len)
            })
        {
            best = Some((pos, tok.len(), dashed, kind));
        }
    }
    best
}

fn parse_sequence_diagram(lines: &[String]) -> Result<SeqGraph, MermaidError> {
    let mut sb = SeqBuilder::new();
    let mut statements = Vec::new();
    let mut first_parts = split_semicolons(&lines[0]);
    if first_parts.len() > 1 {
        statements.extend(first_parts.drain(1..));
    }
    for line in lines.iter().skip(1) {
        statements.extend(split_semicolons(line));
    }

    for stmt in statements {
        let s = stmt.trim();
        if s.is_empty() {
            continue;
        }
        let first_word = s.split_whitespace().next().unwrap_or("");
        let lower_word = first_word.to_ascii_lowercase();

        if matches!(lower_word.as_str(), "autonumber" | "title" | "box") {
            continue;
        }
        if matches!(lower_word.as_str(), "participant" | "actor") {
            let is_actor = lower_word == "actor";
            let rest = s[first_word.len()..].trim();
            let (id, label) = if let Some((l, r)) = rest.split_once(" as ") {
                (l.trim(), Some(r.trim()))
            } else {
                (rest, None)
            };
            if !id.is_empty() {
                sb.ensure_participant(id, label, is_actor)?;
            }
            continue;
        }
        if lower_word == "activate" {
            let id = s[first_word.len()..].trim();
            if !id.is_empty() {
                let p = sb.ensure_participant(id, None, false)?;
                let row = sb.rows.len();
                sb.activate(p, row);
            }
            continue;
        }
        if lower_word == "deactivate" {
            let id = s[first_word.len()..].trim();
            if let Some(&p) = sb.p_index.get(id) {
                let row = sb.rows.len().saturating_sub(1);
                sb.deactivate(p, row);
            }
            continue;
        }
        if matches!(
            lower_word.as_str(),
            "alt" | "opt" | "loop" | "par" | "critical" | "break" | "rect"
        ) {
            if sb.group_stack.len() < MAX_SUBGRAPH_DEPTH {
                let label = clean_label_text(&s[first_word.len()..]);
                let depth = sb.group_stack.len();
                let start_row = sb.rows.len();
                sb.group_stack.push(SeqGroup {
                    kind: lower_word,
                    label,
                    start_row,
                    end_row: start_row,
                    dividers: Vec::new(),
                    depth,
                });
            }
            continue;
        }
        if matches!(lower_word.as_str(), "else" | "and" | "option") {
            if let Some(top) = sb.group_stack.last_mut() {
                let label = clean_label_text(&s[first_word.len()..]);
                top.dividers.push((sb.rows.len(), label));
            }
            continue;
        }
        if lower_word == "end" {
            if let Some(mut g) = sb.group_stack.pop() {
                g.end_row = sb.rows.len();
                sb.groups.push(g);
            }
            continue;
        }
        if lower_word == "note" {
            if sb.rows.len() >= MAX_MESSAGES {
                return Err(MermaidError::TooLarge);
            }
            let rest = s[first_word.len()..].trim();
            if let Some((target_part, text)) = rest.split_once(':') {
                let tp = target_part.trim();
                let tp_lower = tp.to_ascii_lowercase();
                let (pos, names) = if tp_lower.starts_with("left of ") {
                    (NotePos::LeftOf, tp[8..].trim())
                } else if tp_lower.starts_with("right of ") {
                    (NotePos::RightOf, tp[9..].trim())
                } else if tp_lower.starts_with("over ") {
                    (NotePos::Over, tp[5..].trim())
                } else {
                    continue;
                };
                let (n1, n2) = match names.split_once(',') {
                    Some((a, b)) => (a.trim(), b.trim()),
                    None => (names.trim(), names.trim()),
                };
                if !n1.is_empty() && !n2.is_empty() {
                    let p1 = sb.ensure_participant(n1, None, false)?;
                    let p2 = sb.ensure_participant(n2, None, false)?;
                    sb.rows.push(SeqRow::Note {
                        pos,
                        left_p: p1,
                        right_p: p2,
                        text: clean_label_text(text),
                    });
                }
            }
            continue;
        }

        if let Some((arrow_pos, arrow_len, dashed, kind)) = find_seq_arrow(s) {
            if sb.rows.len() >= MAX_MESSAGES {
                return Err(MermaidError::TooLarge);
            }
            let from_raw = s[..arrow_pos].trim();
            let after_arrow = &s[arrow_pos + arrow_len..];
            let (to_section, msg_label) = match after_arrow.split_once(':') {
                Some((t, l)) => (t.trim(), clean_label_text(l)),
                None => (after_arrow.trim(), String::new()),
            };
            let (act_mod, to_id) = if let Some(rest) = to_section.strip_prefix('+') {
                (Some(true), rest.trim())
            } else if let Some(rest) = to_section.strip_prefix('-') {
                (Some(false), rest.trim())
            } else {
                (None, to_section)
            };
            let from_id = from_raw.trim_end_matches(['+', '-']).trim();
            if !from_id.is_empty() && !to_id.is_empty() {
                let from = sb.ensure_participant(from_id, None, false)?;
                let to = sb.ensure_participant(to_id, None, false)?;
                let row_ix = sb.rows.len();
                sb.rows.push(SeqRow::Message {
                    from,
                    to,
                    label: msg_label,
                    dashed,
                    kind,
                });
                match act_mod {
                    Some(true) => sb.activate(to, row_ix),
                    Some(false) => sb.deactivate(from, row_ix),
                    None => {}
                }
            }
        }
    }

    if sb.participants.is_empty() {
        return Err(MermaidError::ParseFailed);
    }
    Ok(sb.finish())
}

// ============================================================================
// 布局引擎（Sugiyama 分层 + 虚拟节点穿插消交叉 + 时序线性对齐 + GPUI 实测宽高）
// ============================================================================

#[derive(Clone)]
struct ShapedBlock {
    lines: Vec<ShapedLine>,
    width: f32,
    height: f32,
    line_height: f32,
}

fn shape_multiline(
    text: &str,
    font_size: f32,
    line_height: f32,
    color: u32,
    bold: bool,
    ui_font: &SharedString,
    window: &Window,
) -> ShapedBlock {
    let mut face = font(ui_font.clone());
    if bold {
        face.weight = FontWeight::SEMIBOLD;
    }
    let mut lines = Vec::new();
    let mut max_w = 0f32;
    let raw_lines: Vec<&str> = if text.is_empty() {
        vec![""]
    } else {
        text.split('\n').collect()
    };
    for line in &raw_lines {
        let s = if line.is_empty() { " " } else { *line };
        let run = TextRun {
            font: face.clone(),
            len: s.len(),
            color: rgb(color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(s.to_owned().into(), px(font_size), &[run], None);
        max_w = max_w.max(f32::from(shaped.width));
        lines.push(shaped);
    }
    ShapedBlock {
        height: (lines.len() as f32) * line_height,
        lines,
        width: max_w,
        line_height,
    }
}

#[derive(Clone)]
struct PlacedNode {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shape: NodeShape,
    label: ShapedBlock,
    fill_color: Option<u32>,
    stroke_color: Option<u32>,
}

#[derive(Clone)]
struct RoutedEdge {
    waypoints: Vec<Point<f32>>,
    is_back: bool,
    style: EdgeStyle,
    arrow: ArrowKind,
    label: Option<(Point<f32>, ShapedBlock)>,
}

#[derive(Clone)]
struct PlacedSubgraph {
    rect: Bounds<f32>,
    title: ShapedLine,
    depth: usize,
}

#[derive(Clone)]
struct LaidFlow {
    size: Size<f32>,
    nodes: Vec<PlacedNode>,
    edges: Vec<RoutedEdge>,
    subgraphs: Vec<PlacedSubgraph>,
}

fn break_cycles_dfs(n: usize, edges: &[FlowEdge]) -> Vec<bool> {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (ei, e) in edges.iter().enumerate() {
        adj[e.from].push((e.to, ei));
    }
    let mut state = vec![0u8; n]; // 0 = unvisited, 1 = visiting, 2 = done
    let mut is_back = vec![false; edges.len()];

    fn dfs(
        u: usize,
        adj: &[Vec<(usize, usize)>],
        state: &mut [u8],
        is_back: &mut [bool],
    ) {
        state[u] = 1;
        for &(v, ei) in &adj[u] {
            if state[v] == 1 {
                is_back[ei] = true;
            } else if state[v] == 0 {
                dfs(v, adj, state, is_back);
            }
        }
        state[u] = 2;
    }

    // 按声明顺序起搜：既不破坏无环 DAG，又能把后续指回首节点的循环边识别为回边。
    for u in 0..n {
        if state[u] == 0 {
            dfs(u, &adj, &mut state, &mut is_back);
        }
    }
    is_back
}

fn sugiyama_ranks(n: usize, edges: &[FlowEdge], is_back: &[bool]) -> Vec<usize> {
    let mut ranks = vec![0usize; n];
    // DAG 最长路径：按边松弛，最多迭代 n 轮（必收敛）。
    for _ in 0..n {
        let mut changed = false;
        for (ei, e) in edges.iter().enumerate() {
            if is_back[ei] || e.from == e.to {
                continue;
            }
            if ranks[e.to] <= ranks[e.from] {
                ranks[e.to] = ranks[e.from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    ranks
}

fn node_box_size(shape: NodeShape, shaped: &ShapedBlock, scale: f32) -> (f32, f32) {
    match shape {
        NodeShape::StartState | NodeShape::EndState => (22. * scale, 22. * scale),
        NodeShape::Diamond => (
            (shaped.width * 1.55 + 42. * scale).max(96. * scale),
            (shaped.height + 42. * scale).max(58. * scale),
        ),
        NodeShape::Circle | NodeShape::DoubleCircle => {
            let d = shaped.width.max(shaped.height) + 22. * scale;
            (d.max(44. * scale), d.max(44. * scale))
        }
        NodeShape::Hexagon => (
            (shaped.width + 38. * scale).max(72. * scale),
            (shaped.height + 20. * scale).max(36. * scale),
        ),
        NodeShape::Stadium => (
            (shaped.width + 32. * scale).max(64. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        NodeShape::Cylinder => (
            (shaped.width + 30. * scale).max(64. * scale),
            (shaped.height + 26. * scale).max(42. * scale),
        ),
        NodeShape::Parallelogram => (
            (shaped.width + 36. * scale).max(68. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        NodeShape::Subroutine => (
            (shaped.width + 36. * scale).max(68. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        _ => (
            (shaped.width + 28. * scale).max(60. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
    }
}

fn shape_anchor_point(
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    shape: NodeShape,
    target: Point<f32>,
    is_horiz: bool,
    dir_sign: f32, // forward: +1, back: -1
    slot_offset: f32,
) -> Point<f32> {
    if matches!(
        shape,
        NodeShape::Circle | NodeShape::DoubleCircle | NodeShape::StartState | NodeShape::EndState
    ) {
        let r = w * 0.5;
        let dx = target.x - cx;
        let dy = target.y - cy;
        let len = (dx * dx + dy * dy).sqrt().max(1.);
        return point(cx + dx / len * r, cy + dy / len * r);
    }
    if shape == NodeShape::Diamond {
        let dx = target.x - cx;
        let dy = target.y - cy;
        if !is_horiz {
            if dx.abs() > w * 0.45 && dy.abs() > 4. {
                let x = if dx > 0. { cx + w * 0.5 } else { cx - w * 0.5 };
                return point(x, cy);
            }
            let y = if dir_sign > 0. {
                cy + h * 0.5
            } else {
                cy - h * 0.5
            };
            return point(cx + slot_offset * 0.25, y);
        } else {
            if dy.abs() > h * 0.45 && dx.abs() > 4. {
                let y = if dy > 0. { cy + h * 0.5 } else { cy - h * 0.5 };
                return point(cx, y);
            }
            let x = if dir_sign > 0. {
                cx + w * 0.5
            } else {
                cx - w * 0.5
            };
            return point(x, cy + slot_offset * 0.25);
        }
    }
    if is_horiz {
        let x = if dir_sign > 0. {
            cx + w * 0.5
        } else {
            cx - w * 0.5
        };
        let clamped_off = slot_offset.clamp(-h * 0.34, h * 0.34);
        point(x, cy + clamped_off)
    } else {
        let y = if dir_sign > 0. {
            cy + h * 0.5
        } else {
            cy - h * 0.5
        };
        let clamped_off = slot_offset.clamp(-w * 0.34, w * 0.34);
        point(cx + clamped_off, y)
    }
}

fn layout_flow(
    graph: &FlowGraph,
    scale: f32,
    ui_font: &SharedString,
    p: Theme,
    window: &Window,
) -> LaidFlow {
    let n = graph.nodes.len();
    let font_size = 13. * scale;
    let line_h = 18. * scale;
    let edge_font_size = 11.5 * scale;
    let edge_line_h = 15. * scale;
    let ink = p.text;
    let sub_ink = p.sub;

    let mut placed_nodes = Vec::with_capacity(n);
    for node in &graph.nodes {
        let shaped = shape_multiline(&node.label, font_size, line_h, ink, false, ui_font, window);
        let (w, h) = node_box_size(node.shape, &shaped, scale);
        placed_nodes.push(PlacedNode {
            x: 0.,
            y: 0.,
            w,
            h,
            shape: node.shape,
            label: shaped,
            fill_color: node.fill_color,
            stroke_color: node.stroke_color,
        });
    }

    let is_back = break_cycles_dfs(n, &graph.edges);
    let ranks = sugiyama_ranks(n, &graph.edges, &is_back);
    let max_rank = ranks.iter().copied().max().unwrap_or(0);

    // 为跨越多层的正向边插入虚拟节点，避免连线穿过中间节点。
    #[derive(Clone)]
    struct VNode {
        rank: usize,
        cross_w: f32,
        cross_h: f32,
        x_center: f32,
    }
    let mut vnodes: Vec<VNode> = (0..n)
        .map(|i| {
            let (cw, ch) = if graph.direction.is_horizontal() {
                (placed_nodes[i].h, placed_nodes[i].w)
            } else {
                (placed_nodes[i].w, placed_nodes[i].h)
            };
            VNode {
                rank: ranks[i],
                cross_w: cw,
                cross_h: ch,
                x_center: 0.,
            }
        })
        .collect();

    let mut edge_chains: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut dag_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut dag_rev: Vec<Vec<usize>> = vec![Vec::new(); n];

    for (ei, e) in graph.edges.iter().enumerate() {
        if is_back[ei] || e.from == e.to {
            continue;
        }
        let r0 = ranks[e.from];
        let r1 = ranks[e.to];
        let mut chain = Vec::with_capacity(r1 - r0 + 1);
        chain.push(e.from);
        for r in (r0 + 1)..r1 {
            let v_idx = vnodes.len();
            vnodes.push(VNode {
                rank: r,
                cross_w: 22. * scale,
                cross_h: 12. * scale,
                x_center: 0.,
            });
            dag_adj.push(Vec::new());
            dag_rev.push(Vec::new());
            chain.push(v_idx);
        }
        chain.push(e.to);
        for pair in chain.windows(2) {
            dag_adj[pair[0]].push(pair[1]);
            dag_rev[pair[1]].push(pair[0]);
        }
        edge_chains.push((ei, chain));
    }

    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (vi, vn) in vnodes.iter().enumerate() {
        layers[vn.rank].push(vi);
    }

    // 4 轮正反向重心排序，减少跨层交叉。
    let mut pos_in_layer = vec![0f32; vnodes.len()];
    let sync_pos = |layers: &[Vec<usize>], pos: &mut [f32]| {
        for layer in layers {
            for (idx, &v) in layer.iter().enumerate() {
                pos[v] = idx as f32;
            }
        }
    };
    sync_pos(&layers, &mut pos_in_layer);
    for _ in 0..4 {
        for r in 1..=max_rank {
            layers[r].sort_by(|&a, &b| {
                let ba = avg_neighbor(&dag_rev[a], &pos_in_layer, pos_in_layer[a]);
                let bb = avg_neighbor(&dag_rev[b], &pos_in_layer, pos_in_layer[b]);
                ba.total_cmp(&bb).then_with(|| a.cmp(&b))
            });
            for (idx, &v) in layers[r].iter().enumerate() {
                pos_in_layer[v] = idx as f32;
            }
        }
        for r in (0..max_rank).rev() {
            layers[r].sort_by(|&a, &b| {
                let ba = avg_neighbor(&dag_adj[a], &pos_in_layer, pos_in_layer[a]);
                let bb = avg_neighbor(&dag_adj[b], &pos_in_layer, pos_in_layer[b]);
                ba.total_cmp(&bb).then_with(|| a.cmp(&b))
            });
            for (idx, &v) in layers[r].iter().enumerate() {
                pos_in_layer[v] = idx as f32;
            }
        }
    }

    // 为带有文字标签的边预留更充足的层距。
    let edge_labels: Vec<Option<ShapedBlock>> = graph
        .edges
        .iter()
        .map(|e| {
            (!e.label.is_empty()).then(|| {
                shape_multiline(
                    &e.label,
                    edge_font_size,
                    edge_line_h,
                    sub_ink,
                    false,
                    ui_font,
                    window,
                )
            })
        })
        .collect();

    let base_rank_gap = 48. * scale;
    let mut rank_gaps = vec![base_rank_gap; max_rank];
    for &(ei, ref chain) in &edge_chains {
        if let Some(lbl) = &edge_labels[ei]
            && let Some(r0) = chain.first().map(|&v| vnodes[v].rank)
            && r0 < rank_gaps.len()
        {
            rank_gaps[r0] = rank_gaps[r0].max(lbl.height + 36. * scale);
        }
    }

    // 计算每层主轴厚度与横向 X 坐标。
    let col_gap = 34. * scale;
    for r in 0..=max_rank {
        let total_w: f32 = layers[r].iter().map(|&v| vnodes[v].cross_w).sum::<f32>()
            + (layers[r].len().saturating_sub(1) as f32) * col_gap;
        let mut cursor = -total_w * 0.5;
        for &v in &layers[r] {
            let w = vnodes[v].cross_w;
            vnodes[v].x_center = cursor + w * 0.5;
            cursor += w + col_gap;
        }
    }
    // 轻量向父/子均值拉齐，保持单链垂直与居中（防重叠）。
    for _ in 0..3 {
        for r in 0..=max_rank {
            let len = layers[r].len();
            if len == 0 {
                continue;
            }
            for i in 0..len {
                let v = layers[r][i];
                let mut sum = 0f32;
                let mut cnt = 0usize;
                for &p_idx in &dag_rev[v] {
                    sum += vnodes[p_idx].x_center;
                    cnt += 1;
                }
                for &c_idx in &dag_adj[v] {
                    sum += vnodes[c_idx].x_center;
                    cnt += 1;
                }
                if cnt > 0 {
                    let target = sum / cnt as f32;
                    vnodes[v].x_center = vnodes[v].x_center * 0.4 + target * 0.6;
                }
            }
            // 从左到右推开，严格保证间距 >= col_gap。
            for i in 1..len {
                let prev = layers[r][i - 1];
                let cur = layers[r][i];
                let min_x = vnodes[prev].x_center
                    + (vnodes[prev].cross_w + vnodes[cur].cross_w) * 0.5
                    + col_gap;
                if vnodes[cur].x_center < min_x {
                    vnodes[cur].x_center = min_x;
                }
            }
        }
    }

    let mut rank_thickness = vec![0f32; max_rank + 1];
    for vn in &vnodes {
        rank_thickness[vn.rank] = rank_thickness[vn.rank].max(vn.cross_h);
    }
    let mut rank_centers = vec![0f32; max_rank + 1];
    let mut main_cursor = 0f32;
    for r in 0..=max_rank {
        let th = rank_thickness[r];
        rank_centers[r] = main_cursor + th * 0.5;
        main_cursor += th + rank_gaps.get(r).copied().unwrap_or(0.);
    }
    let main_span = main_cursor;

    // 映射抽象坐标 (cross, main) 到实际画面坐标 (x, y)。
    let to_canvas = |cross: f32, main: f32| -> Point<f32> {
        match graph.direction {
            Direction::Td => point(cross, main),
            Direction::Bt => point(cross, main_span - main),
            Direction::Lr => point(main, cross),
            Direction::Rl => point(main_span - main, cross),
        }
    };

    for i in 0..n {
        let pt = to_canvas(vnodes[i].x_center, rank_centers[vnodes[i].rank]);
        placed_nodes[i].x = pt.x - placed_nodes[i].w * 0.5;
        placed_nodes[i].y = pt.y - placed_nodes[i].h * 0.5;
    }

    let mut v_pos: Vec<Point<f32>> = vnodes
        .iter()
        .map(|vn| to_canvas(vn.x_center, rank_centers[vn.rank]))
        .collect();

    // 统计出入边槽位偏置，避免同一点出发的多条线贴在一起。
    let mut out_buckets: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let mut in_buckets: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let is_horiz = graph.direction.is_horizontal();
    for &(ei, ref chain) in &edge_chains {
        let next_pt = v_pos[chain[1]];
        let prev_pt = v_pos[chain[chain.len() - 2]];
        out_buckets[chain[0]].push((ei, if is_horiz { next_pt.y } else { next_pt.x }));
        in_buckets[*chain.last().unwrap()]
            .push((ei, if is_horiz { prev_pt.y } else { prev_pt.x }));
    }
    let mut out_offset = HashMap::new();
    for b in &mut out_buckets {
        b.sort_by(|a, c| a.1.total_cmp(&c.1));
        let len = b.len();
        for (slot, &(ei, _)) in b.iter().enumerate() {
            let off = if len <= 1 {
                0.
            } else {
                (slot as f32 - (len - 1) as f32 * 0.5) * 14. * scale
            };
            out_offset.insert(ei, off);
        }
    }
    let mut in_offset = HashMap::new();
    for b in &mut in_buckets {
        b.sort_by(|a, c| a.1.total_cmp(&c.1));
        let len = b.len();
        for (slot, &(ei, _)) in b.iter().enumerate() {
            let off = if len <= 1 {
                0.
            } else {
                (slot as f32 - (len - 1) as f32 * 0.5) * 14. * scale
            };
            in_offset.insert(ei, off);
        }
    }

    let dir_sign = match graph.direction {
        Direction::Td | Direction::Lr => 1.,
        Direction::Bt | Direction::Rl => -1.,
    };

    let mut routed_edges = Vec::with_capacity(graph.edges.len());
    for &(ei, ref chain) in &edge_chains {
        let e = &graph.edges[ei];
        let u = &placed_nodes[e.from];
        let v = &placed_nodes[e.to];
        let u_center = point(u.x + u.w * 0.5, u.y + u.h * 0.5);
        let v_center = point(v.x + v.w * 0.5, v.y + v.h * 0.5);
        let first_hop = if chain.len() > 2 {
            v_pos[chain[1]]
        } else {
            v_center
        };
        let last_hop = if chain.len() > 2 {
            v_pos[chain[chain.len() - 2]]
        } else {
            u_center
        };

        let start_pt = shape_anchor_point(
            u_center.x,
            u_center.y,
            u.w,
            u.h,
            u.shape,
            first_hop,
            is_horiz,
            dir_sign,
            out_offset.get(&ei).copied().unwrap_or(0.),
        );
        let end_pt = shape_anchor_point(
            v_center.x,
            v_center.y,
            v.w,
            v.h,
            v.shape,
            last_hop,
            is_horiz,
            -dir_sign,
            in_offset.get(&ei).copied().unwrap_or(0.),
        );

        let mut waypoints = Vec::with_capacity(chain.len());
        waypoints.push(start_pt);
        for &mid in &chain[1..chain.len() - 1] {
            waypoints.push(v_pos[mid]);
        }
        waypoints.push(end_pt);

        let label = edge_labels[ei].as_ref().map(|blk| {
            let p0 = waypoints[0];
            let p1 = waypoints[1];
            let t = if waypoints.len() > 2 { 0.46 } else { 0.44 };
            let anchor = point(p0.x + (p1.x - p0.x) * t, p0.y + (p1.y - p0.y) * t);
            (anchor, blk.clone())
        });

        routed_edges.push(RoutedEdge {
            waypoints,
            is_back: false,
            style: e.style,
            arrow: e.arrow,
            label,
        });
    }

    // 计算子图包络与回边外缘参考边界。
    let mut subgraphs = Vec::new();
    let mut node_min_x = placed_nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
    let mut node_min_y = placed_nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
    let mut node_max_x = placed_nodes
        .iter()
        .map(|n| n.x + n.w)
        .fold(f32::MIN, f32::max);
    let mut node_max_y = placed_nodes
        .iter()
        .map(|n| n.y + n.h)
        .fold(f32::MIN, f32::max);

    for sg in &graph.subgraphs {
        if sg.nodes.is_empty() {
            continue;
        }
        let mut depth = 0usize;
        let mut cur = sg.parent;
        while let Some(p_idx) = cur {
            depth += 1;
            cur = graph.subgraphs.get(p_idx).and_then(|s| s.parent);
        }
        let extra = (MAX_SUBGRAPH_DEPTH.saturating_sub(depth) as f32) * 0.;
        let pad = 16. * scale + (depth as f32) * 4. * scale + extra;
        let top_pad = pad + 22. * scale;
        let min_x = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].x)
            .fold(f32::MAX, f32::min)
            - pad;
        let min_y = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].y)
            .fold(f32::MAX, f32::min)
            - top_pad;
        let max_x = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].x + placed_nodes[i].w)
            .fold(f32::MIN, f32::max)
            + pad;
        let max_y = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].y + placed_nodes[i].h)
            .fold(f32::MIN, f32::max)
            + pad;

        let title_str = if sg.title.is_empty() {
            sg.id.as_str()
        } else {
            sg.title.as_str()
        };
        let mut face = font(ui_font.clone());
        face.weight = FontWeight::MEDIUM;
        let title_run = TextRun {
            font: face,
            len: title_str.len(),
            color: rgb(sub_ink).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let title_line = window.text_system().shape_line(
            title_str.to_owned().into(),
            px(11.5 * scale),
            &[title_run],
            None,
        );
        let rect_w = (max_x - min_x).max(f32::from(title_line.width) + pad * 2.);
        node_min_x = node_min_x.min(min_x);
        node_min_y = node_min_y.min(min_y);
        node_max_x = node_max_x.max(min_x + rect_w);
        node_max_y = node_max_y.max(max_y);

        subgraphs.push(PlacedSubgraph {
            rect: Bounds::new(point(min_x, min_y), size(rect_w, max_y - min_y)),
            title: title_line,
            depth,
        });
    }
    subgraphs.sort_by_key(|s| s.depth);

    // 反向回边或自环沿外缘弧线绕行，不穿透内部。
    let mut back_lane = 0usize;
    for (ei, e) in graph.edges.iter().enumerate() {
        if !is_back[ei] && e.from != e.to {
            continue;
        }
        let u = &placed_nodes[e.from];
        let v = &placed_nodes[e.to];
        let lane_off = 28. * scale + (back_lane as f32) * 24. * scale;
        back_lane += 1;
        if is_horiz {
            let y_outer = node_max_y + lane_off;
            node_max_y = node_max_y.max(y_outer + 18. * scale);
            let p0 = point(u.x + u.w * 0.5, u.y + u.h);
            let p1 = point(p0.x, y_outer);
            let p2 = point(v.x + v.w * 0.5, y_outer);
            let p3 = point(v.x + v.w * 0.5, v.y + v.h);
            let label = edge_labels[ei]
                .as_ref()
                .map(|blk| (point((p1.x + p2.x) * 0.5, y_outer), blk.clone()));
            routed_edges.push(RoutedEdge {
                waypoints: vec![p0, p1, p2, p3],
                is_back: true,
                style: e.style,
                arrow: e.arrow,
                label,
            });
        } else {
            let x_outer = node_max_x + lane_off;
            node_max_x = node_max_x.max(x_outer + 26. * scale);
            let p0 = point(u.x + u.w, u.y + u.h * 0.5);
            let p1 = point(x_outer, p0.y);
            let p2 = point(x_outer, v.y + v.h * 0.5);
            let p3 = point(v.x + v.w, v.y + v.h * 0.5);
            let label = edge_labels[ei]
                .as_ref()
                .map(|blk| (point(x_outer, (p1.y + p2.y) * 0.5), blk.clone()));
            routed_edges.push(RoutedEdge {
                waypoints: vec![p0, p1, p2, p3],
                is_back: true,
                style: e.style,
                arrow: e.arrow,
                label,
            });
        }
    }

    // 统一平移到从 (pad, pad) 开始的正坐标空间。
    for re in &routed_edges {
        if let Some((pt, lbl)) = &re.label {
            node_min_x = node_min_x.min(pt.x - lbl.width * 0.5 - 6. * scale);
            node_max_x = node_max_x.max(pt.x + lbl.width * 0.5 + 6. * scale);
            node_min_y = node_min_y.min(pt.y - lbl.height * 0.5 - 4. * scale);
            node_max_y = node_max_y.max(pt.y + lbl.height * 0.5 + 4. * scale);
        }
    }
    let outer_pad = 18. * scale;
    let shift_x = outer_pad - node_min_x;
    let shift_y = outer_pad - node_min_y;
    for node in &mut placed_nodes {
        node.x += shift_x;
        node.y += shift_y;
    }
    for sg in &mut subgraphs {
        sg.rect.origin.x += shift_x;
        sg.rect.origin.y += shift_y;
    }
    for re in &mut routed_edges {
        for pt in &mut re.waypoints {
            pt.x += shift_x;
            pt.y += shift_y;
        }
        if let Some((pt, _)) = &mut re.label {
            pt.x += shift_x;
            pt.y += shift_y;
        }
    }
    for pt in &mut v_pos {
        pt.x += shift_x;
        pt.y += shift_y;
    }

    LaidFlow {
        size: size(
            (node_max_x - node_min_x + outer_pad * 2.).max(120. * scale),
            (node_max_y - node_min_y + outer_pad * 2.).max(80. * scale),
        ),
        nodes: placed_nodes,
        edges: routed_edges,
        subgraphs,
    }
}

fn avg_neighbor(neighbors: &[usize], pos: &[f32], fallback: f32) -> f32 {
    if neighbors.is_empty() {
        return fallback;
    }
    let sum: f32 = neighbors.iter().map(|&v| pos[v]).sum();
    sum / neighbors.len() as f32
}

// 时序图布局
#[derive(Clone)]
struct PlacedParticipant {
    cx: f32,
    w: f32,
    h: f32,
    is_actor: bool,
    label: ShapedBlock,
}

#[derive(Clone)]
enum PlacedSeqRow {
    Message {
        from_x: f32,
        to_x: f32,
        y: f32,
        self_loop: bool,
        dashed: bool,
        kind: SeqArrowKind,
        label: ShapedBlock,
    },
    Note {
        rect: Bounds<f32>,
        label: ShapedBlock,
    },
}

#[derive(Clone)]
struct PlacedSeqActivation {
    rect: Bounds<f32>,
}

#[derive(Clone)]
struct PlacedSeqGroup {
    rect: Bounds<f32>,
    badge: ShapedLine,
    label: Option<ShapedLine>,
    dividers: Vec<(f32, Option<ShapedLine>)>,
}

#[derive(Clone)]
struct LaidSeq {
    size: Size<f32>,
    top_y: f32,
    bottom_y: f32,
    lifeline_top: f32,
    lifeline_bottom: f32,
    participants: Vec<PlacedParticipant>,
    rows: Vec<PlacedSeqRow>,
    activations: Vec<PlacedSeqActivation>,
    groups: Vec<PlacedSeqGroup>,
}

fn layout_sequence(
    seq: &SeqGraph,
    scale: f32,
    ui_font: &SharedString,
    p: Theme,
    window: &Window,
) -> LaidSeq {
    let np = seq.participants.len();
    let font_size = 13. * scale;
    let line_h = 18. * scale;
    let small_size = 12. * scale;
    let small_h = 16. * scale;

    let mut placed_p = Vec::with_capacity(np);
    for part in &seq.participants {
        let shaped = shape_multiline(&part.label, font_size, line_h, p.text, true, ui_font, window);
        let w = (shaped.width + 28. * scale).max(76. * scale);
        let h = if part.is_actor {
            42. * scale + shaped.height
        } else {
            (shaped.height + 16. * scale).max(34. * scale)
        };
        placed_p.push(PlacedParticipant {
            cx: 0.,
            w,
            h,
            is_actor: part.is_actor,
            label: shaped,
        });
    }

    // 预排所有消息/注释文本宽度，反推相邻参与者的最小列距避免字压线。
    let mut min_span_gap = vec![120. * scale; np.saturating_sub(1)];
    for i in 0..np.saturating_sub(1) {
        min_span_gap[i] = min_span_gap[i]
            .max((placed_p[i].w + placed_p[i + 1].w) * 0.5 + 28. * scale);
    }
    let mut row_shapes: Vec<ShapedBlock> = Vec::with_capacity(seq.rows.len());
    for row in &seq.rows {
        match row {
            SeqRow::Message { from, to, label, .. } => {
                let blk = shape_multiline(label, small_size, small_h, p.text, false, ui_font, window);
                let lo = (*from).min(*to);
                let hi = (*from).max(*to);
                if hi > lo {
                    let spans = (hi - lo) as f32;
                    let each = (blk.width + 36. * scale) / spans;
                    for slot in &mut min_span_gap[lo..hi] {
                        *slot = slot.max(each);
                    }
                }
                row_shapes.push(blk);
            }
            SeqRow::Note { text, .. } => {
                row_shapes.push(shape_multiline(
                    text,
                    small_size,
                    small_h,
                    p.sub,
                    false,
                    ui_font,
                    window,
                ));
            }
        }
    }

    let pad_x = 24. * scale;
    let pad_y = 18. * scale;
    let mut cx_cur = pad_x + placed_p[0].w * 0.5;
    placed_p[0].cx = cx_cur;
    for i in 1..np {
        cx_cur += min_span_gap[i - 1];
        placed_p[i].cx = cx_cur;
    }

    let max_p_h = placed_p.iter().map(|pp| pp.h).fold(34. * scale, f32::max);
    let top_y = pad_y;
    let lifeline_top = top_y + max_p_h;

    let mut row_y_starts = Vec::with_capacity(seq.rows.len() + 1);
    let mut y_cur = lifeline_top + 28. * scale;

    // 若组起点正好在某行前，为组头保留额外高度。
    let mut row_top_extra = vec![0f32; seq.rows.len() + 1];
    for g in &seq.groups {
        row_top_extra[g.start_row.min(seq.rows.len())] += 26. * scale;
        for &(div_row, _) in &g.dividers {
            row_top_extra[div_row.min(seq.rows.len())] += 22. * scale;
        }
    }

    let mut placed_rows = Vec::with_capacity(seq.rows.len());
    let mut max_right = placed_p.last().map_or(200., |pp| pp.cx + pp.w * 0.5) + pad_x;
    for (rix, row) in seq.rows.iter().enumerate() {
        y_cur += row_top_extra[rix];
        row_y_starts.push(y_cur);
        let blk = row_shapes[rix].clone();
        match row {
            SeqRow::Message {
                from,
                to,
                dashed,
                kind,
                ..
            } => {
                let fx = placed_p[*from].cx;
                let tx = placed_p[*to].cx;
                let self_loop = from == to;
                let step_h = if self_loop {
                    (blk.height + 34. * scale).max(46. * scale)
                } else {
                    (blk.height + 28. * scale).max(38. * scale)
                };
                let arrow_y = y_cur + blk.height + 6. * scale;
                if self_loop {
                    max_right = max_right.max(fx + 52. * scale + blk.width + pad_x);
                }
                placed_rows.push(PlacedSeqRow::Message {
                    from_x: fx,
                    to_x: tx,
                    y: arrow_y,
                    self_loop,
                    dashed: *dashed,
                    kind: *kind,
                    label: blk,
                });
                y_cur += step_h;
            }
            SeqRow::Note { pos, left_p, right_p, .. } => {
                let note_w = (blk.width + 20. * scale).max(64. * scale);
                let note_h = (blk.height + 14. * scale).max(28. * scale);
                let x = match pos {
                    NotePos::LeftOf => placed_p[*left_p].cx - note_w - 14. * scale,
                    NotePos::RightOf => placed_p[*left_p].cx + 14. * scale,
                    NotePos::Over => {
                        let c1 = placed_p[*left_p].cx;
                        let c2 = placed_p[*right_p].cx;
                        let span_w = (c2 - c1).abs() + 44. * scale;
                        let w = note_w.max(span_w);
                        (c1 + c2) * 0.5 - w * 0.5
                    }
                };
                let final_w = if *pos == NotePos::Over {
                    let c1 = placed_p[*left_p].cx;
                    let c2 = placed_p[*right_p].cx;
                    note_w.max((c2 - c1).abs() + 44. * scale)
                } else {
                    note_w
                };
                max_right = max_right.max(x + final_w + pad_x);
                placed_rows.push(PlacedSeqRow::Note {
                    rect: Bounds::new(point(x, y_cur), size(final_w, note_h)),
                    label: blk,
                });
                y_cur += note_h + 16. * scale;
            }
        }
    }
    row_y_starts.push(y_cur + row_top_extra[seq.rows.len()]);

    let lifeline_bottom = row_y_starts.last().copied().unwrap_or(lifeline_top) + 18. * scale;
    let bottom_y = lifeline_bottom;
    let total_h = bottom_y + max_p_h + pad_y;

    let act_w = 10. * scale;
    let activations = seq
        .activations
        .iter()
        .map(|a| {
            let y0 = match placed_rows.get(a.start_row) {
                Some(PlacedSeqRow::Message { y, .. }) => *y - 4. * scale,
                _ => row_y_starts[a.start_row.min(row_y_starts.len() - 1)],
            };
            let y1 = match placed_rows.get(a.end_row) {
                Some(PlacedSeqRow::Message { y, self_loop, .. }) => {
                    *y + if *self_loop { 24. * scale } else { 8. * scale }
                }
                _ => y0 + 24. * scale,
            };
            let x = placed_p[a.participant].cx - act_w * 0.5 + (a.level as f32) * 4. * scale;
            PlacedSeqActivation {
                rect: Bounds::new(point(x, y0), size(act_w, (y1 - y0).max(16. * scale))),
            }
        })
        .collect();

    let groups = seq
        .groups
        .iter()
        .map(|g| {
            let s_row = g.start_row.min(row_y_starts.len() - 1);
            let e_row = g.end_row.min(row_y_starts.len() - 1);
            let y0 = row_y_starts[s_row] - 24. * scale - (g.depth as f32) * 4. * scale;
            let y1 = row_y_starts[e_row] - 8. * scale + (g.depth as f32) * 4. * scale;
            let x0 = pad_x * 0.5 + (g.depth as f32) * 6. * scale;
            let x1 = max_right - pad_x * 0.5 - (g.depth as f32) * 6. * scale;
            let mut b_font = font(ui_font.clone());
            b_font.weight = FontWeight::SEMIBOLD;
            let badge = window.text_system().shape_line(
                g.kind.clone().into(),
                px(11. * scale),
                &[TextRun {
                    font: b_font,
                    len: g.kind.len(),
                    color: rgb(p.text).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            let l_font = font(ui_font.clone());
            let label = (!g.label.is_empty()).then(|| {
                let txt = format!("[{}]", g.label);
                window.text_system().shape_line(
                    txt.clone().into(),
                    px(11.5 * scale),
                    &[TextRun {
                        font: l_font.clone(),
                        len: txt.len(),
                        color: rgb(p.sub).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
            });
            let dividers = g
                .dividers
                .iter()
                .map(|(d_row, txt)| {
                    let dy = row_y_starts[(*d_row).min(row_y_starts.len() - 1)] - 18. * scale;
                    let dl = (!txt.is_empty()).then(|| {
                        let s = format!("[{txt}]");
                        window.text_system().shape_line(
                            s.clone().into(),
                            px(11.5 * scale),
                            &[TextRun {
                                font: l_font.clone(),
                                len: s.len(),
                                color: rgb(p.sub).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            }],
                            None,
                        )
                    });
                    (dy, dl)
                })
                .collect();
            PlacedSeqGroup {
                rect: Bounds::new(point(x0, y0), size((x1 - x0).max(80.), (y1 - y0).max(40.))),
                badge,
                label,
                dividers,
            }
        })
        .collect();

    LaidSeq {
        size: size(max_right.max(220. * scale), total_h.max(120. * scale)),
        top_y,
        bottom_y,
        lifeline_top,
        lifeline_bottom,
        participants: placed_p,
        rows: placed_rows,
        activations,
        groups,
    }
}

// ============================================================================
// GPUI 自定义绘图 Element：一次测宽，像素级矢量线条、箭头、节点与高亮居中文字
// ============================================================================

#[derive(Clone)]
enum LaidDiagram {
    Flow(LaidFlow),
    Seq(LaidSeq),
}

struct MermaidCanvasElement {
    id: ElementId,
    diagram: Arc<Diagram>,
    scale: f32,
    ui_font: SharedString,
    p: Theme,
}

impl Element for MermaidCanvasElement {
    type RequestLayoutState = LaidDiagram;
    type PrepaintState = ();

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
        let laid = match &*self.diagram {
            Diagram::Flow(fg) | Diagram::State(fg) => {
                LaidDiagram::Flow(layout_flow(fg, self.scale, &self.ui_font, self.p, window))
            }
            Diagram::Sequence(sg) => {
                LaidDiagram::Seq(layout_sequence(sg, self.scale, &self.ui_font, self.p, window))
            }
        };
        let sz = match &laid {
            LaidDiagram::Flow(f) => f.size,
            LaidDiagram::Seq(s) => s.size,
        };
        let style = gpui::Style {
            size: gpui::Size {
                width: px(sz.width).into(),
                height: px(sz.height).into(),
            },
            min_size: gpui::Size {
                width: px(sz.width).into(),
                height: px(sz.height).into(),
            },
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, laid)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        match state {
            LaidDiagram::Flow(flow) => paint_flow(flow, ox, oy, self.scale, self.p, window, cx),
            LaidDiagram::Seq(seq) => paint_seq(seq, ox, oy, self.scale, self.p, window, cx),
        }
    }
}

fn paint_shaped_centered(
    blk: &ShapedBlock,
    cx_pos: f32,
    cy_pos: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let top = cy_pos - blk.height * 0.5;
    let lh = px(blk.line_height);
    for (i, line) in blk.lines.iter().enumerate() {
        let w = f32::from(line.width);
        let x = cx_pos - w * 0.5;
        let y = top + (i as f32) * blk.line_height;
        let _ = line.paint(point(px(x), px(y)), lh, TextAlign::Left, None, window, cx);
    }
}

fn paint_arrowhead(
    tip: Point<f32>,
    tail: Point<f32>,
    scale: f32,
    color: gpui::Rgba,
    window: &mut Window,
) {
    let dx = tip.x - tail.x;
    let dy = tip.y - tail.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let arrow_len = 8.5 * scale;
    let half_w = 4.2 * scale;
    let bx = tip.x - ux * arrow_len;
    let by = tip.y - uy * arrow_len;
    let p1 = point(px(tip.x), px(tip.y));
    let p2 = point(px(bx - uy * half_w), px(by + ux * half_w));
    let p3 = point(px(bx + uy * half_w), px(by - ux * half_w));
    let mut b = PathBuilder::fill();
    b.add_polygon(&[p1, p2, p3], true);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_flow(
    flow: &LaidFlow,
    ox: f32,
    oy: f32,
    scale: f32,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let light = p.light_surface();
    let sg_bg = rgb(mix(p.bg, p.text, if light { 3 } else { 5 }));
    let sg_border = rgb(mix(p.line, p.text, 12));

    // 1. 子图边框与标题
    for sg in &flow.subgraphs {
        let r = Bounds::new(
            point(px(ox + sg.rect.origin.x), px(oy + sg.rect.origin.y)),
            size(px(sg.rect.size.width), px(sg.rect.size.height)),
        );
        window.paint_quad(
            fill(r, sg_bg)
                .corner_radii(px(10. * scale))
                .border_widths(px(1.))
                .border_color(sg_border),
        );
        let title_pos = point(px(ox + sg.rect.origin.x + 12. * scale), px(oy + sg.rect.origin.y + 7. * scale));
        let _ = sg
            .title
            .paint(title_pos, px(16. * scale), TextAlign::Left, None, window, cx);
    }

    // 2. 连线与箭头
    let edge_color = rgba((mix(p.text, p.bg, 38) << 8) | 0xff);
    let edge_thick_color = rgba((mix(p.text, p.bg, 22) << 8) | 0xff);
    let pill_bg = rgb(mix(p.bg, p.text, 4));
    let pill_border = rgba((p.line << 8) | 0x99);

    for edge in &flow.edges {
        if edge.waypoints.len() < 2 {
            continue;
        }
        let stroke_w = match edge.style {
            EdgeStyle::Thick => 2.4 * scale,
            EdgeStyle::Solid | EdgeStyle::Dotted => 1.4 * scale,
        };
        let col = if edge.style == EdgeStyle::Thick {
            edge_thick_color
        } else {
            edge_color
        };
        let mut pb = PathBuilder::stroke(px(stroke_w));
        if edge.style == EdgeStyle::Dotted {
            pb = pb.dash_array(&[px(5. * scale), px(4. * scale)]);
        }
        let first = edge.waypoints[0];
        pb.move_to(point(px(ox + first.x), px(oy + first.y)));
        if edge.is_back && edge.waypoints.len() == 4 {
            let p1 = edge.waypoints[1];
            let p2 = edge.waypoints[2];
            let p3 = edge.waypoints[3];
            pb.cubic_bezier_to(
                point(px(ox + p3.x), px(oy + p3.y)),
                point(px(ox + p1.x), px(oy + p1.y)),
                point(px(ox + p2.x), px(oy + p2.y)),
            );
        } else {
            for pt in &edge.waypoints[1..] {
                pb.line_to(point(px(ox + pt.x), px(oy + pt.y)));
            }
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, col);
        }

        if matches!(edge.arrow, ArrowKind::Forward | ArrowKind::Both) {
            let n = edge.waypoints.len();
            let tip = edge.waypoints[n - 1];
            let tail = edge.waypoints[n - 2];
            paint_arrowhead(
                point(ox + tip.x, oy + tip.y),
                point(ox + tail.x, oy + tail.y),
                scale,
                col,
                window,
            );
        }
        if edge.arrow == ArrowKind::Both {
            paint_arrowhead(
                point(ox + edge.waypoints[0].x, oy + edge.waypoints[0].y),
                point(ox + edge.waypoints[1].x, oy + edge.waypoints[1].y),
                scale,
                col,
                window,
            );
        }
    }

    // 边文字胶囊绘制在线段之上，避免线条穿过文字。
    for edge in &flow.edges {
        if let Some((pt, lbl)) = &edge.label {
            let pw = lbl.width + 12. * scale;
            let ph = lbl.height + 6. * scale;
            let rect = Bounds::new(
                point(px(ox + pt.x - pw * 0.5), px(oy + pt.y - ph * 0.5)),
                size(px(pw), px(ph)),
            );
            window.paint_quad(
                fill(rect, pill_bg)
                    .corner_radii(px(5. * scale))
                    .border_widths(px(1.))
                    .border_color(pill_border),
            );
            paint_shaped_centered(lbl, ox + pt.x, oy + pt.y, window, cx);
        }
    }

    // 3. 节点形状与文本
    let default_fill = mix(p.panel, p.text, if light { 2 } else { 5 });
    let default_stroke = mix(p.line, p.blue, 24);
    let diamond_fill = mix(p.bg, p.blue, if light { 9 } else { 14 });
    let diamond_stroke = mix(p.blue, p.line, 35);

    for node in &flow.nodes {
        let nx = ox + node.x;
        let ny = oy + node.y;
        let nw = node.w;
        let nh = node.h;
        let ncx = nx + nw * 0.5;
        let ncy = ny + nh * 0.5;

        let fill_hex = node.fill_color.unwrap_or(match node.shape {
            NodeShape::Diamond | NodeShape::Hexagon => diamond_fill,
            _ => default_fill,
        });
        let stroke_hex = node.stroke_color.unwrap_or(match node.shape {
            NodeShape::Diamond | NodeShape::Hexagon => diamond_stroke,
            _ => default_stroke,
        });
        let n_fill = rgb(fill_hex);
        let n_stroke = rgb(stroke_hex);

        match node.shape {
            NodeShape::StartState => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(fill(b, rgb(p.text)).corner_radii(px(nw * 0.5)));
            }
            NodeShape::EndState => {
                let outer = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(outer, rgb(p.bg))
                        .corner_radii(px(nw * 0.5))
                        .border_widths(px(2. * scale))
                        .border_color(rgb(p.text)),
                );
                let inset = 5. * scale;
                let inner = Bounds::new(
                    point(px(nx + inset), px(ny + inset)),
                    size(px((nw - inset * 2.).max(4.)), px((nh - inset * 2.).max(4.))),
                );
                window.paint_quad(fill(inner, rgb(p.text)).corner_radii(px(nw * 0.5)));
            }
            NodeShape::Circle | NodeShape::DoubleCircle => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(nw * 0.5))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                if node.shape == NodeShape::DoubleCircle {
                    let inset = 4. * scale;
                    let ib = Bounds::new(
                        point(px(nx + inset), px(ny + inset)),
                        size(px((nw - inset * 2.).max(4.)), px((nh - inset * 2.).max(4.))),
                    );
                    window.paint_quad(
                        fill(ib, rgba(0))
                            .corner_radii(px(nw * 0.5))
                            .border_widths(px(1.))
                            .border_color(n_stroke),
                    );
                }
            }
            NodeShape::Diamond => {
                let pts = [
                    point(px(ncx), px(ny)),
                    point(px(nx + nw), px(ncy)),
                    point(px(ncx), px(ny + nh)),
                    point(px(nx), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.4 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Hexagon => {
                let tip = 12. * scale;
                let pts = [
                    point(px(nx + tip), px(ny)),
                    point(px(nx + nw - tip), px(ny)),
                    point(px(nx + nw), px(ncy)),
                    point(px(nx + nw - tip), px(ny + nh)),
                    point(px(nx + tip), px(ny + nh)),
                    point(px(nx), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Parallelogram => {
                let skew = 11. * scale;
                let pts = [
                    point(px(nx + skew), px(ny)),
                    point(px(nx + nw), px(ny)),
                    point(px(nx + nw - skew), px(ny + nh)),
                    point(px(nx), px(ny + nh)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Asymmetric => {
                let notch = 10. * scale;
                let pts = [
                    point(px(nx), px(ny)),
                    point(px(nx + nw), px(ny)),
                    point(px(nx + nw), px(ny + nh)),
                    point(px(nx), px(ny + nh)),
                    point(px(nx + notch), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Stadium => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(nh * 0.5))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
            NodeShape::Cylinder => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(12. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                let mut arc = PathBuilder::stroke(px(1.1 * scale));
                arc.move_to(point(px(nx + 2.), px(ny + 8. * scale)));
                arc.cubic_bezier_to(
                    point(px(nx + nw - 2.), px(ny + 8. * scale)),
                    point(px(nx + nw * 0.3), px(ny + 14. * scale)),
                    point(px(nx + nw * 0.7), px(ny + 14. * scale)),
                );
                if let Ok(path) = arc.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Subroutine => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                let off = 7. * scale;
                for lx in [nx + off, nx + nw - off] {
                    window.paint_quad(fill(
                        Bounds::new(point(px(lx), px(ny + 1.)), size(px(1.1), px(nh - 2.))),
                        n_stroke,
                    ));
                }
            }
            NodeShape::Round => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(10. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
            NodeShape::Rect | NodeShape::Bare => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
        }

        if !matches!(node.shape, NodeShape::StartState | NodeShape::EndState) {
            paint_shaped_centered(&node.label, ncx, ncy, window, cx);
        }
    }
}

fn paint_actor(
    cx_pos: f32,
    top: f32,
    scale: f32,
    stroke: gpui::Rgba,
    window: &mut Window,
) {
    let head_r = 7. * scale;
    let head_b = Bounds::new(
        point(px(cx_pos - head_r), px(top)),
        size(px(head_r * 2.), px(head_r * 2.)),
    );
    window.paint_quad(
        fill(head_b, rgba(0))
            .corner_radii(px(head_r))
            .border_widths(px(1.5 * scale))
            .border_color(stroke),
    );
    let mut pb = PathBuilder::stroke(px(1.5 * scale));
    let neck_y = top + head_r * 2.;
    let hip_y = neck_y + 13. * scale;
    pb.move_to(point(px(cx_pos), px(neck_y)));
    pb.line_to(point(px(cx_pos), px(hip_y)));
    pb.move_to(point(px(cx_pos - 10. * scale), px(neck_y + 5. * scale)));
    pb.line_to(point(px(cx_pos + 10. * scale), px(neck_y + 5. * scale)));
    pb.move_to(point(px(cx_pos), px(hip_y)));
    pb.line_to(point(px(cx_pos - 8. * scale), px(hip_y + 10. * scale)));
    pb.move_to(point(px(cx_pos), px(hip_y)));
    pb.line_to(point(px(cx_pos + 8. * scale), px(hip_y + 10. * scale)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, stroke);
    }
}

fn paint_seq(
    seq: &LaidSeq,
    ox: f32,
    oy: f32,
    scale: f32,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let light = p.light_surface();
    let box_fill = rgb(mix(p.panel, p.text, if light { 3 } else { 6 }));
    let box_border = rgb(mix(p.line, p.blue, 24));
    let line_col = rgba((mix(p.text, p.bg, 45) << 8) | 0xff);
    let msg_col = rgba((mix(p.text, p.bg, 22) << 8) | 0xff);
    let group_bg = rgba((mix(p.bg, p.text, 5) << 8) | 0x44);
    let group_border = rgb(p.line);
    let badge_bg = rgb(mix(p.bg, p.blue, 14));

    // 1. 组合块 (alt / opt / loop / par)
    for g in &seq.groups {
        let r = Bounds::new(
            point(px(ox + g.rect.origin.x), px(oy + g.rect.origin.y)),
            size(px(g.rect.size.width), px(g.rect.size.height)),
        );
        window.paint_quad(
            fill(r, group_bg)
                .corner_radii(px(6. * scale))
                .border_widths(px(1.))
                .border_color(group_border),
        );
        let bw = f32::from(g.badge.width) + 16. * scale;
        let bh = 20. * scale;
        let br = Bounds::new(r.origin, size(px(bw), px(bh)));
        window.paint_quad(
            fill(br, badge_bg)
                .corner_radii(px(4. * scale))
                .border_widths(px(1.))
                .border_color(group_border),
        );
        let _ = g.badge.paint(
            point(r.origin.x + px(8. * scale), r.origin.y + px(3. * scale)),
            px(15. * scale),
            TextAlign::Left,
            None,
            window,
            cx,
        );
        if let Some(lbl) = &g.label {
            let _ = lbl.paint(
                point(r.origin.x + px(bw + 8. * scale), r.origin.y + px(3. * scale)),
                px(15. * scale),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // 2. 生命线（虚线）
    for pp in &seq.participants {
        let mut pb = PathBuilder::stroke(px(1.2 * scale))
            .dash_array(&[px(5. * scale), px(4. * scale)]);
        pb.move_to(point(px(ox + pp.cx), px(oy + seq.lifeline_top)));
        pb.line_to(point(px(ox + pp.cx), px(oy + seq.lifeline_bottom)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, line_col);
        }
    }

    // 3. 激活框
    let act_fill = rgb(mix(p.bg, p.blue, 18));
    let act_border = rgb(mix(p.blue, p.line, 40));
    for act in &seq.activations {
        let r = Bounds::new(
            point(px(ox + act.rect.origin.x), px(oy + act.rect.origin.y)),
            size(px(act.rect.size.width), px(act.rect.size.height)),
        );
        window.paint_quad(
            fill(r, act_fill)
                .corner_radii(px(2.))
                .border_widths(px(1.))
                .border_color(act_border),
        );
    }

    // 3.5 分割线与 [else] 胶囊（画在生命线之上，避免虚线穿字）
    for g in &seq.groups {
        let left_x = px(ox + g.rect.origin.x);
        let right_x = px(ox + g.rect.origin.x + g.rect.size.width);
        for (dy, dl) in &g.dividers {
            let mut pb = PathBuilder::stroke(px(1.)).dash_array(&[px(4. * scale), px(4. * scale)]);
            pb.move_to(point(left_x, px(oy + *dy)));
            pb.line_to(point(right_x, px(oy + *dy)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, group_border);
            }
            if let Some(line) = dl {
                let lx = left_x + px(10. * scale);
                let ly = px(oy + *dy + 3. * scale);
                let pad = px(4. * scale);
                let pill_b = Bounds::new(
                    point(lx - pad, ly - px(1. * scale)),
                    size(line.width + pad * 2., px(17. * scale)),
                );
                window.paint_quad(fill(pill_b, rgb(p.bg)).corner_radii(px(3. * scale)));
                let _ = line.paint(point(lx, ly), px(15. * scale), TextAlign::Left, None, window, cx);
            }
        }
    }

    // 4. 参与者头尾框
    for pp in &seq.participants {
        for base_y in [seq.top_y, seq.bottom_y] {
            let x = ox + pp.cx - pp.w * 0.5;
            let y = oy + base_y;
            if pp.is_actor {
                paint_actor(ox + pp.cx, y, scale, box_border.into(), window);
                paint_shaped_centered(
                    &pp.label,
                    ox + pp.cx,
                    y + 42. * scale + pp.label.height * 0.5,
                    window,
                    cx,
                );
            } else {
                let r = Bounds::new(point(px(x), px(y)), size(px(pp.w), px(pp.h)));
                window.paint_quad(
                    fill(r, box_fill)
                        .corner_radii(px(7. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(box_border),
                );
                paint_shaped_centered(&pp.label, ox + pp.cx, y + pp.h * 0.5, window, cx);
            }
        }
    }

    // 5. 消息连线与 Note 卡片
    let note_bg = rgb(mix(p.bg, p.accent, if light { 8 } else { 12 }));
    let note_border = rgb(mix(p.accent, p.line, 45));
    for row in &seq.rows {
        match row {
            PlacedSeqRow::Message {
                from_x,
                to_x,
                y,
                self_loop,
                dashed,
                kind,
                label,
            } => {
                let mut pb = PathBuilder::stroke(px(1.4 * scale));
                if *dashed {
                    pb = pb.dash_array(&[px(5. * scale), px(4. * scale)]);
                }
                if *self_loop {
                    let loop_w = 34. * scale;
                    let loop_h = 20. * scale;
                    pb.move_to(point(px(ox + *from_x), px(oy + *y)));
                    pb.line_to(point(px(ox + *from_x + loop_w), px(oy + *y)));
                    pb.line_to(point(px(ox + *from_x + loop_w), px(oy + *y + loop_h)));
                    pb.line_to(point(px(ox + *to_x), px(oy + *y + loop_h)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, msg_col);
                    }
                    paint_arrowhead(
                        point(ox + *to_x, oy + *y + loop_h),
                        point(ox + *to_x + 12., oy + *y + loop_h),
                        scale,
                        msg_col,
                        window,
                    );
                    let lx = ox + *from_x + loop_w + 8. * scale + label.width * 0.5;
                    paint_shaped_centered(label, lx, oy + *y + loop_h * 0.5, window, cx);
                } else {
                    pb.move_to(point(px(ox + *from_x), px(oy + *y)));
                    pb.line_to(point(px(ox + *to_x), px(oy + *y)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, msg_col);
                    }
                    match kind {
                        SeqArrowKind::Filled => {
                            paint_arrowhead(
                                point(ox + *to_x, oy + *y),
                                point(ox + *from_x, oy + *y),
                                scale,
                                msg_col,
                                window,
                            );
                        }
                        SeqArrowKind::Cross => {
                            let d = 4.5 * scale;
                            let tx = ox + *to_x;
                            let ty = oy + *y;
                            let mut xb = PathBuilder::stroke(px(1.6 * scale));
                            xb.move_to(point(px(tx - d), px(ty - d)));
                            xb.line_to(point(px(tx + d), px(ty + d)));
                            xb.move_to(point(px(tx - d), px(ty + d)));
                            xb.line_to(point(px(tx + d), px(ty - d)));
                            if let Ok(path) = xb.build() {
                                window.paint_path(path, msg_col);
                            }
                        }
                        SeqArrowKind::Open | SeqArrowKind::Async => {
                            let dir = if *to_x >= *from_x { -1. } else { 1. };
                            let tx = ox + *to_x;
                            let ty = oy + *y;
                            let mut ob = PathBuilder::stroke(px(1.4 * scale));
                            ob.move_to(point(px(tx + dir * 8. * scale), px(ty - 4. * scale)));
                            ob.line_to(point(px(tx), px(ty)));
                            if *kind == SeqArrowKind::Open {
                                ob.line_to(point(px(tx + dir * 8. * scale), px(ty + 4. * scale)));
                            }
                            if let Ok(path) = ob.build() {
                                window.paint_path(path, msg_col);
                            }
                        }
                    }
                    let mx = ox + (*from_x + *to_x) * 0.5;
                    let ly = oy + *y - 6. * scale - label.height * 0.5;
                    paint_shaped_centered(label, mx, ly, window, cx);
                }
            }
            PlacedSeqRow::Note { rect, label } => {
                let r = Bounds::new(
                    point(px(ox + rect.origin.x), px(oy + rect.origin.y)),
                    size(px(rect.size.width), px(rect.size.height)),
                );
                window.paint_quad(
                    fill(r, note_bg)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.))
                        .border_color(note_border),
                );
                paint_shaped_centered(
                    label,
                    ox + rect.origin.x + rect.size.width * 0.5,
                    oy + rect.origin.y + rect.size.height * 0.5,
                    window,
                    cx,
                );
            }
        }
    }
}

pub(super) fn mermaid_element(
    id: ElementId,
    diagram: Arc<Diagram>,
    scale: f32,
    ui_font: SharedString,
    p: Theme,
) -> AnyElement {
    MermaidCanvasElement {
        id,
        diagram,
        scale: scale.clamp(SCALE_MIN, SCALE_MAX),
        ui_font,
        p,
    }
    .into_any_element()
}

// ============================================================================
// Mermaid 放大查看灯箱（与 gallery::picture_view 一致的交互习惯）
// ============================================================================

impl crate::workspace::Workspace {
    pub(super) fn open_mermaid_zoom(&mut self, source: String, cx: &mut Context<Self>) {
        self.mermaid_zoom = Some(MermaidZoom { source, scale: 1.0 });
        cx.notify();
    }

    pub(super) fn close_mermaid_zoom(&mut self, cx: &mut Context<Self>) {
        if self.mermaid_zoom.take().is_some() {
            cx.notify();
        }
    }

    fn step_mermaid_zoom(&mut self, delta: f32, reset: bool, cx: &mut Context<Self>) {
        let Some(zoom) = &mut self.mermaid_zoom else {
            return;
        };
        zoom.scale = if reset {
            1.0
        } else {
            (zoom.scale + delta).clamp(SCALE_MIN, SCALE_MAX)
        };
        cx.notify();
    }

    pub(crate) fn mermaid_zoom_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.mermaid_zoom.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" if !event.is_held => self.close_mermaid_zoom(cx),
            "+" | "=" => self.step_mermaid_zoom(SCALE_STEP, false, cx),
            "-" => self.step_mermaid_zoom(-SCALE_STEP, false, cx),
            "0" => self.step_mermaid_zoom(0., true, cx),
            _ => {}
        }
        true
    }

    pub(crate) fn mermaid_zoom_view(
        &self,
        p: Theme,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let zoom = self.mermaid_zoom.as_ref()?;
        let diagram = parse(&zoom.source).ok().map(Arc::new)?;
        let ui_font: SharedString = self.prefs.appearance.ui_font().to_owned().into();
        let pct = format!("{}%", (zoom.scale * 100.).round() as i32);

        let tool_btn = |id: &'static str, label: &'static str| {
            row()
                .id(id)
                .h(px(26.))
                .px(px(9.))
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 8))))
                .cursor_pointer()
                .child(text(label, 12., p.text))
        };

        let max_w = (f32::from(viewport.width) - 80.).max(320.);
        let max_h = (f32::from(viewport.height) - 110.).max(240.);

        Some(
            col()
                .id("chat-mermaid-zoom")
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .px(px(32.))
                .py(px(28.))
                .bg(rgba(0x000000a8))
                .on_click(cx.listener(|ui, _, _, cx| ui.close_mermaid_zoom(cx)))
                .child(
                    col()
                        .id("chat-mermaid-zoom-card")
                        .w(px(max_w))
                        .max_h(px(max_h))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.bg))
                        .shadow_lg()
                        .overflow_hidden()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            row()
                                .h(px(40.))
                                .px(px(14.))
                                .gap(px(8.))
                                .border_b_1()
                                .border_color(rgb(p.line))
                                .bg(rgb(mix(p.bg, p.text, 2)))
                                .child(text("Mermaid", 13., p.text).font_weight(FontWeight::SEMIBOLD))
                                .child(
                                    text(diagram_kind_label(&diagram), 11., p.muted)
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(mix(p.bg, p.text, 6))),
                                )
                                .child(div().flex_1())
                                .child(
                                    tool_btn("mermaid-zoom-out", "−")
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.step_mermaid_zoom(-SCALE_STEP, false, cx);
                                        })),
                                )
                                .child(row().w(px(42.)).justify_center().child(text(pct, 12., p.sub)))
                                .child(
                                    tool_btn("mermaid-zoom-in", "+")
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.step_mermaid_zoom(SCALE_STEP, false, cx);
                                        })),
                                )
                                .child(
                                    tool_btn("mermaid-zoom-reset", "1:1")
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.step_mermaid_zoom(0., true, cx);
                                        })),
                                )
                                .child(
                                    row()
                                        .id("mermaid-zoom-close")
                                        .size(px(26.))
                                        .justify_center()
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 8))))
                                        .child(icon(CROSS, 14., p.muted))
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.close_mermaid_zoom(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("mermaid-zoom-scroll")
                                .flex_1()
                                .min_h(px(180.))
                                .w_full()
                                .overflow_scroll()
                                .p(px(16.))
                                .child(
                                    row()
                                        .min_w_full()
                                        .justify_center()
                                        .child(mermaid_element(
                                            ElementId::Name("mermaid-zoom-canvas".into()),
                                            diagram,
                                            zoom.scale,
                                            ui_font,
                                            p,
                                        )),
                                ),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_screenshot_chinese_flowchart_and_allocates_dummy_ranks() {
        let src = r#"
flowchart TD
  A([开始]) --> B[准备出门]
  B --> C{带伞了吗？}
  C -- 带了 --> D[放心出发]
  C -- 没带 --> E[看看天气]
  E --> F{正在下雨吗？}
  F -- 是 --> G[回去拿伞]
  F -- 否 --> D
  G --> D
  D --> H([结束])
"#;
        let Diagram::Flow(fg) = parse(src).expect("parse flowchart") else {
            panic!("expected Flow");
        };
        assert_eq!(fg.direction, Direction::Td);
        assert_eq!(fg.nodes.len(), 8);
        assert_eq!(fg.edges.len(), 9);
        assert_eq!(fg.nodes[0].shape, NodeShape::Stadium);
        assert_eq!(fg.nodes[0].label, "开始");
        assert_eq!(fg.nodes[2].shape, NodeShape::Diamond);
        assert_eq!(fg.nodes[2].label, "带伞了吗？");

        let labels: Vec<&str> = fg.edges.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["", "", "带了", "没带", "", "是", "否", "", ""]);

        let is_back = break_cycles_dfs(fg.nodes.len(), &fg.edges);
        assert!(is_back.iter().all(|&b| !b));
        let ranks = sugiyama_ranks(fg.nodes.len(), &fg.edges, &is_back);
        // C(2) -> D(6), F(4) -> D(6) 均跨越中间节点，需要虚拟节点分道。
        assert_eq!(ranks[2], 2);
        assert_eq!(ranks[3], 6);
        assert!(ranks[3] - ranks[2] > 1);
        assert!(ranks[3] - ranks[5] > 1);
    }

    #[test]
    fn parses_flowchart_variants_subgraphs_fanout_and_cycles() {
        let src = r#"
graph LR
  subgraph S1 [核心流程]
    A[请求<br/>进入] & B((网关)) -->|校验| C{{鉴权}}
    C -. 失败 .-> Err[/拒绝/]
    C == 通过 ==> Srv[(数据库)]
  end
  Srv --> A
"#;
        let Diagram::Flow(fg) = parse(src).expect("parse variant flowchart") else {
            panic!("expected Flow");
        };
        assert_eq!(fg.direction, Direction::Lr);
        assert_eq!(fg.subgraphs.len(), 1);
        assert_eq!(fg.subgraphs[0].title, "核心流程");
        assert_eq!(fg.nodes[0].label, "请求\n进入");
        assert_eq!(fg.nodes[1].shape, NodeShape::Circle);
        assert_eq!(fg.nodes[2].shape, NodeShape::Hexagon);
        assert_eq!(fg.nodes[3].shape, NodeShape::Parallelogram);
        assert_eq!(fg.nodes[4].shape, NodeShape::Cylinder);
        assert_eq!(fg.edges.len(), 5);
        assert_eq!(fg.edges[2].style, EdgeStyle::Dotted);
        assert_eq!(fg.edges[3].style, EdgeStyle::Thick);

        let is_back = break_cycles_dfs(fg.nodes.len(), &fg.edges);
        assert!(is_back[4]);
        let ranks = sugiyama_ranks(fg.nodes.len(), &fg.edges, &is_back);
        assert_eq!(ranks[0], 0);
    }

    #[test]
    fn parses_sequence_diagram_with_notes_groups_and_activations() {
        let src = r#"
sequenceDiagram
  actor U as 用户
  participant C as 客户端
  participant S as 服务端
  U->>+C: 发送请求
  C-->>S: 查询状态
  Note over C,S: 并发检查缓存
  alt 命中
    S-->>C: 返回结果
  else 未命中
    S->>S: 回源加载
    S->>-C: 写入并响应
  end
"#;
        let Diagram::Sequence(sg) = parse(src).expect("parse sequence") else {
            panic!("expected Sequence");
        };
        assert_eq!(sg.participants.len(), 3);
        assert!(sg.participants[0].is_actor);
        assert_eq!(sg.participants[0].label, "用户");
        assert_eq!(sg.rows.len(), 6);
        assert_eq!(sg.groups.len(), 1);
        assert_eq!(sg.groups[0].kind, "alt");
        assert_eq!(sg.groups[0].dividers.len(), 1);
        assert!(!sg.activations.is_empty());
    }

    #[test]
    fn parses_state_diagram_with_start_end_and_composite_states() {
        let src = r#"
stateDiagram-v2
  [*] --> Idle
  state "运行中" as Running {
    [*] --> Fetching
    Fetching --> Parsing : 完成
  }
  Idle --> Running : 启动
  Running --> [*] : 结束
"#;
        let Diagram::State(fg) = parse(src).expect("parse state") else {
            panic!("expected State");
        };
        assert!(fg.nodes.iter().any(|n| n.shape == NodeShape::StartState));
        assert!(fg.nodes.iter().any(|n| n.shape == NodeShape::EndState));
        assert_eq!(fg.subgraphs.len(), 1);
        assert_eq!(fg.subgraphs[0].title, "运行中");
    }

    #[test]
    fn classifies_unsupported_invalid_and_oversized_diagrams() {
        assert_eq!(
            parse("gantt\n  title A"),
            Err(MermaidError::Unsupported("gantt".to_owned()))
        );
        assert_eq!(parse("hello world"), Err(MermaidError::ParseFailed));
        let huge = format!("flowchart TD\n{}", "A --> B\n".repeat(12_000));
        assert_eq!(parse(&huge), Err(MermaidError::TooLarge));
    }
}
