//! 历史详情 Markdown 与工具参数只读渲染，不执行脚本也不请求外部资源。
use crate::{files::lexer, style::Theme};
use gpui::{FontWeight, HighlightStyle, px, rgb};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InlineSpan {
    pub range: Range<usize>,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    pub color: Option<u32>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct TextRunData {
    pub text: String,
    pub spans: Vec<InlineSpan>,
}

impl TextRunData {
    fn push(&mut self, value: &str, style: InlineStyle) {
        let start = self.text.len();
        self.text.push_str(value);
        if !value.is_empty() && style.any() {
            self.spans.push(InlineSpan {
                range: start..self.text.len(),
                bold: style.bold > 0,
                italic: style.italic > 0,
                strike: style.strike > 0,
                code: style.code,
                link: style.link,
                color: None,
            });
        }
    }

    pub fn highlight_ranges(
        &self,
        mono: &str,
        p: Theme,
    ) -> (
        Vec<(Range<usize>, HighlightStyle)>,
        Vec<(Range<usize>, gpui::SharedString)>,
    ) {
        let mut marks = Vec::with_capacity(self.spans.len());
        let mut fonts = Vec::new();
        for span in &self.spans {
            let mut style = HighlightStyle::default();
            if let Some(color) = span.color {
                style.color = Some(rgb(color).into());
            } else if span.link {
                style.color = Some(rgb(p.accent).into());
            }
            if span.bold {
                style.font_weight = Some(FontWeight::SEMIBOLD);
            }
            if span.italic {
                style.font_style = Some(gpui::FontStyle::Italic);
            }
            if span.strike {
                style.strikethrough = Some(gpui::StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            }
            if span.code {
                style.background_color = Some(rgb(p.hover).into());
                fonts.push((span.range.clone(), mono.to_owned().into()));
            }
            marks.push((span.range.clone(), style));
        }
        (marks, fonts)
    }
}

#[derive(Clone, Copy, Default)]
struct InlineStyle {
    bold: usize,
    italic: usize,
    strike: usize,
    code: bool,
    link: bool,
}

impl InlineStyle {
    fn any(self) -> bool {
        self.bold > 0 || self.italic > 0 || self.strike > 0 || self.code || self.link
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MdBlock {
    Heading {
        level: usize,
        content: TextRunData,
    },
    Paragraph {
        content: TextRunData,
        quote: bool,
        indent: usize,
    },
    Code {
        language: String,
        content: TextRunData,
    },
    TableRow {
        header: bool,
        cells: Vec<TextRunData>,
    },
    Rule,
}

fn code_language(info: &str) -> (String, lexer::Language) {
    let raw = info.split_whitespace().next().unwrap_or("").trim();
    let label = raw.chars().take(40).collect::<String>();
    let lower = raw.to_ascii_lowercase();
    let ext = match lower.as_str() {
        "rust" => "rs",
        "javascript" => "js",
        "typescript" => "ts",
        "python" => "py",
        "shell" | "bash" | "zsh" | "pwsh" | "powershell" => "sh",
        "yml" => "yaml",
        "jsonc" => "json",
        other => other,
    };
    let lang = if ext.is_empty() {
        lexer::Language::Plain
    } else {
        lexer::Language::for_path(Path::new(&format!("code.{ext}")))
    };
    (label, lang)
}

pub(super) fn parse(body: &str, p: Theme) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut quote = 0usize;
    let mut style = InlineStyle::default();
    let mut cell = TextRunData::default();
    let mut columns: Vec<TextRunData> = Vec::new();
    let mut in_table = false;
    let mut table_header = false;
    let mut in_heading: Option<usize> = None;
    let mut in_code: Option<(String, lexer::Language)> = None;
    let mut in_item = false;

    let flush_para =
        |blocks: &mut Vec<MdBlock>, cell: &mut TextRunData, quote: usize, lists: &[Option<u64>]| {
            let trimmed_len = cell.text.trim_end_matches('\n').len();
            if trimmed_len > 0 {
                if trimmed_len < cell.text.len() {
                    cell.text.truncate(trimmed_len);
                    cell.spans.retain_mut(|s| {
                        s.range.start < trimmed_len && {
                            s.range.end = s.range.end.min(trimmed_len);
                            s.range.start < s.range.end
                        }
                    });
                }
                blocks.push(MdBlock::Paragraph {
                    content: std::mem::take(cell),
                    quote: quote > 0,
                    indent: lists.len().saturating_sub(1),
                });
            } else {
                *cell = TextRunData::default();
            }
        };

    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(body, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    in_heading = Some(level as usize);
                }
                Tag::CodeBlock(kind) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    let info = match kind {
                        CodeBlockKind::Fenced(s) => s.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    in_code = Some(code_language(&info));
                }
                Tag::Table(_) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    in_table = true;
                }
                Tag::TableHead => {
                    table_header = true;
                    columns.clear();
                }
                Tag::TableRow => {
                    table_header = false;
                    columns.clear();
                }
                Tag::TableCell => {
                    cell = TextRunData::default();
                }
                Tag::BlockQuote(_) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    quote += 1;
                }
                Tag::List(start) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    lists.push(start);
                }
                Tag::Item => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    in_item = true;
                    if let Some(Some(n)) = lists.last_mut() {
                        cell.text = format!("{n}.  ");
                        *n = n.saturating_add(1);
                    } else {
                        cell.text = "•  ".into();
                    }
                }
                Tag::Strong => style.bold += 1,
                Tag::Emphasis => style.italic += 1,
                Tag::Strikethrough => style.strike += 1,
                Tag::Link { .. } => style.link = true,
                Tag::Image { .. } => cell.text.push_str("[图片] "),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    let level = in_heading.take().unwrap_or(1);
                    let content = std::mem::take(&mut cell);
                    if !content.text.trim().is_empty() {
                        blocks.push(MdBlock::Heading { level, content });
                    }
                }
                TagEnd::CodeBlock => {
                    let (language, lang) = in_code.take().unwrap_or_default();
                    let raw = cell.text.trim_end_matches(&['\n', '\r'][..]).to_owned();
                    let mut spans = Vec::new();
                    if !raw.is_empty() && lang != lexer::Language::Plain {
                        let mut state = lexer::State::default();
                        let mut offset = 0usize;
                        for line in raw.split_inclusive('\n') {
                            state = lang.scan(line, state, |range, token| {
                                spans.push(InlineSpan {
                                    range: offset + range.start..offset + range.end,
                                    bold: false,
                                    italic: false,
                                    strike: false,
                                    code: false,
                                    link: false,
                                    color: Some(token.color(p)),
                                });
                            });
                            offset += line.len();
                        }
                    }
                    blocks.push(MdBlock::Code {
                        language,
                        content: TextRunData { text: raw, spans },
                    });
                    cell = TextRunData::default();
                }
                TagEnd::TableCell => {
                    columns.push(std::mem::take(&mut cell));
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    blocks.push(MdBlock::TableRow {
                        header: table_header,
                        cells: std::mem::take(&mut columns),
                    });
                }
                TagEnd::Table => {
                    in_table = false;
                }
                TagEnd::BlockQuote(_) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    quote = quote.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    flush_para(&mut blocks, &mut cell, quote, &lists);
                    lists.pop();
                }
                TagEnd::Paragraph | TagEnd::Item => {
                    if matches!(tag, TagEnd::Item) {
                        in_item = false;
                    }
                    if !in_table {
                        flush_para(&mut blocks, &mut cell, quote, &lists);
                    }
                }
                TagEnd::Strong => style.bold = style.bold.saturating_sub(1),
                TagEnd::Emphasis => style.italic = style.italic.saturating_sub(1),
                TagEnd::Strikethrough => style.strike = style.strike.saturating_sub(1),
                TagEnd::Link => style.link = false,
                _ => {}
            },
            Event::Text(s) => {
                if in_code.is_some() {
                    cell.text.push_str(&s);
                } else {
                    cell.push(&s, style);
                }
            }
            Event::Code(s) => cell.push(
                &s,
                InlineStyle {
                    code: true,
                    ..style
                },
            ),
            Event::SoftBreak | Event::HardBreak => {
                if in_code.is_some() {
                    cell.text.push('\n');
                } else if in_table {
                    cell.push(" ", style);
                } else {
                    cell.push("\n", style);
                }
            }
            Event::Rule => {
                flush_para(&mut blocks, &mut cell, quote, &lists);
                blocks.push(MdBlock::Rule);
            }
            Event::TaskListMarker(checked) => {
                if in_item {
                    cell.text = if checked { "☑  " } else { "☐  " }.into();
                }
            }
            _ => {}
        }
    }
    flush_para(&mut blocks, &mut cell, quote, &lists);
    if blocks.is_empty() && !body.trim().is_empty() {
        blocks.push(MdBlock::Paragraph {
            content: TextRunData {
                text: body.to_owned(),
                spans: Vec::new(),
            },
            quote: false,
            indent: 0,
        });
    }
    blocks
}

/// 将单行紧凑工具调用 JSON 格式化为更易读的多行文本（解开转义反斜杠）。
pub(super) fn format_tool_body(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return Cow::Borrowed(raw);
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(trimmed)
    else {
        return Cow::Borrowed(raw);
    };
    if map.is_empty() {
        return Cow::Borrowed("{}");
    }
    let all_scalar = map.len() <= 12
        && map.values().all(|v| {
            matches!(
                v,
                serde_json::Value::String(_)
                    | serde_json::Value::Number(_)
                    | serde_json::Value::Bool(_)
                    | serde_json::Value::Null
            )
        });
    if all_scalar {
        let mut out = String::new();
        for (i, (k, v)) in map.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(k);
            out.push_str(": ");
            match v {
                serde_json::Value::String(s) => out.push_str(s),
                serde_json::Value::Null => out.push_str("null"),
                other => out.push_str(&other.to_string()),
            }
        }
        return Cow::Owned(out);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(map))
        .map(Cow::Owned)
        .unwrap_or(Cow::Borrowed(raw))
}
