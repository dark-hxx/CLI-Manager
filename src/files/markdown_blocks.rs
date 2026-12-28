//! Parse the current draft once when entering preview. Paint only visible blocks.
use super::{lexer::Language, *};
use gpui::{FontStyle, HighlightStyle, InteractiveText, StyledText, div};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;

fn parser(text: &str) -> Parser<'_> {
    Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
}

pub(super) fn link_at(text: &str, at: usize) -> Option<String> {
    parser(text)
        .into_offset_iter()
        .find_map(|(event, range)| match event {
            Event::Start(Tag::Link { dest_url, .. }) if range.contains(&at) => {
                Some(dest_url.into_string())
            }
            _ => None,
        })
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    bold: usize,
    italic: usize,
    strike: usize,
    code: bool,
    link: bool,
}

#[derive(Clone, Copy)]
enum LinkMode {
    Workspace,
    ExternalOnly,
}

fn external_http_url(href: &str) -> Option<url::Url> {
    let href = href.trim();
    if href.is_empty() || href.contains(char::is_control) {
        return None;
    }
    let url = url::Url::parse(href).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

#[derive(Default)]
struct Cell {
    text: String,
    marks: Vec<(Range<usize>, Style)>,
    links: Vec<(Range<usize>, String)>,
}

impl Cell {
    fn append(&mut self, value: &str, style: Style) {
        let start = self.text.len();
        self.text.push_str(value);
        if !value.is_empty() && style != Style::default() {
            self.marks.push((start..self.text.len(), style));
        }
    }

    fn render(&self, id: usize, mode: LinkMode, p: Theme, cx: &Context<Workspace>) -> Div {
        let highlights = self.marks.iter().map(|(range, style)| {
            (
                range.clone(),
                HighlightStyle {
                    color: style.link.then(|| rgb(p.accent).into()),
                    font_weight: (style.bold > 0).then_some(FontWeight::BOLD),
                    font_style: (style.italic > 0).then_some(FontStyle::Italic),
                    strikethrough: (style.strike > 0).then_some(gpui::StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    background_color: style.code.then(|| rgb(p.hover).into()),
                    ..Default::default()
                },
            )
        });
        let fonts = self
            .marks
            .iter()
            .filter(|(_, s)| s.code)
            .map(|(r, _)| (r.clone(), crate::platform::CODE_FONT.into()));
        let styled = StyledText::new(self.text.clone())
            .with_highlights(highlights)
            .with_font_family_overrides(fonts);
        let active_links: Vec<(Range<usize>, String)> = match mode {
            LinkMode::Workspace => self.links.clone(),
            LinkMode::ExternalOnly => self
                .links
                .iter()
                .filter(|(_, url)| external_http_url(url).is_some())
                .cloned()
                .collect(),
        };
        if active_links.is_empty() {
            return div().child(styled);
        }
        // InteractiveText installs its mouse-up listener on the next paint.
        // A fast click can finish before then. Resolve both ends on one click
        // using the actual shaped positions, and never launch on a right click.
        let layout = styled.layout().clone();
        let tips = active_links.clone();
        let (wrapper_prefix, text_prefix) = match mode {
            LinkMode::Workspace => ("markdown-link", "link-hints"),
            LinkMode::ExternalOnly => ("about-md-link", "about-link-hints"),
        };
        div().child(
            div()
                .id((wrapper_prefix, id))
                .cursor_pointer()
                .child(
                    InteractiveText::new((text_prefix, id), styled).tooltip(move |at, w, cx| {
                        let (_, url) = tips.iter().find(|(range, _)| range.contains(&at))?;
                        Some(p.tip(url.clone())(w, cx))
                    }),
                )
                .on_click(cx.listener(move |ui, event: &gpui::ClickEvent, _, cx| {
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
                    if let Some((_, url)) = active_links
                        .iter()
                        .find(|(range, _)| range.contains(&start) && range.contains(&end))
                    {
                        match mode {
                            LinkMode::Workspace => ui.follow_markdown_link(url, true, cx),
                            LinkMode::ExternalOnly => {
                                if let Some(target) = external_http_url(url) {
                                    cx.open_url(target.as_str());
                                }
                            }
                        }
                    }
                })),
        )
    }
}

#[derive(Default)]
enum Kind {
    #[default]
    Paragraph,
    Heading(usize),
    Code(Language, lexer::State),
    Table(bool),
    Rule,
}

#[derive(Default)]
pub(crate) struct Block {
    kind: Kind,
    cell: Cell,
    columns: Vec<Cell>,
    quote: bool,
    indent: usize,
    pub(super) heading: Option<(String, usize)>,
    /// 代码块开头写的语言名。
    language: String,
}

pub(crate) fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut block = Block::default();
    let mut counts = HashMap::<String, usize>::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut quote = 0usize;
    let mut style = Style::default();
    let mut link = None;
    // A large reference definition may be reused by thousands of links.
    let mut link_budget = 2 * MAX_BYTES;
    let finish = |blocks: &mut Vec<Block>, block: &mut Block| {
        if !block.cell.text.is_empty() || !matches!(block.kind, Kind::Paragraph) {
            blocks.push(std::mem::take(block));
        }
    };
    for (event, range) in parser(text).into_offset_iter() {
        block.quote = quote > 0;
        block.indent = lists.len().saturating_sub(1);
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    finish(&mut blocks, &mut block);
                    block.kind = Kind::Heading(level as usize);
                    block.heading = Some((String::new(), range.start));
                }
                Tag::CodeBlock(info) => {
                    finish(&mut blocks, &mut block);
                    let ext = match &info {
                        CodeBlockKind::Fenced(s) => s.split_whitespace().next().unwrap_or(""),
                        _ => "",
                    };
                    block.language = ext.chars().take(24).collect();
                    let ext = match ext {
                        "rust" => "rs",
                        "javascript" => "js",
                        "typescript" => "ts",
                        "python" => "py",
                        "shell" => "sh",
                        other => other,
                    };
                    block.kind = Kind::Code(
                        Language::for_path(Path::new(&format!("code.{ext}"))),
                        lexer::State::default(),
                    );
                }
                Tag::TableHead | Tag::TableRow => {
                    finish(&mut blocks, &mut block);
                    block.kind = Kind::Table(matches!(tag, Tag::TableHead));
                }
                Tag::Strong => style.bold += 1,
                Tag::Emphasis => style.italic += 1,
                Tag::Strikethrough => style.strike += 1,
                Tag::BlockQuote(_) => quote += 1,
                Tag::List(n) => {
                    finish(&mut blocks, &mut block);
                    lists.push(n);
                }
                Tag::Item => {
                    finish(&mut blocks, &mut block);
                    if let Some(Some(n)) = lists.last_mut() {
                        block.cell.text = format!("{n}.  ");
                        *n = n.saturating_add(1);
                    } else {
                        block.cell.text = "•  ".into();
                    }
                }
                Tag::Link { dest_url, .. }
                    if dest_url.len() <= 4096 && dest_url.len() <= link_budget =>
                {
                    link_budget -= dest_url.len();
                    link = Some((block.cell.text.len(), dest_url.into_string()));
                    style.link = true;
                }
                Tag::Image { .. } => block.cell.text.push_str("▧ "),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    if let Some((id, _)) = &mut block.heading {
                        let base = block
                            .cell
                            .text
                            .trim()
                            .to_lowercase()
                            .chars()
                            .filter(|c| {
                                c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_')
                            })
                            .map(|c| if c.is_whitespace() { '-' } else { c })
                            .collect::<String>();
                        let n = counts.entry(base.clone()).or_default();
                        *id = if *n == 0 { base } else { format!("{base}-{n}") };
                        *n += 1;
                    }
                    finish(&mut blocks, &mut block);
                }
                TagEnd::TableCell => block.columns.push(std::mem::take(&mut block.cell)),
                TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::CodeBlock => finish(&mut blocks, &mut block),
                TagEnd::List(_) => {
                    lists.pop();
                }
                TagEnd::BlockQuote(_) => {
                    finish(&mut blocks, &mut block);
                    quote = quote.saturating_sub(1);
                }
                TagEnd::Strong => style.bold = style.bold.saturating_sub(1),
                TagEnd::Emphasis => style.italic = style.italic.saturating_sub(1),
                TagEnd::Strikethrough => style.strike = style.strike.saturating_sub(1),
                TagEnd::Link => {
                    if let Some((start, href)) = link.take() {
                        block.cell.links.push((start..block.cell.text.len(), href));
                    }
                    style.link = false;
                }
                _ => {}
            },
            Event::Text(s) if matches!(block.kind, Kind::Code(..)) => {
                for line in s.split_inclusive('\n') {
                    if block.cell.text.len() >= 8192
                        && let Kind::Code(lang, mut state) = block.kind
                    {
                        for previous in block.cell.text.lines() {
                            state = lang.scan(previous, state, |_, _| {});
                        }
                        finish(&mut blocks, &mut block);
                        block.kind = Kind::Code(lang, state);
                    }
                    block.cell.text.push_str(line);
                }
            }
            Event::Text(s) => block.cell.append(&s, style),
            Event::Code(s) => block.cell.append(
                &s,
                Style {
                    code: true,
                    ..style
                },
            ),
            Event::SoftBreak
                if block.cell.text.len() >= 8192
                    && link.is_none()
                    && matches!(block.kind, Kind::Paragraph) =>
            {
                finish(&mut blocks, &mut block)
            }
            Event::SoftBreak => block.cell.append(" ", style),
            Event::HardBreak => block.cell.append("\n", style),
            Event::Rule => {
                block.kind = Kind::Rule;
                finish(&mut blocks, &mut block);
            }
            Event::TaskListMarker(checked) => {
                block.cell.text = if checked { "☑  " } else { "☐  " }.into()
            }
            // No HTML evaluation, remote image requests, or embedded web content.
            _ => {}
        }
    }
    finish(&mut blocks, &mut block);
    blocks
}

impl Block {
    /// 代码块的原文，供复制。
    pub(crate) fn code(&self) -> Option<&str> {
        matches!(self.kind, Kind::Code(..)).then(|| self.cell.text.trim_end_matches('\n'))
    }

    pub(crate) fn language(&self) -> &str {
        &self.language
    }

    pub(super) fn render(&self, index: usize, size: f32, p: Theme, cx: &Context<Workspace>) -> Div {
        self.render_block(index, size, false, p, cx)
    }

    pub(crate) fn render_compact(
        &self,
        index: usize,
        size: f32,
        p: Theme,
        cx: &Context<Workspace>,
    ) -> Div {
        self.render_block(index, size, true, p, cx)
    }

    fn render_block(
        &self,
        index: usize,
        size: f32,
        compact: bool,
        p: Theme,
        cx: &Context<Workspace>,
    ) -> Div {
        let mode = if compact {
            LinkMode::ExternalOnly
        } else {
            LinkMode::Workspace
        };
        let mut base = col()
            .w_full()
            .min_w_0()
            .text_color(rgb(if compact { p.sub } else { p.text }))
            .text_size(px(size))
            .line_height(px(size * if compact { 1.55 } else { 1.65 }))
            .when(!compact, |el| {
                el.px(px(16.))
                    .pl(px(16. + self.indent.min(6) as f32 * 14.))
                    .when(index == 0, |el| el.pt(px(12.)))
            })
            .when(compact, |el| el.pl(px(self.indent.min(4) as f32 * 12.)));
        match self.kind {
            Kind::Rule => base
                .py(px(if compact { 6. } else { 10. }))
                .child(div().w_full().h(px(1.)).bg(rgb(p.line))),
            Kind::Table(header) => {
                let row_id = if compact {
                    ("about-md-table-row", index)
                } else {
                    ("markdown-table-row", index)
                };
                base.child(
                    row()
                        .id(row_id)
                        .items_start()
                        .w_full()
                        .border_b_1()
                        .border_color(rgb(p.line))
                        .when(header, |el| {
                            el.font_weight(FontWeight::SEMIBOLD).bg(rgb(p.rail))
                        })
                        .children(self.columns.iter().enumerate().map(|(i, cell)| {
                            cell.render(index.saturating_mul(64).saturating_add(i), mode, p, cx)
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(6.))
                                .py(px(4.))
                        })),
                )
            }
            Kind::Code(language, mut state) => {
                let raw = self.cell.text.trim_end_matches('\n');
                let mut marks = vec![];
                let mut start = 0;

                for line in raw.split_inclusive('\n') {
                    state = language.scan(line, state, |range, token| {
                        marks.push((
                            start + range.start..start + range.end,
                            HighlightStyle {
                                color: Some(rgb(token.color(p)).into()),
                                ..Default::default()
                            },
                        ))
                    });
                    start += line.len();
                }
                base.py(px(if compact { 4. } else { 6. })).child(
                    div()
                        .bg(rgb(p.rail))
                        .rounded_md()
                        .p(px(if compact { 8. } else { 10. }))
                        .font_family(crate::platform::CODE_FONT)
                        .child(StyledText::new(raw.to_owned()).with_highlights(marks)),
                )
            }
            Kind::Paragraph | Kind::Heading(_) => {
                if let Kind::Heading(level) = self.kind {
                    let heading = size
                        * match (compact, level) {
                            (true, 1) => 1.35,
                            (true, 2) => 1.2,
                            (true, 3) => 1.1,
                            (true, _) => 1.05,
                            (false, 1) => 1.85,
                            (false, 2) => 1.5,
                            (false, 3) => 1.3,
                            (false, _) => 1.1,
                        };
                    base = base
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(heading))
                        .line_height(px(heading * if compact { 1.4 } else { 1.45 }))
                        .when(compact, |el| el.text_color(rgb(p.text)))
                        .when(!compact || index > 0, |el| {
                            el.pt(px(if compact { 6. } else { 12. }))
                        });
                }
                base.py(px(if compact { 2. } else { 5. })).child(
                    self.cell
                        .render(index.saturating_mul(64), mode, p, cx)
                        .when(self.quote, |el| {
                            el.border_l_2()
                                .border_color(rgb(p.accent))
                                .text_color(rgb(p.sub))
                                .pl(px(10.))
                        }),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_headings_links_code_and_tables() {
        let text = "# **标题** X!\n\n~~~rs\n# not heading\n[no](skip)\n~~~\n\n标题 X!\n---\n\n[a][ref]\n\n[ref]: b.md\n\n| A | B |\n|---|---|\n| 中文 | 2 |";
        let blocks = parse(text);
        let headings: Vec<_> = blocks
            .iter()
            .filter_map(|b| b.heading.as_ref().map(|h| h.0.as_str()))
            .collect();
        assert_eq!(headings, ["标题-x", "标题-x-1"]);
        assert_eq!(blocks.last().unwrap().columns[0].text, "中文");
        assert_eq!(link_at(text, text.find("skip").unwrap()), None);
        assert_eq!(
            link_at(text, text.find("[a]").unwrap()).as_deref(),
            Some("b.md")
        );
    }

    #[test]
    fn external_http_url_only_permits_http_and_https_links() {
        assert_eq!(
            external_http_url(" https://github.com/dark-hxx/CLI-Manager ")
                .as_ref()
                .map(url::Url::as_str),
            Some("https://github.com/dark-hxx/CLI-Manager")
        );
        assert_eq!(
            external_http_url("http://example.org/notes")
                .as_ref()
                .map(url::Url::as_str),
            Some("http://example.org/notes")
        );
        for blocked in [
            "",
            "javascript:alert(1)",
            "file:///C:/Windows/win.ini",
            "mailto:user@example.org",
            "../README.md",
            "/docs/guide.md",
            "https://example.org/a\nb",
        ] {
            assert_eq!(external_http_url(blocked), None, "{blocked}");
        }
    }
}
