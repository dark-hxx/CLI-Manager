use super::*;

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

pub(in crate::conversation) fn parse(source: &str) -> Result<Diagram, MermaidError> {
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

fn parse_node_expr<'a>(
    s: &'a str,
    fb: &mut FlowBuilder,
) -> Result<Option<(usize, &'a str)>, MermaidError> {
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
                if fb.subgraphs.len() < MAX_SUBGRAPHS && fb.sub_stack.len() < MAX_SUBGRAPH_DEPTH {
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
