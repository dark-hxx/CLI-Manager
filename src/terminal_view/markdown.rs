//! Bounded, native Markdown rendering used only by assistant answer previews.
use crate::{style::*, workspace::Workspace};
use gpui::{
    Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, StyledText, div,
    prelude::*, px, rgb,
};
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream,
};

const MAX_BYTES: usize = 256 * 1024;
const MAX_BLOCKS: usize = 512;
const MAX_EVENTS: usize = 32 * 1024;
const MAX_LINKS: usize = 2048;
const MAX_URL_BYTES: usize = 4096;
const MAX_FORMULAS: usize = 64;

mod autolinks;
mod formatted;
pub(crate) mod highlight;
pub(crate) mod math;
mod navigation;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Paragraph,
    Heading(u8),
    Code,
    DisplayMath,
    TableHead,
    TableRow,
    Rule,
}

#[derive(Clone, Default)]
struct Block {
    kind: Option<Kind>,
    text: String,
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    links: Vec<(std::ops::Range<usize>, String)>,
    formulas: Vec<Formula>,
    cells: Vec<StyledCell>,
    alignments: Vec<Alignment>,
    language: String,
    marker: Option<String>,
    quote: usize,
    indent: usize,
    list_marker_chars: usize,
}

#[derive(Clone, Default)]
struct StyledCell {
    text: String,
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    links: Vec<(std::ops::Range<usize>, String)>,
    formulas: Vec<Formula>,
}

#[derive(Clone)]
struct Formula {
    range: std::ops::Range<usize>,
    source: String,
    display: bool,
}

struct Document {
    blocks: Vec<Block>,
    limited: bool,
}

impl Block {
    fn push(&mut self, value: &str, style: HighlightStyle) {
        let start = self.text.len();
        self.text.push_str(value);
        if start < self.text.len() && style != HighlightStyle::default() {
            self.marks.push((start..self.text.len(), style));
        }
    }

    fn finish_cell(&mut self) {
        // Text, styles and links all use offsets local to the current cell.
        self.cells.push(StyledCell {
            text: std::mem::take(&mut self.text),
            marks: std::mem::take(&mut self.marks),
            links: std::mem::take(&mut self.links),
            formulas: std::mem::take(&mut self.formulas),
        });
    }

    fn push_link(&mut self, start: usize, destination: String) -> bool {
        if start >= self.text.len() || destination.len() > MAX_URL_BYTES {
            return false;
        }
        if self.links.len() >= MAX_LINKS {
            return true;
        }
        self.links.push((start..self.text.len(), destination));
        false
    }
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
}

/// The caller supplies stable panel identity for horizontal table scroll state.
pub(super) fn render(
    body: &str,
    mono: &str,
    p: Theme,
    size: f32,
    panel: u64,
    limited_label: &str,
    cx: &Context<Workspace>,
) -> Vec<Div> {
    let document = parse(body, p);
    let blocks = &document.blocks;
    let headings = navigation::headings(blocks);
    let mut rendered = Vec::with_capacity(blocks.len());
    let mut index = 0;
    while index < blocks.len() {
        if matches!(blocks[index].kind, Some(Kind::TableHead)) {
            let start = index;
            index += 1;
            while index < blocks.len() && blocks[index].kind == Some(Kind::TableRow) {
                index += 1;
            }
            let widths = table_widths(&blocks[start..index], size);
            let width = widths.iter().sum::<f32>();
            // Scroll methods require an identified (stateful) Div in GPUI 0.3.
            rendered.push(
                div().min_w_0().w_full().child(
                    col()
                        .id(format!("answer-table-{panel}-{start}"))
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .child(
                            col()
                                .flex_none()
                                .w(px(width))
                                .border_1()
                                .border_color(rgb(p.line))
                                .rounded_md()
                                .children(blocks[start..index].iter().enumerate().map(
                                    |(row, block)| {
                                        paint(
                                            block,
                                            mono,
                                            p,
                                            size,
                                            Some(&widths),
                                            row,
                                            link_id(panel, start + row, 0),
                                            panel,
                                            &headings,
                                            cx,
                                        )
                                    },
                                )),
                        ),
                ),
            );
        } else {
            rendered.push(paint(
                &blocks[index],
                mono,
                p,
                size,
                None,
                index,
                link_id(panel, index, 0),
                panel,
                &headings,
                cx,
            ));
            index += 1;
        }
    }
    if document.limited {
        rendered.push(text(limited_label, size.max(11.), p.sub));
    }
    rendered
}

fn finish(blocks: &mut Vec<Block>, block: &mut Block, p: Theme) {
    // DisplayMath may be the first event inside a Paragraph. Its flush must
    // not emit that empty wrapper, while empty code blocks keep their frame.
    if block.kind == Some(Kind::Paragraph)
        && block.text.is_empty()
        && block.cells.is_empty()
        && block.marker.is_none()
    {
        *block = Block::default();
        return;
    }
    if block.kind.is_some() || !block.text.is_empty() || !block.cells.is_empty() {
        if block.kind == Some(Kind::Code) {
            add_code_highlights(block, p);
        }
        blocks.push(std::mem::take(block));
    }
}

fn parse(body: &str, p: Theme) -> Document {
    let mut end = body.len().min(MAX_BYTES);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    let mut limited = end < body.len();
    let mut blocks = Vec::new();
    let mut block = Block::default();
    let mut style = HighlightStyle::default();
    let mut style_stack = Vec::new();
    let mut active_link: Option<(usize, String)> = None;
    let mut link_stack = Vec::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut item_marker_chars = Vec::new();
    let mut pending_marker = None;
    let mut quote_depth = 0usize;
    let mut alignments = Vec::new();
    let mut image_sources = Vec::new();
    let mut formula_count = 0;
    let event_count = std::cell::Cell::new(0usize);
    let events = Parser::new_ext(&body[..end], options())
        .take(MAX_EVENTS + 1)
        .inspect(|_| event_count.set(event_count.get() + 1));
    for event in TextMergeStream::new(events) {
        if blocks.len() >= MAX_BLOCKS || event_count.get() > MAX_EVENTS {
            limited = true;
            break;
        }
        // Tight lists emit Text directly, without Paragraph start/end events.
        if block.kind.is_none() {
            block.quote = quote_depth;
            block.indent = lists.len().saturating_sub(1);
            block.list_marker_chars = item_marker_chars.last().copied().unwrap_or(0);
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph | Tag::Heading { .. } | Tag::CodeBlock(_) => {
                    finish(&mut blocks, &mut block, p);
                    block.quote = quote_depth;
                    block.indent = lists.len().saturating_sub(1);
                    block.list_marker_chars = item_marker_chars.last().copied().unwrap_or(0);
                    block.marker = pending_marker.take();
                    block.kind = Some(match &tag {
                        Tag::Heading { level, .. } => Kind::Heading(*level as u8),
                        Tag::CodeBlock(_) => Kind::Code,
                        _ => Kind::Paragraph,
                    });
                    if let Tag::CodeBlock(CodeBlockKind::Fenced(info)) = tag {
                        block.language = info.split_whitespace().next().unwrap_or_default().into();
                    }
                }
                Tag::BlockQuote(_) => {
                    finish(&mut blocks, &mut block, p);
                    quote_depth += 1;
                }
                Tag::HtmlBlock => {
                    finish(&mut blocks, &mut block, p);
                    block.quote = quote_depth;
                    block.indent = lists.len().saturating_sub(1);
                    block.list_marker_chars = item_marker_chars.last().copied().unwrap_or(0);
                    block.marker = pending_marker.take();
                    block.kind = Some(Kind::Paragraph);
                }
                Tag::List(start) => {
                    finish(&mut blocks, &mut block, p);
                    lists.push(start);
                }
                Tag::Item => {
                    finish(&mut blocks, &mut block, p);
                    let ordered = lists.last().is_some_and(Option::is_some);
                    let depth = lists
                        .iter()
                        .filter(|start| start.is_some() == ordered)
                        .count();
                    let marker = if let Some(Some(number)) = lists.last_mut() {
                        let marker = ordered_marker(*number, depth);
                        *number = number.saturating_add(1);
                        marker
                    } else {
                        match depth {
                            0 | 1 => "•",
                            2 => "◦",
                            _ => "▪",
                        }
                        .into()
                    };
                    item_marker_chars.push(marker.chars().count());
                    pending_marker = Some(marker);
                }
                Tag::Table(columns) => {
                    finish(&mut blocks, &mut block, p);
                    alignments = columns;
                }
                Tag::TableHead | Tag::TableRow => {
                    finish(&mut blocks, &mut block, p);
                    block.kind = Some(if matches!(tag, Tag::TableHead) {
                        Kind::TableHead
                    } else {
                        Kind::TableRow
                    });
                    block.alignments = alignments.clone();
                    block.quote = quote_depth;
                    block.indent = lists.len().saturating_sub(1);
                    block.list_marker_chars = item_marker_chars.last().copied().unwrap_or(0);
                    block.marker = pending_marker.take();
                }
                Tag::Strong | Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. } => {
                    style_stack.push(style);
                    if let Tag::Link { dest_url, .. } = &tag {
                        link_stack.push(active_link.take());
                        // Markdown inside alt text is only a decorative label.
                        if image_sources.is_empty() {
                            active_link = Some((block.text.len(), dest_url.to_string()));
                        }
                    }
                    match tag {
                        Tag::Strong => style.font_weight = Some(FontWeight::BOLD),
                        Tag::Emphasis => style.font_style = Some(FontStyle::Italic),
                        Tag::Strikethrough => {
                            style.strikethrough = Some(gpui::StrikethroughStyle {
                                thickness: px(1.),
                                color: None,
                            })
                        }
                        Tag::Link { .. } if image_sources.is_empty() => {
                            style.color = Some(rgb(p.accent).into())
                        }
                        Tag::Link { .. } => {}
                        _ => unreachable!(),
                    }
                }
                Tag::Image { dest_url, .. } => {
                    if block.kind.is_none() {
                        block.kind = Some(Kind::Paragraph);
                        block.marker = pending_marker.take();
                    }
                    // Do not let an enclosing link make the image label clickable.
                    let surrounding_link = active_link.take().map(|(start, destination)| {
                        limited |= block.push_link(start, destination.clone());
                        destination
                    });
                    block.push("▧ [", style);
                    image_sources.push((
                        dest_url.chars().take(1024).collect::<String>(),
                        surrounding_link,
                    ));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock => {
                    finish(&mut blocks, &mut block, p);
                    if tag == TagEnd::Item {
                        pending_marker = None;
                        item_marker_chars.pop();
                    }
                }
                TagEnd::BlockQuote(_) => {
                    finish(&mut blocks, &mut block, p);
                    quote_depth = quote_depth.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    finish(&mut blocks, &mut block, p);
                    lists.pop();
                }
                TagEnd::TableCell => block.finish_cell(),
                TagEnd::TableHead | TagEnd::TableRow => finish(&mut blocks, &mut block, p),
                TagEnd::Table => alignments.clear(),
                TagEnd::HtmlBlock => finish(&mut blocks, &mut block, p),
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    if tag == TagEnd::Link {
                        if let Some((start, destination)) = active_link.take() {
                            limited |= block.push_link(start, destination);
                        }
                        active_link = link_stack.pop().flatten();
                    }
                    style = style_stack.pop().unwrap_or_default();
                }
                TagEnd::Image => {
                    block.push("]", style);
                    if let Some((source, surrounding_link)) = image_sources.pop() {
                        block.push(&format!(" ({source})"), style);
                        active_link = surrounding_link.map(|url| (block.text.len(), url));
                    }
                }
                _ => {}
            },
            Event::Text(value) => {
                if block.kind.is_none() {
                    block.kind = Some(Kind::Paragraph);
                    block.marker = pending_marker.take();
                }
                if block.kind != Some(Kind::Code)
                    && active_link.is_none()
                    && link_stack.is_empty()
                    && image_sources.is_empty()
                {
                    limited |= autolinks::push(&mut block, &value, style, p);
                } else {
                    block.push(&value, style);
                }
            }
            // Like react-markdown without rehype-raw, display HTML as inert source.
            Event::Html(value) | Event::InlineHtml(value) => {
                if block.kind.is_none() {
                    block.kind = Some(Kind::Paragraph);
                    block.marker = pending_marker.take();
                }
                block.push(&value, style);
            }
            Event::Code(value) => {
                if block.kind.is_none() {
                    block.kind = Some(Kind::Paragraph);
                    block.marker = pending_marker.take();
                }
                let mut inline = style;
                inline.background_color = Some(rgb(p.hover).into());
                inline.color = Some(rgb(p.accent).into());
                block.push(&value, inline);
            }
            Event::SoftBreak => block.push(" ", style),
            Event::HardBreak => block.push("\n", style),
            Event::Rule => {
                finish(&mut blocks, &mut block, p);
                blocks.push(Block {
                    kind: Some(Kind::Rule),
                    quote: quote_depth,
                    indent: lists.len().saturating_sub(1),
                    list_marker_chars: item_marker_chars.last().copied().unwrap_or(0),
                    marker: pending_marker.take(),
                    ..Default::default()
                });
            }
            Event::TaskListMarker(checked) => {
                if let Some(width) = item_marker_chars.last_mut() {
                    *width = 1;
                }
                block.list_marker_chars = 1;
                pending_marker = None;
                block.marker = Some(if checked { "☑" } else { "☐" }.into());
                block.kind = Some(Kind::Paragraph);
            }
            Event::InlineMath(value) => {
                if block.kind == Some(Kind::DisplayMath) {
                    finish(&mut blocks, &mut block, p);
                }
                append_formula(
                    &mut block,
                    value.as_ref(),
                    false,
                    style,
                    &mut formula_count,
                    &mut limited,
                );
            }
            Event::DisplayMath(value) => {
                finish(&mut blocks, &mut block, p);
                append_formula(
                    &mut block,
                    value.as_ref(),
                    true,
                    style,
                    &mut formula_count,
                    &mut limited,
                );
                finish(&mut blocks, &mut block, p);
            }
            // Raw HTML is never interpreted, and images never create network requests.
            _ => {}
        }
    }
    if blocks.len() < MAX_BLOCKS {
        finish(&mut blocks, &mut block, p);
    }
    Document { blocks, limited }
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

fn append_formula(
    block: &mut Block,
    source: &str,
    display: bool,
    style: HighlightStyle,
    count: &mut usize,
    limited: &mut bool,
) {
    if block.kind.is_none() {
        block.kind = Some(Kind::Paragraph);
    }
    let start = block.text.len();
    let delimiter = if display { "$$" } else { "$" };
    block.push(delimiter, style);
    block.push(source, style);
    block.push(delimiter, style);
    if display {
        block.kind = Some(Kind::DisplayMath);
    }
    if *count < MAX_FORMULAS {
        block.formulas.push(Formula {
            range: start..block.text.len(),
            source: source.to_owned(),
            display,
        });
        *count += 1;
    } else {
        *limited = true;
    }
}

fn add_code_highlights(block: &mut Block, p: Theme) {
    block.marks = highlight::code(&block.text, &block.language, p);
}

fn table_widths(rows: &[Block], size: f32) -> Vec<f32> {
    use unicode_width::UnicodeWidthStr;
    let columns = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    (0..columns)
        .map(|column| {
            let chars = rows
                .iter()
                .filter_map(|row| row.cells.get(column))
                .map(|cell| UnicodeWidthStr::width(cell.text.as_str()))
                .max()
                .unwrap_or(0);
            (chars as f32 * size * 0.62 + 24.).clamp(90., 420. * size / 14.)
        })
        .collect()
}

fn styled_text(
    text: &str,
    marks: &[(std::ops::Range<usize>, HighlightStyle)],
    mono: &str,
) -> StyledText {
    let fonts: Vec<_> = marks
        .iter()
        .filter(|(_, style)| style.background_color.is_some())
        .map(|(range, _)| (range.clone(), mono.to_owned().into()))
        .collect();
    StyledText::new(text.to_owned())
        .with_highlights(marks.iter().cloned())
        .with_font_family_overrides(fonts)
}

fn link_id(panel: u64, block: usize, cell: usize) -> u64 {
    let position = (block as u64).wrapping_mul(4099).wrapping_add(cell as u64);
    panel
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(position)
}

fn safe_links(
    links: Vec<(std::ops::Range<usize>, String)>,
) -> Vec<(std::ops::Range<usize>, String)> {
    links
        .into_iter()
        .filter_map(|(range, destination)| {
            allowed_destination(&destination).map(|url| (range, url))
        })
        .collect()
}

fn allowed_destination(destination: &str) -> Option<String> {
    if destination.is_empty()
        || destination.len() > MAX_URL_BYTES
        || destination.chars().any(char::is_control)
        || destination.trim() != destination
    {
        return None;
    }
    let parsed = url::Url::parse(destination).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "mailto").then(|| parsed.to_string())
}

fn paint_text(
    text: String,
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    links: Vec<(std::ops::Range<usize>, String)>,
    formulas: Vec<Formula>,
    mono: &str,
    p: Theme,
    size: f32,
    id: u64,
    panel: u64,
    headings: &navigation::Headings,
    cx: &Context<Workspace>,
) -> Div {
    let (internal, external): (Vec<_>, Vec<_>) = links
        .into_iter()
        .partition(|(_, destination)| navigation::target(destination, headings).is_some());
    let mut active = safe_links(external);
    active.extend(internal);
    if !formulas.is_empty() {
        return formatted::flow(
            text, marks, active, formulas, mono, p, size, id, panel, headings, cx,
        );
    }
    let headings = headings.clone();
    // The parser has already composed link color with nested inline styles.
    // Appending overlapping link spans here corrupts GPUI's sequential text runs.
    let styled = styled_text(&text, &marks, mono);
    if active.is_empty() {
        return div().child(styled);
    }
    let layout = styled.layout().clone();
    let tooltip_links = active.clone();
    div().child(
        div()
            .id(("answer-markdown-link", id))
            .cursor_pointer()
            .child(
                InteractiveText::new(("answer-markdown-text", id), styled).tooltip(
                    move |at, window, cx| {
                        let (_, url) = tooltip_links
                            .iter()
                            .find(|(range, _)| range.contains(&at))?;
                        Some(p.tip(url.clone())(window, cx))
                    },
                ),
            )
            .on_click(
                cx.listener(move |ui, event: &gpui::ClickEvent, window, cx| {
                    let gpui::ClickEvent::Mouse(click) = event else {
                        return;
                    };
                    if click.down.button != gpui::MouseButton::Left {
                        return;
                    }
                    let (Ok(start), Ok(end)) = (
                        layout.index_for_position(click.down.position),
                        layout.index_for_position(click.up.position),
                    ) else {
                        return;
                    };
                    if let Some((_, url)) = active
                        .iter()
                        .find(|(range, _)| range.contains(&start) && range.contains(&end))
                    {
                        if let Some(index) = navigation::target(url, &headings) {
                            ui.jump_answer_anchor(panel, index, cx);
                        } else {
                            ui.open_markdown_url(url, cx);
                        }
                    }
                    let _ = window;
                }),
            ),
    )
}

fn paint(
    block: &Block,
    mono: &str,
    p: Theme,
    size: f32,
    columns: Option<&[f32]>,
    row_index: usize,
    identity: u64,
    panel: u64,
    headings: &navigation::Headings,
    cx: &Context<Workspace>,
) -> Div {
    let base = col()
        .w_full()
        .min_w_0()
        .text_color(rgb(p.text))
        .text_size(px(size))
        .line_height(px(size * 1.68));
    let block_text = |kind: Kind| {
        let (text, marks, links) = match kind {
            Kind::Heading(_) | Kind::Paragraph => (&block.text, &block.marks, &block.links),
            _ => (&block.text, &block.marks, &block.links),
        };
        paint_text(
            text.clone(),
            marks.clone(),
            links.clone(),
            block.formulas.clone(),
            mono,
            p,
            size,
            identity,
            panel,
            headings,
            cx,
        )
    };
    let content = match block.kind.unwrap_or(Kind::Paragraph) {
        Kind::Rule => base
            .py(px(6.))
            .child(div().w_full().h(px(2.)).bg(rgb(p.line))),
        Kind::TableHead | Kind::TableRow => {
            let header = block.kind == Some(Kind::TableHead);
            base.child(
                row()
                    .items_stretch()
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .when(header, |el| {
                        el.font_weight(FontWeight::BOLD)
                            .text_color(rgb(p.accent))
                            .bg(rgb(p.rail))
                    })
                    .when(!header && row_index.is_multiple_of(2), |el| {
                        el.bg(rgb(p.hover))
                    })
                    .children(block.cells.iter().enumerate().map(|(column, cell)| {
                        let width = columns
                            .and_then(|widths| widths.get(column))
                            .copied()
                            .unwrap_or(120.);
                        div()
                            .flex_none()
                            .w(px(width))
                            .px(px(10.))
                            .py(px(6.))
                            .border_r_1()
                            .border_color(rgb(p.line))
                            .when(
                                block.alignments.get(column) == Some(&Alignment::Center),
                                |el| el.text_center(),
                            )
                            .when(
                                block.alignments.get(column) == Some(&Alignment::Right),
                                |el| el.text_right(),
                            )
                            .child(paint_text(
                                cell.text.clone(),
                                cell.marks.clone(),
                                cell.links.clone(),
                                cell.formulas.clone(),
                                mono,
                                p,
                                size,
                                link_id(identity, row_index, column + 1),
                                panel,
                                headings,
                                cx,
                            ))
                    })),
            )
        }
        Kind::DisplayMath => {
            let formula = block.formulas.first();
            base.items_center().py(px(8.)).child(formula.map_or_else(
                || div().child(StyledText::new(block.text.clone())),
                |formula| {
                    math::element(
                        formula.source.clone(),
                        true,
                        size.round().clamp(8., 72.) as u8,
                        p.text,
                    )
                },
            ))
        }
        Kind::Code => {
            let mut code = col()
                .min_w_0()
                .w_full()
                .bg(rgb(p.rail))
                .border_1()
                .border_color(rgb(p.line))
                .rounded_md()
                .font_family(mono.to_owned())
                .text_size(px((size - 1.).max(8.)));
            if !block.language.is_empty() {
                code = code.child(
                    text(&block.language, 10., p.muted)
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgb(p.line))
                        .truncate(),
                );
            }
            base.py(px(5.)).child(
                code.child(
                    div()
                        .id(("answer-code-scroll", identity))
                        .min_w_0()
                        .w_full()
                        .overflow_x_scroll()
                        .child(
                            div()
                                .flex_none()
                                .min_w_full()
                                .whitespace_nowrap()
                                .p(px(10.))
                                .child(
                                    StyledText::new(block.text.clone())
                                        .with_highlights(block.marks.iter().cloned()),
                                ),
                        ),
                ),
            )
        }
        Kind::Heading(level) => {
            let scale = match level {
                1 => 1.72,
                2 => 1.42,
                3 => 1.22,
                4 => 1.08,
                5 => 1.,
                _ => 0.92,
            };
            base.text_size(px(size * scale))
                .line_height(px(size * scale * 1.4))
                .font_weight(FontWeight::BOLD)
                .py(px(5.))
                .when(level <= 2, |el| el.border_b_1().border_color(rgb(p.line)))
                .child(block_text(Kind::Heading(level)))
        }
        Kind::Paragraph => base.py(px(3.)).child(block_text(Kind::Paragraph)),
    };
    let content = if block.list_marker_chars > 0 {
        row()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(px(7.))
            .child(
                text(block.marker.as_deref().unwrap_or(""), size, p.accent)
                    .w(px(block.list_marker_chars as f32 * size * 0.7))
                    .text_right()
                    .flex_none(),
            )
            .child(div().flex_1().min_w_0().child(content))
    } else {
        content
    };
    let mut content = content;
    // Bound native nesting even for adversarial Markdown; the parser retains
    // the full depth, while visible borders stop after the useful viewport.
    for _ in 0..block.quote.min(16) {
        content = div()
            .w_full()
            .min_w_0()
            .border_l_2()
            .border_color(rgb(p.accent))
            .pl(px(10.))
            .child(content);
    }
    div()
        .w_full()
        .min_w_0()
        .pl(px(block.indent.min(16) as f32 * 18.))
        .child(content)
}
