//! Lightweight file highlighting. Only visible rows need token spans;
// layout carries block delimiters across rows, including offscreen rows.
use super::Theme;
use std::{ops::Range, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Language {
    #[default]
    Plain,
    Rust,
    Script,
    CStyle,
    Python,
    Shell,
    Config,
    Json,
    Sql,
    Markup,
    Style,
    Markdown,
    Lua,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Token {
    Keyword,
    Type,
    Name,
    Number,
    String,
    Comment,
    Property,
    Operator,
}

impl Token {
    pub(super) fn color(self, p: Theme) -> u32 {
        use Token::*;
        let (light, dark) = match self {
            Keyword => (0x8022b0, 0xc586c0),
            Type => (0x00766b, 0x4ec9b0),
            Name => (0x795e26, 0xdcdcaa),
            Number => (0x098658, 0xb5cea8),
            String => (0xa31515, 0xce9178),
            Comment => (0x16803d, 0x75a868),
            Property => (0x0451a5, 0x9cdcfe),
            Operator => (0x1538b5, 0xd7ba7d),
        };
        if p.light_surface() { light } else { dark }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct State(Option<(&'static str, Token)>);

impl Language {
    pub(super) fn for_path(path: &Path) -> Self {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        match name.as_str() {
            "dockerfile" | "makefile" | ".bashrc" | ".zshrc" | ".gitignore" | ".env" => {
                return Self::Shell;
            }
            _ if name.starts_with(".env.") => return Self::Shell,
            _ => {}
        }
        match name.rsplit_once('.').map_or("", |(_, s)| s) {
            "rs" => Self::Rust,
            "js" | "ts" | "jsx" | "tsx" | "mjs" | "cjs" | "mts" | "cts" => Self::Script,
            "c" | "cpp" | "cc" | "cxx" | "cs" | "h" | "hh" | "hpp" | "go" | "java" | "kt"
            | "kts" | "swift" | "dart" | "php" | "proto" | "scala" | "zig" => Self::CStyle,
            "py" | "pyi" | "pyw" | "rb" | "r" | "pl" => Self::Python,
            "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "env" => Self::Shell,
            "yaml" | "yml" | "toml" | "conf" | "cfg" | "ini" | "properties" => Self::Config,
            "json" | "jsonc" | "json5" | "jsonl" | "ipynb" => Self::Json,
            "sql" => Self::Sql,
            "xml" | "svg" | "html" | "htm" | "vue" | "svelte" | "xsl" => Self::Markup,
            "css" | "less" | "scss" => Self::Style,
            "md" | "mdx" | "markdown" | "mdown" | "mkd" => Self::Markdown,
            "lua" => Self::Lua,
            _ => Self::Plain,
        }
    }
    fn slash(self) -> bool {
        matches!(
            self,
            Self::Rust | Self::Script | Self::CStyle | Self::Style | Self::Json
        )
    }
    fn word(self, word: &str, tail: &str) -> Option<Token> {
        use Token::*;
        let tail = tail.trim_start();
        if matches!(
            self,
            Self::Config | Self::Markup | Self::Style | Self::Json | Self::Shell
        ) && tail.starts_with([':', '='])
        {
            return Some(Property);
        }
        if matches!(
            word,
            "true"
                | "false"
                | "null"
                | "True"
                | "False"
                | "None"
                | "nil"
                | "undefined"
                | "NULL"
                | "self"
                | "this"
                | "super"
                | "crate"
        ) {
            return Some(Keyword);
        }
        if matches!(self, Self::Json | Self::Config | Self::Markdown) {
            return None;
        }
        if self == Self::Sql
            && matches!(
                word.to_ascii_lowercase().as_str(),
                "select"
                    | "update"
                    | "insert"
                    | "delete"
                    | "into"
                    | "group"
                    | "where"
                    | "order"
                    | "by"
                    | "having"
                    | "as"
                    | "join"
                    | "on"
                    | "table"
                    | "create"
                    | "index"
                    | "drop"
                    | "distinct"
                    | "limit"
                    | "asc"
                    | "desc"
                    | "null"
                    | "set"
                    | "values"
                    | "and"
                    | "or"
                    | "from"
                    | "inner"
                    | "left"
                    | "right"
                    | "outer"
                    | "returning"
            )
        {
            return Some(Keyword);
        }
        if matches!(
            word,
            "as" | "async"
                | "await"
                | "abstract"
                | "and"
                | "break"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "case"
                | "default"
                | "def"
                | "defer"
                | "do"
                | "dyn"
                | "elif"
                | "else"
                | "end"
                | "enum"
                | "except"
                | "export"
                | "extends"
                | "extern"
                | "finally"
                | "fn"
                | "for"
                | "from"
                | "func"
                | "function"
                | "if"
                | "impl"
                | "import"
                | "in"
                | "interface"
                | "is"
                | "let"
                | "local"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "new"
                | "not"
                | "of"
                | "or"
                | "package"
                | "pass"
                | "private"
                | "protected"
                | "pub"
                | "public"
                | "raise"
                | "ref"
                | "return"
                | "static"
                | "struct"
                | "switch"
                | "throw"
                | "trait"
                | "try"
                | "type"
                | "unsafe"
                | "use"
                | "using"
                | "val"
                | "var"
                | "where"
                | "while"
                | "with"
                | "yield"
        ) {
            return Some(Keyword);
        }
        if tail.starts_with('(') || tail.starts_with("!(") {
            return Some(Name);
        }
        if word.starts_with(char::is_uppercase)
            || matches!(
                word,
                "str"
                    | "bool"
                    | "char"
                    | "int"
                    | "void"
                    | "i8"
                    | "u8"
                    | "i16"
                    | "u16"
                    | "i32"
                    | "u32"
                    | "i64"
                    | "u64"
                    | "u128"
                    | "i128"
                    | "f32"
                    | "f64"
                    | "usize"
                    | "isize"
                    | "float"
                    | "double"
                    | "long"
                    | "string"
                    | "number"
                    | "boolean"
                    | "any"
            )
        {
            return Some(Type);
        }
        None
    }

    pub(super) fn scan(
        self,
        line: &str,
        mut state: State,
        mut emit: impl FnMut(Range<usize>, Token),
    ) -> State {
        use Token::*;
        if self == Self::Plain {
            return State::default();
        }
        let mut at = 0;
        while at < line.len() {
            let start = at;
            let rest = &line[at..];
            if let Some((end, kind)) = state.0 {
                if let Some(i) = rest.find(end) {
                    at += i + end.len();
                    state.0 = None;
                } else {
                    at = line.len();
                }
                emit(start..at, kind);
                continue;
            }
            let c = rest.chars().next().unwrap();
            if (self.slash() && rest.starts_with("//"))
                || (matches!(self, Self::Config | Self::Python | Self::Shell) && c == '#')
                || (matches!(self, Self::Lua | Self::Sql) && rest.starts_with("--"))
                || (self == Self::Config && c == ';' && line[..at].trim().is_empty())
            {
                emit(start..line.len(), Comment);
                break;
            }
            let block = if self.slash() && rest.starts_with("/*") {
                Some(("/*", "*/", Comment))
            } else if matches!(self, Self::Markup | Self::Markdown) && rest.starts_with("<!--") {
                Some(("<!--", "-->", Comment))
            } else if matches!(self, Self::Python | Self::Config) && rest.starts_with("\"\"\"") {
                Some(("\"\"\"", "\"\"\"", String))
            } else if matches!(self, Self::Python | Self::Config) && rest.starts_with("'''") {
                Some(("'''", "'''", String))
            } else {
                None
            };
            if let Some((open, close, kind)) = block {
                at += open.len();
                emit(start..at, kind);
                state = State(Some((close, kind)));
                continue;
            }
            at += c.len_utf8();
            let token = match c {
                '\'' if self == Self::Rust
                    && line[at..].starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && line[at..].chars().nth(1) != Some('\'') =>
                {
                    Some(Type)
                }
                '\'' | '"' | '\u{60}' => {
                    let mut escaped = false;
                    let mut closed = false;
                    for ch in line[at..].chars() {
                        at += ch.len_utf8();
                        if !escaped && ch == c {
                            closed = true;
                            break;
                        }
                        escaped = !escaped && ch == '\\';
                    }
                    if c == '\u{60}' && !closed && self == Self::Script {
                        state = State(Some(("\u{60}", String)));
                    }
                    if line[at..].trim_start().starts_with(':') {
                        Some(Property)
                    } else {
                        Some(String)
                    }
                }
                '0'..='9' => {
                    at += line[at..]
                        .bytes()
                        .take_while(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b'x' | b'_'))
                        .count();
                    Some(Number)
                }
                '_' | '$' | '@' | 'a'..='z' | 'A'..='Z' => {
                    at += line[at..]
                        .bytes()
                        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
                        .count();
                    if self == Self::Markup && line[..start].ends_with(['<', '/']) {
                        Some(Keyword)
                    } else {
                        self.word(&line[start..at], &line[at..])
                    }
                }
                '#' if self == Self::Markdown => {
                    at = line.len();
                    Some(Keyword)
                }
                '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '=' | '!' | ':' | '#' => {
                    Some(Operator)
                }
                _ => None,
            };
            if let Some(t) = token {
                emit(start..at, t);
            }
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_quotes_do_not_turn_links_into_comments_and_state_spans_rows() {
        let lang = Language::for_path(Path::new("a.RS"));
        let mut tokens = Vec::new();
        let line = "let s = \"https://中文\"; /* x";
        let state = lang.scan(line, State::default(), |r, t| tokens.push((&line[r], t)));
        assert!(tokens.contains(&("let", Token::Keyword)));
        assert!(tokens.contains(&("\"https://中文\"", Token::String)));
        let next = "end */ fn call()";
        let mut tokens = vec![];
        let end = lang.scan(next, state, |r, t| tokens.push((&next[r], t)));
        assert_eq!(end, State::default());
        assert!(tokens.contains(&("call", Token::Name)));
    }
}
