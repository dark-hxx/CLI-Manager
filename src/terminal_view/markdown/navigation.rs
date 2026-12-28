//! Answer-local heading targets use the scroll container's direct child indices.
use super::*;
use std::{collections::BTreeMap, rc::Rc, sync::LazyLock};

pub(super) type Headings = Rc<BTreeMap<String, usize>>;

static PUNCTUATION: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[\p{P}\p{S}]").expect("heading punctuation pattern is valid")
});

pub(super) fn headings(blocks: &[Block]) -> Headings {
    let mut counts = BTreeMap::new();
    let mut targets = BTreeMap::new();
    let mut child = 0;
    let mut index = 0;
    while index < blocks.len() {
        if matches!(blocks[index].kind, Some(Kind::Heading(_))) {
            let base = slug(&blocks[index].text);
            let count = counts.entry(base.clone()).or_insert(0usize);
            let id = if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            };
            *count += 1;
            // Duplicate generated IDs have the same first-match behavior as the DOM.
            targets.entry(id).or_insert(child);
        }
        if blocks[index].kind == Some(Kind::TableHead) {
            index += 1;
            while index < blocks.len() && blocks[index].kind == Some(Kind::TableRow) {
                index += 1;
            }
        } else {
            index += 1;
        }
        child += 1;
    }
    Rc::new(targets)
}

fn slug(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let plain = PUNCTUATION.replace_all(&lower, |captures: &regex::Captures<'_>| {
        match &captures[0] {
            "-" => "-",
            "_" => "_",
            _ => "",
        }
    });
    plain
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect()
}

pub(super) fn fragment(destination: &str) -> Option<String> {
    if destination.len() > MAX_URL_BYTES || destination.chars().any(char::is_control) {
        return None;
    }
    let encoded = destination.strip_prefix('#')?;
    let bytes = encoded.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if !bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
                || !bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit)
            {
                return None;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    let decoded = percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .ok()?;
    (!decoded.chars().any(char::is_control)).then(|| decoded.into_owned())
}

pub(super) fn target(destination: &str, headings: &Headings) -> Option<usize> {
    let id = fragment(destination)?;
    if id.is_empty() {
        Some(0)
    } else {
        headings.get(&id).copied()
    }
}
