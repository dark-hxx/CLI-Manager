use super::*;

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
    if !matches!(
        next,
        Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
    ) {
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
        let close_pos = find_ascii_ci(&s[cursor..], "</details").and_then(|rel| {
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

pub(super) fn default_summary_rich() -> RichText {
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
    Callout {
        kind: CalloutKind,
    },
    Details {
        summary: RichText,
        default_open: bool,
    },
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
        if self.active_script.as_ref().is_some_and(|s| s.sup == sup) {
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
    blocks
        .drain(..)
        .find_map(|b| (!b.rich.display.is_empty()).then_some(b.rich))
        .unwrap_or_default()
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
    let mut truncated = end < text.len();
    let mut event_count = 0usize;
    let consumed = Cell::new(0usize);
    let events = Parser::new_ext(&text[..end], options)
        .take(MAX_EVENTS + 1)
        .inspect(|_| consumed.set(consumed.get() + 1));

    for event in TextMergeStream::new(events) {
        event_count += 1;
        if state.blocks.len() >= MAX_BLOCKS || event_count > MAX_EVENTS {
            truncated = true;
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
                                state.link_budget =
                                    state.link_budget.saturating_sub(dest_url.len());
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
    if truncated || consumed.get() > MAX_EVENTS {
        if state.blocks.is_empty() {
            state.blocks.push(Block::default());
        }
        if let Some(last) = state.blocks.last_mut() {
            last.truncated = true;
        }
    }
    state.blocks
}

#[test]
fn limits_mark_the_preview_without_inventing_reply_text() {
    assert!(!parse("hello")[0].truncated);
    for body in [
        "中".repeat(MAX_BYTES / 3 + 1),
        "a\n\n".repeat(MAX_BLOCKS + 8),
    ] {
        let blocks = parse(&body);
        assert!(blocks.last().unwrap().truncated);
        assert_eq!(blocks.iter().filter(|b| b.truncated).count(), 1);
    }
}
