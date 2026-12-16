use gpui::{Div, HighlightStyle, StyledText, div, prelude::*, px, rgb};

// Highlight ranges are computed against the full row, even if a caret or selection splits it.
pub(crate) fn code_text(line: &str, offset: usize, chunk: String) -> Div {
    let mut marks = Vec::new();
    let mut chars = line.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let color = match c {
            '#' => {
                while chars.next().is_some() {}
                0x008000
            }
            '"' | '\'' => {
                while let Some((_, ch)) = chars.next() {
                    if ch == c {
                        break;
                    }
                    if ch == '\\' && c == '"' {
                        chars.next();
                    }
                }
                if chars.peek().is_some_and(|(_, c)| *c == ':') {
                    0x0451a5
                } else {
                    0xa31515
                }
            }
            '[' | ']' | '{' | '}' => 0x0000ff,
            '0'..='9' | '-' => {
                while chars
                    .next_if(|(_, v)| v.is_ascii_digit() || *v == '.')
                    .is_some()
                {}
                0x098658
            }
            _ if c.is_alphabetic() || c == '_' => {
                while chars
                    .next_if(|(_, v)| v.is_alphanumeric() || *v == '_' || *v == '-')
                    .is_some()
                {}
                let end = chars.peek().map_or(line.len(), |(i, _)| *i);
                if matches!(&line[start..end], "true" | "false" | "null") {
                    0x0000ff
                } else {
                    0x795e26
                }
            }
            _ => continue,
        };
        let end = chars.peek().map_or(line.len(), |(i, _)| *i);
        let range = start.saturating_sub(offset)..end.saturating_sub(offset).min(chunk.len());
        if !range.is_empty() {
            marks.push((
                range,
                HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                },
            ));
        }
        if end >= offset + chunk.len() || marks.len() >= 1024 {
            break;
        }
    }
    div()
        .text_color(rgb(0x171717))
        .text_size(px(13.))
        .line_height(px(18.))
        .child(StyledText::new(chunk).with_highlights(marks))
}
