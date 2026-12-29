//! GFM literal links, applied only to ordinary parser text (never code or alt text).
use super::*;
use std::ops::Range;
use std::sync::LazyLock;

static CANDIDATES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)https?://[^\s<>]+|www\.[^\s<>]+|[a-z0-9._+\-]+@[a-z0-9](?:[a-z0-9.\-]*[a-z0-9])?\.[a-z]{2,}",
    )
    .expect("literal link pattern is valid")
});

pub(super) fn push(block: &mut Block, value: &str, style: HighlightStyle, p: Theme) -> bool {
    let mut cursor = 0;
    let mut limited = false;
    for candidate in CANDIDATES.find_iter(value) {
        let start = candidate.start();
        let Some((range, destination)) = link(value, start..candidate.end()) else {
            continue;
        };
        block.push(&value[cursor..start], style);
        let mut linked = style;
        linked.color = Some(rgb(p.accent).into());
        let offset = block.text.len();
        block.push(&value[range.clone()], linked);
        limited |= block.push_link(offset, destination);
        cursor = range.end;
    }
    block.push(&value[cursor..], style);
    limited
}

fn link(value: &str, mut range: Range<usize>) -> Option<(Range<usize>, String)> {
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
        // GFM excludes terminal punctuation, unmatched closing parentheses and
        // a final entity reference from the clickable part, not from the text.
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
    if web {
        let parsed = url::Url::parse(&destination).ok()?;
        let host = parsed.host_str()?;
        let labels: Vec<_> = host.split('.').collect();
        if labels.len() < 2
            || labels.iter().any(|label| label.is_empty())
            || labels.iter().rev().take(2).any(|label| label.contains('_'))
        {
            return None;
        }
    }
    allowed_destination(&destination).map(|url| (range, url))
}
