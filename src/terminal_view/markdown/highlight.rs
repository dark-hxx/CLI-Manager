//! Offline, bounded highlighting for fenced answer-preview code.
use crate::style::Theme;
use gpui::{HighlightStyle, rgb};
use std::{cell::RefCell, collections::VecDeque, ops::Range, sync::OnceLock};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, StyleModifier, Theme as SyntaxTheme, ThemeItem},
    parsing::{SyntaxReference, SyntaxSet},
};

const MAX_BYTES: usize = 64 * 1024;
const MAX_LINE_BYTES: usize = 4096;
const MAX_LINES: usize = 1024;
const MAX_SPANS: usize = 8192;

type Marks = Vec<(Range<usize>, HighlightStyle)>;
const CACHE_ENTRIES: usize = 16;
const CACHE_BYTES: usize = 512 * 1024;

struct Cached {
    text: String,
    language: String,
    palette: [u32; 7],
    marks: Marks,
}

#[derive(Default)]
struct Cache(VecDeque<Cached>);

impl Cache {
    fn get(&mut self, text: &str, language: &str, palette: [u32; 7]) -> Option<Marks> {
        let at = self.0.iter().position(|entry| {
            entry.palette == palette && entry.language == language && entry.text == text
        })?;
        let entry = self.0.remove(at)?;
        let marks = entry.marks.clone();
        self.0.push_back(entry);
        Some(marks)
    }

    fn insert(&mut self, entry: Cached) {
        let incoming = entry.text.len();
        if incoming > CACHE_BYTES {
            return;
        }
        while self.0.len() >= CACHE_ENTRIES
            || self.0.iter().map(|entry| entry.text.len()).sum::<usize>() + incoming > CACHE_BYTES
        {
            self.0.pop_front();
        }
        self.0.push_back(entry);
    }
}

thread_local! {
    // Bound both retained source and mark vectors; cache lifetime is the UI thread's.
    // No source is persisted or shared across threads.
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Empty marks mean plain text, including unknown languages and budget/error fallback.
/// Keep the original text unchanged: all offsets are UTF-8 byte offsets into `text`.
/// Input limits bound work, not wall time: a single regex or cold syntax load cannot
/// be interrupted here. A small palette-aware LRU avoids reparsing on every frame.
pub(crate) fn code(text: &str, language: &str, p: Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    if text.is_empty() || text.len() > MAX_BYTES || language.len() > 64 {
        return Vec::new();
    }
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() {
        return Vec::new();
    }
    let palette = [p.text, p.bg, p.sub, p.accent, p.blue, p.green, p.red];
    if let Some(marks) = CACHE.with(|cache| cache.borrow_mut().get(text, &language, palette)) {
        return marks;
    }
    // The bundled loader and lazy regex compiler have internal expects. A bad
    // embedded definition must not take down the preview (on unwind builds).
    let marks = if within_budget(text) {
        std::panic::catch_unwind(|| highlight(text, &language, p))
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    CACHE.with(|cache| {
        cache.borrow_mut().insert(Cached {
            text: text.to_owned(),
            language,
            palette,
            marks: marks.clone(),
        })
    });
    marks
}

fn within_budget(text: &str) -> bool {
    text.len() <= MAX_BYTES
        && text
            .split_inclusive('\n')
            .enumerate()
            .all(|(i, line)| i < MAX_LINES && line.len() <= MAX_LINE_BYTES)
}

fn syntax_set() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

fn syntax<'a>(set: &'a SyntaxSet, language: &str) -> Option<&'a SyntaxReference> {
    let language = language.to_ascii_lowercase();
    let extension = match language.as_str() {
        "bash" | "sh" | "shell" | "zsh" => "sh",
        "javascript" | "js" => "js",
        // The fancy bundle omits Babel. TSX supports JSX without loading a
        // second regex backend or silently dropping tag/expression highlighting.
        "jsx" | "tsx" | "typescriptreact" => "tsx",
        "typescript" | "ts" => "ts",
        "json" | "jsonl" | "ndjson" => "json",
        "markdown" | "md" => "md",
        "rust" | "rs" => "rs",
        "diff" | "patch" => "diff",
        "css" => "css",
        "" | "text" | "txt" | "plain" | "plaintext" => return None,
        _ => return None,
    };
    set.find_syntax_by_extension(extension)
}

fn highlight(text: &str, language: &str, p: Theme) -> Option<Marks> {
    if language.is_empty() {
        return Some(Vec::new());
    }
    if matches!(
        language.to_ascii_lowercase().as_str(),
        "powershell" | "ps1" | "pwsh"
    ) {
        // two-face's fancy-regex bundle explicitly excludes PowerShell.
        return powershell(text, p);
    }
    let set = syntax_set();
    let syntax = syntax(set, language)?;
    let theme = syntax_theme(p)?;
    let mut highlighter = HighlightLines::new(syntax, &theme);
    let mut marks = Vec::new();
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        // One state for the whole fence, including embedded languages, multiline
        // comments, template strings, raw strings and shell heredocs.
        for (style, token) in highlighter.highlight_line(line, set).ok()? {
            let end = offset.checked_add(token.len())?;
            if end > text.len() || !text.is_char_boundary(offset) || !text.is_char_boundary(end) {
                return None;
            }
            let color = (u32::from(style.foreground.r) << 16)
                | (u32::from(style.foreground.g) << 8)
                | u32::from(style.foreground.b);
            if color != p.text {
                push(&mut marks, offset..end, color)?;
            }
            offset = end;
        }
    }
    (offset == text.len()).then_some(marks)
}

fn syntax_theme(p: Theme) -> Option<SyntaxTheme> {
    let mut theme = SyntaxTheme::default();
    theme.settings.foreground = Some(color(p.text));
    theme.settings.background = Some(color(p.bg));
    // More specific scope selectors override enclosing scopes (e.g. interpolation
    // inside strings). No fixed editor theme or background overrides the terminal.
    for (scope, value) in [
        ("comment", p.sub),
        ("string", p.green),
        ("constant", p.accent),
        ("keyword, storage", p.accent),
        ("entity.name, support", p.blue),
        (
            "variable, variable.other.member, entity.other.attribute-name",
            p.blue,
        ),
        ("constant.character.escape", p.accent),
        (
            "punctuation.definition.template-expression, keyword.operator",
            p.accent,
        ),
        ("markup.heading, markup.bold, markup.italic", p.accent),
        ("markup.underline.link", p.blue),
        ("markup.raw", p.green),
        ("markup.inserted", p.green),
        ("markup.deleted", p.red),
        ("meta.diff.range, meta.diff.header", p.blue),
        ("invalid", p.red),
    ] {
        theme.scopes.push(ThemeItem {
            scope: scope.parse().ok()?,
            style: StyleModifier {
                foreground: Some(color(value)),
                ..Default::default()
            },
        });
    }
    Some(theme)
}

fn color(value: u32) -> Color {
    Color {
        r: (value >> 16) as u8,
        g: (value >> 8) as u8,
        b: value as u8,
        a: 255,
    }
}

fn push(marks: &mut Marks, range: Range<usize>, color: u32) -> Option<()> {
    if range.is_empty() {
        return Some(());
    }
    let style = HighlightStyle {
        color: Some(rgb(color).into()),
        ..Default::default()
    };
    if let Some((previous, previous_style)) = marks.last_mut()
        && previous.end == range.start
        && *previous_style == style
    {
        previous.end = range.end;
        return Some(());
    }
    if marks.len() >= MAX_SPANS {
        return None;
    }
    marks.push((range, style));
    Some(())
}

#[derive(Clone, Copy)]
enum PowerState {
    Normal,
    Comment(usize),
    Quote(char),
    Here(char),
}

/// Conservative PowerShell scanner, not a Prism/PowerShell parser. Handles the
/// multiline constructs absent from the bundle; it never evaluates code.
fn powershell(text: &str, p: Theme) -> Option<Marks> {
    let mut state = PowerState::Normal;
    let mut marks = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let mut at = 0;
        if let PowerState::Here(quote) = state {
            let close = if quote == '\'' { "'@" } else { "\"@" };
            if line.starts_with(close) {
                push(&mut marks, offset..offset + 2, p.green)?;
                at = 2;
                state = PowerState::Normal;
            } else {
                push(&mut marks, offset..offset + line.len(), p.green)?;
                offset += line.len();
                continue;
            }
        }
        while at < line.len() {
            let start = at;
            let rest = &line[at..];
            let mut value = None;
            match state {
                PowerState::Comment(mut depth) => {
                    while at < line.len() {
                        if line[at..].starts_with("<#") {
                            depth += 1;
                            at += 2;
                        } else if line[at..].starts_with("#>") {
                            depth -= 1;
                            at += 2;
                            if depth == 0 {
                                break;
                            }
                        } else {
                            at += line[at..].chars().next()?.len_utf8();
                        }
                    }
                    state = if depth == 0 {
                        PowerState::Normal
                    } else {
                        PowerState::Comment(depth)
                    };
                    value = Some(p.sub);
                }
                PowerState::Quote(quote) => {
                    while at < line.len() {
                        let ch = line[at..].chars().next()?;
                        at += ch.len_utf8();
                        if (quote == '"' && ch == '`')
                            || (quote == '\'' && ch == quote && line[at..].starts_with(quote))
                        {
                            if let Some(next) = line[at..].chars().next() {
                                at += next.len_utf8();
                            }
                        } else if ch == quote {
                            state = PowerState::Normal;
                            break;
                        }
                    }
                    value = Some(p.green);
                }
                PowerState::Here(_) => unreachable!(),
                PowerState::Normal => {
                    let ch = rest.chars().next()?;
                    at += ch.len_utf8();
                    if rest.starts_with("<#") {
                        at += 1;
                        state = PowerState::Comment(1);
                        value = Some(p.sub);
                    } else if ch == '#' {
                        at = line.len();
                        value = Some(p.sub);
                    } else if (rest.starts_with("@'") || rest.starts_with("@\""))
                        && rest[2..].trim().is_empty()
                    {
                        state = PowerState::Here(rest[1..].chars().next()?);
                        at = line.len();
                        value = Some(p.green);
                    } else if matches!(ch, '\'' | '"') {
                        state = PowerState::Quote(ch);
                        value = Some(p.green);
                    } else if ch == '$' {
                        if line[at..].starts_with('{') {
                            at += line[at..].find('}').map_or(line.len() - at, |end| end + 1);
                        } else {
                            at += line[at..]
                                .chars()
                                .take_while(|c| {
                                    c.is_alphanumeric() || matches!(c, '_' | ':' | '?' | '^')
                                })
                                .map(char::len_utf8)
                                .sum::<usize>();
                        }
                        value = Some(p.blue);
                    } else if ch.is_ascii_digit() {
                        at += line[at..]
                            .bytes()
                            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
                            .count();
                        value = Some(p.accent);
                    } else if ch.is_alphabetic() || matches!(ch, '_' | '-') {
                        at += line[at..]
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
                            .map(char::len_utf8)
                            .sum::<usize>();
                        let word = line[start..at].to_ascii_lowercase();
                        if matches!(
                            word.as_str(),
                            "begin"
                                | "break"
                                | "catch"
                                | "class"
                                | "continue"
                                | "data"
                                | "do"
                                | "dynamicparam"
                                | "else"
                                | "elseif"
                                | "end"
                                | "enum"
                                | "exit"
                                | "filter"
                                | "finally"
                                | "for"
                                | "foreach"
                                | "from"
                                | "function"
                                | "if"
                                | "in"
                                | "param"
                                | "process"
                                | "return"
                                | "switch"
                                | "throw"
                                | "trap"
                                | "try"
                                | "until"
                                | "using"
                                | "while"
                        ) {
                            value = Some(p.accent);
                        } else if word.contains('-') {
                            value = Some(p.blue);
                        }
                    } else if ch == '`' {
                        // A backtick escapes the next character, including # or a quote.
                        if let Some(next) = line[at..].chars().next() {
                            at += next.len_utf8();
                        }
                        value = Some(p.accent);
                    }
                }
            }
            if let Some(value) = value {
                push(&mut marks, offset + start..offset + at, value)?;
            }
        }
        offset += line.len();
    }
    Some(marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(text: &str, marks: &Marks) {
        let mut end = 0;
        for (range, _) in marks {
            assert!(end <= range.start && range.start < range.end && range.end <= text.len());
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
            end = range.end;
        }
    }

    fn at(text: &str, marks: &Marks, needle: &str) -> Option<HighlightStyle> {
        let start = text.find(needle).unwrap();
        marks
            .iter()
            .find(|(r, _)| r.contains(&start))
            .map(|(_, style)| *style)
    }

    fn foreground(value: u32) -> Option<HighlightStyle> {
        Some(HighlightStyle {
            color: Some(rgb(value).into()),
            ..Default::default()
        })
    }

    #[test]
    fn master_languages_and_aliases_have_real_highlights() {
        let cases = [
            ("bash", "if true; then echo \"你好\"; fi\n"),
            ("sh", "echo \"你好\"\n"),
            ("shell", "echo \"你好\"\n"),
            ("PowerShell", "$x = \"你好\" # comment\n"),
            ("ps1", "$x = 42\n"),
            ("pwsh", "$x = 42\n"),
            ("css", ".a { color: red; }\n"),
            ("diff", "@@ -1 +1 @@\n-old\n+new\n"),
            ("patch", "-old\n+new\n"),
            ("js", "const x = `你好 ${1}`;\n"),
            ("javascript", "const x = 1;\n"),
            ("jsx", "const x = <Button title=\"你好\" />;\n"),
            ("ts", "const x: string = '你好';\n"),
            ("typescript", "let x: number = 1;\n"),
            ("tsx", "const x = <Button title=\"你好\" />;\n"),
            ("json", "{\"你好\": true}\n"),
            ("jsonl", "{\"a\": 1}\n{\"b\": 2}\n"),
            ("markdown", "# 标题\n**bold**\n"),
            ("md", "# 标题\n"),
            ("rust", "let x = \"你好\";\n"),
            ("rs", "let x = 1;\n"),
        ];
        for (language, text) in cases {
            let marks = code(text, language, Theme::new(false));
            assert!(!marks.is_empty(), "{language}");
            valid(text, &marks);
        }
    }

    #[test]
    fn empty_unknown_and_plain_labels_do_not_guess_from_source() {
        for language in [
            "",
            " ",
            "not-a-language",
            "txt",
            "text",
            "plain",
            "plaintext",
        ] {
            assert!(code("#!/bin/sh\nlet x = 1;", language, Theme::new(false)).is_empty());
        }
    }

    #[test]
    fn multiline_state_and_utf8_offsets_survive_crlf() {
        let p = Theme::new(false);
        for (language, text, needle) in [
            ("rust", "/* 注释\r\n仍是注释 */\r\nlet n = 1;", "仍是注释"),
            ("js", "/* 注释\r\n仍是注释 */\r\nlet n = 1;", "仍是注释"),
            (
                "css",
                "/* 注释\r\n仍是注释 */\r\na { color: red }",
                "仍是注释",
            ),
        ] {
            let marks = code(text, language, p);
            valid(text, &marks);
            assert_eq!(at(text, &marks, needle), foreground(p.sub), "{language}");
        }
        for (language, text, needle) in [
            ("rust", "let x = r#\"第一行\n第二行\"#;", "第二行"),
            ("js", "const x = `第一行\n第二行`;", "第二行"),
            ("bash", "cat <<'EOF'\n第二行\nEOF\n", "第二行"),
        ] {
            let marks = code(text, language, p);
            valid(text, &marks);
            assert_eq!(at(text, &marks, needle), foreground(p.green), "{language}");
        }
    }

    #[test]
    fn powershell_multiline_comments_quotes_here_strings_and_escapes() {
        let p = Theme::new(false);
        let text = "<# 注释\n<# nested #> 仍是注释\n#>\n$x = @'\n这里 # 不是注释\n'@\n$y = \"跨行\n字符串\"\nWrite-Host `#escaped # 真注释\n";
        let marks = code(text, "powershell", p);
        valid(text, &marks);
        assert_eq!(at(text, &marks, "仍是注释"), foreground(p.sub));
        assert_eq!(at(text, &marks, "这里"), foreground(p.green));
        assert_eq!(at(text, &marks, "字符串"), foreground(p.green));
        assert_eq!(at(text, &marks, "$y"), foreground(p.blue));
        assert_eq!(at(text, &marks, "#escaped"), foreground(p.accent));
        assert_eq!(at(text, &marks, "# 真注释"), foreground(p.sub));
    }

    #[test]
    fn uses_current_terminal_palette_instead_of_fixed_editor_theme() {
        let mut p = Theme::new(true);
        p.text = 0x123456;
        p.green = 0x234567;
        p.sub = 0x345678;
        p.accent = 0x456789;
        p.blue = 0x56789a;
        p.red = 0x6789ab;
        let text = "let name = \"你好\"; // comment\n";
        let marks = code(text, "rust", p);
        assert_eq!(at(text, &marks, "let"), foreground(p.accent));
        assert_eq!(at(text, &marks, "你好"), foreground(p.green));
        assert_eq!(at(text, &marks, "comment"), foreground(p.sub));
        let diff = "@@ -1 +1 @@\n-old\n+new\n";
        let marks = code(diff, "patch", p);
        assert_eq!(at(diff, &marks, "-old"), foreground(p.red));
        assert_eq!(at(diff, &marks, "+new"), foreground(p.green));
    }

    #[test]
    fn budgets_fall_back_for_the_entire_block() {
        let p = Theme::new(false);
        for text in [
            "x".repeat(MAX_BYTES + 1),
            "中".repeat(MAX_LINE_BYTES / 3 + 1),
            "x\n".repeat(MAX_LINES + 1),
        ] {
            assert!(code(&text, "rust", p).is_empty());
        }
        assert!(code("let n = 1;", &"r".repeat(65), p).is_empty());
        let mut marks = (0..MAX_SPANS)
            .map(|i| (i * 2..i * 2 + 1, HighlightStyle::default()))
            .collect();
        assert!(push(&mut marks, MAX_SPANS * 2..MAX_SPANS * 2 + 1, p.blue).is_none());
    }
}
