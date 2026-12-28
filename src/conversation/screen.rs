//! 从终端当前屏幕识别 CLI 的选择菜单与忙闲。只读文字，识别不出时按普通输出处理。
use crate::model::Tool;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub(super) label: String,
    pub(super) note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Menu {
    /// 菜单上方的内容，例如待批准的命令。批准前必须看得到。
    pub(super) context: String,
    pub(super) title: String,
    pub(super) choices: Vec<Choice>,
    pub(super) selected: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Engine {
    pub(super) model: String,
    pub(super) effort: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Screen {
    pub(super) menu: Option<Menu>,
    pub(super) busy: bool,
    pub(super) compacting: bool,
    /// 空的输入行，下方是该 CLI 自己的提示。
    pub(super) ready: bool,
    /// Claude Code 底部显示的审批模式。
    pub(super) mode: Option<String>,
    /// 当前模型与思考强度，按 CLI 自己显示的写法。
    pub(super) engine: Option<Engine>,
    /// 上下文已用的百分比。
    pub(super) context: Option<u8>,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("screen pattern")
}

static OPTION: LazyLock<Regex> = LazyLock::new(|| re(r"^([›❯▶➤>]\s*)?([0-9]{1,2})[.)]\s+(.+)$"));
static MARKED: LazyLock<Regex> = LazyLock::new(|| re(r"^[›❯▶➤>]\s+(.+)$"));
static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^[─━═╌╭╮╰╯┌┐└┘\-\s]{3,}$"));
static HINT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)↑\s*/?\s*↓|enter\s+(?:to\s+)?(?:confirm|select|continue)|esc\s+to\s+cancel")
});
/// 例：`✻ Thinking… (12s · esc to interrupt)`、`• Working (3s • esc to interrupt)`。
static BUSY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\besc to interrupt\b"));
static COMPACTING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:[*✢✳✶✻✽·•⠁-⣿]\s*)?(?:auto-)?compacting\s+(?:conversation|context)\s*(?:…|\.{3}|\()",
    )
});
static MODE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^[⏵⏸]+\s*((?:manual mode|accept edits|plan mode|auto mode|bypass permissions) on)\b")
});
/// 输入行下方才有的提示。选择菜单会占用输入行，不会和它们同时出现。
static INPUT_FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\? for shortcuts|shift\+tab to cycle|\bfor agents\b|\bcontext left\b")
});
static CLAUDE_FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\? for shortcuts|esc to interrupt|shift\+tab to cycle|\bfor agents\b")
});
static CLAUDE_INPUT: LazyLock<Regex> = LazyLock::new(|| re(r#"^❯(?:\s+Try "[^"]*"?)?$"#));
static CODEX_FOOTER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bfor shortcuts\b|\bfor agents\b|\bcontext left\b"));
static CODEX_INPUT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^›(?:\s+(?:Ask Codex to do anything|Message Codex))?$"));

/// 例：`GPT-6.3 Astra high · Standard · Context 0% used`。模型名里可能带有 `·`。
static CODEX_ENGINE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^(\S.{1,63}?)\s+(none|minimal|low|medium|high|xhigh|max|ultra)(?:\s+fast)?(?:\s+·.*)?$")
});
/// 例：`▝▜█████▛▘  Opus 5.6 with high effort · Claude Max`，只在启动画面出现。
static CLAUDE_ENGINE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^[▐▛█▜▌▝▘\s]*((?:Opus|Sonnet|Haiku|Fable) \d[\d.]*)(?: \([^)]*\))?(?: with (\w+) effort)?(?: · .*)?$",
    )
});
static CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bcontext (\d{1,3})% (used|left)|\b(\d{1,3})% context (left|used)"));

const EDGE: [char; 5] = ['│', '┃', '|', ' ', '\u{a0}'];

/// 去掉两侧的边框，保留左边的缩进数。
fn unbox(line: &str) -> (usize, &str) {
    let inner = line.trim_end_matches(EDGE);
    let text = inner.trim_start_matches(EDGE);
    let indent = inner[..inner.len() - text.len()].chars().count();
    (indent, text)
}

/// 菜单上方的标题与内容，到分隔线或够长为止。
fn heading(rows: &[(usize, &str)], first: usize) -> (String, String) {
    let mut above: Vec<&str> = Vec::new();
    for &(_, text) in rows[..first].iter().rev() {
        if RULE.is_match(text) || above.len() >= 18 {
            if above.iter().any(|s| !s.is_empty()) {
                break;
            }
            continue;
        }
        above.push(text);
    }
    above.reverse();
    let end = above
        .iter()
        .rposition(|s| !s.is_empty())
        .map_or(0, |i| i + 1);
    let start = above[..end]
        .iter()
        .rposition(|s| s.is_empty())
        .map_or(0, |i| i + 1)
        .max(end.saturating_sub(3));
    let title = above[start..end].join(" ");
    let context = above[..start].join("\n").trim().to_owned();
    (context, title)
}

fn menu(lines: &[String]) -> Option<Menu> {
    let rows: Vec<_> = lines.iter().map(|line| unbox(line)).collect();
    let end = rows.iter().rposition(|(_, s)| !s.is_empty())? + 1;
    let floor = end.saturating_sub(48);
    let Some(last) = (floor..end).rev().find(|&i| OPTION.is_match(rows[i].1)) else {
        return plain_menu(&rows, end);
    };
    struct Found {
        row: usize,
        number: usize,
        marked: bool,
        choice: Choice,
    }
    let mut found: Vec<Found> = Vec::new();
    let mut notes: Vec<&str> = Vec::new();
    for row in (floor..=last).rev() {
        let (_, text) = rows[row];
        if let Some(c) = OPTION.captures(text) {
            notes.reverse();
            found.push(Found {
                row,
                number: c[2].parse().ok()?,
                marked: c.get(1).is_some(),
                choice: Choice {
                    label: c[3].trim().to_owned(),
                    note: std::mem::take(&mut notes).join(" "),
                },
            });
            if &c[2] == "1" {
                break;
            }
        } else if !text.is_empty() && !RULE.is_match(text) {
            notes.push(text);
            if notes.len() > 3 {
                return None;
            }
        }
    }
    found.reverse();
    let mut below = rows[last + 1..end]
        .iter()
        .map(|(_, s)| *s)
        .filter(|s| !s.is_empty() && !RULE.is_match(s));
    // 真正的菜单会占用输入行；下面还有输入行或计时，说明上面只是正文里的编号。
    if found.len() < 2
        || found.iter().enumerate().any(|(i, f)| f.number != i + 1)
        || found.iter().filter(|f| f.marked).count() != 1
        || below.clone().count() > 8
        || below.any(|s| BUSY.is_match(s) || INPUT_FOOTER.is_match(s) || s.starts_with(['❯', '›']))
    {
        return None;
    }
    // 最后一项下面缩进更深的是它的说明。
    let indent = rows[last].0;
    let note: Vec<_> = rows[last + 1..end]
        .iter()
        .take_while(|(i, s)| *i > indent + 1 && !s.is_empty() && !HINT.is_match(s))
        .map(|(_, s)| *s)
        .collect();
    let (context, title) = heading(&rows, found[0].row);
    let selected = found.iter().position(|f| f.marked)?;
    let mut choices: Vec<_> = found.into_iter().map(|f| f.choice).collect();
    choices.last_mut()?.note = note.join(" ");
    Some(Menu {
        context,
        title,
        choices,
        selected,
    })
}

/// 没有编号的菜单（例如是否信任目录）：下方有操作提示，上方一段连续选项。
fn plain_menu(rows: &[(usize, &str)], end: usize) -> Option<Menu> {
    let hint = (end.saturating_sub(8)..end)
        .rev()
        .find(|&i| HINT.is_match(rows[i].1))?;
    let mut last = hint.checked_sub(1)?;
    while rows[last].1.is_empty() {
        last = last.checked_sub(1)?;
        if hint - last > 2 {
            return None;
        }
    }
    let mut first = last;
    while first > 0 && !rows[first - 1].1.is_empty() && last - first < 9 {
        first -= 1;
    }
    let block = &rows[first..=last];
    let marked: Vec<_> = block
        .iter()
        .enumerate()
        .filter(|(_, (_, s))| MARKED.is_match(s))
        .map(|(i, _)| i)
        .collect();
    let [selected] = marked[..] else {
        return None;
    };
    if !(2..=9).contains(&block.len()) || block.iter().any(|(_, s)| s.chars().count() > 120) {
        return None;
    }
    let (context, title) = heading(rows, first);
    Some(Menu {
        context,
        title,
        choices: block
            .iter()
            .map(|(_, s)| Choice {
                label: MARKED
                    .captures(s)
                    .map_or(*s, |c| c.get(1).map_or(*s, |m| m.as_str()))
                    .to_owned(),
                note: String::new(),
            })
            .collect(),
        selected,
    })
}

fn engine(tool: Tool, lines: &[String], footer: &[String]) -> Option<Engine> {
    let (rows, pattern) = match tool {
        Tool::Codex => (footer, &CODEX_ENGINE),
        Tool::Claude => (lines, &CLAUDE_ENGINE),
        _ => return None,
    };
    let found = rows
        .iter()
        .find_map(|line| pattern.captures(unbox(line).1))?;
    Some(Engine {
        model: found[1].trim().to_owned(),
        effort: found.get(2).map(|m| m.as_str().to_owned()),
    })
}

fn context(footer: &[String]) -> Option<u8> {
    let found = footer.iter().find_map(|line| CONTEXT.captures(line))?;
    let (value, kind) = match found.get(1) {
        Some(value) => (value, &found[2]),
        None => (found.get(3)?, &found[4]),
    };
    let value = value.as_str().parse::<u8>().ok()?.min(100);
    Some(if kind.eq_ignore_ascii_case("left") {
        100 - value
    } else {
        value
    })
}

pub(super) fn read(tool: Tool, lines: &[String], cursor: usize) -> Screen {
    let shown: Vec<_> = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .take(16)
        .collect();
    let busy = shown
        .iter()
        .any(|s| BUSY.is_match(s) && !s.starts_with(['❯', '›', '>']));
    let menu = menu(lines);
    let at = lines.get(cursor).map_or("", |line| unbox(line).1);
    let below = lines
        .get(cursor + 1..(cursor + 7).min(lines.len()))
        .unwrap_or_default();
    let footer = below.join("\n");
    Screen {
        engine: engine(tool, lines, below),
        context: context(below),
        ready: menu.is_none()
            && match tool {
                Tool::Claude => CLAUDE_INPUT.is_match(at) && CLAUDE_FOOTER.is_match(&footer),
                Tool::Codex => CODEX_INPUT.is_match(at) && CODEX_FOOTER.is_match(&footer),
                _ => false,
            },
        busy: busy && menu.is_none(),
        compacting: shown.iter().any(|s| COMPACTING.is_match(s)),
        mode: (tool == Tool::Claude)
            .then(|| {
                shown
                    .iter()
                    .take(6)
                    .find_map(|s| Some(MODE.captures(s)?[1].to_owned()))
            })
            .flatten(),
        menu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    fn at(tool: Tool, text: &str) -> Screen {
        let lines = lines(text);
        let cursor = lines
            .iter()
            .rposition(|s| s.trim_start().starts_with(['❯', '›']))
            .unwrap_or(0);
        read(tool, &lines, cursor)
    }

    #[test]
    fn approval_shows_the_command_that_will_run() {
        let screen = at(
            Tool::Claude,
            "● 准备清理\n\
             ╭──────────────────────────────────────╮\n\
             │ Bash command                         │\n\
             │                                      │\n\
             │   rm -rf build                       │\n\
             │   Remove the build directory         │\n\
             │                                      │\n\
             │ Do you want to proceed?              │\n\
             │ ❯ 1. Yes                             │\n\
             │   2. Yes, and don't ask again        │\n\
             │   3. No, and tell Claude what to do  │\n\
             ╰──────────────────────────────────────╯\n",
        );
        let menu = screen.menu.unwrap();
        assert_eq!(menu.title, "Do you want to proceed?");
        assert_eq!(
            menu.context,
            "Bash command\n\nrm -rf build\nRemove the build directory"
        );
        assert_eq!(menu.choices.len(), 3);
        assert_eq!((menu.selected, menu.choices[0].label.as_str()), (0, "Yes"));
        assert!(!screen.ready && !screen.busy);
    }

    #[test]
    fn questions_keep_the_note_under_each_choice() {
        let menu = at(
            Tool::Claude,
            "────────────────────────\n\
             \x20☐ 数据库\n\
             \n\
             用哪一种？\n\
             \n\
             \x20 1. SQLite\n\
             \x20    单文件，够用\n\
             ❯ 2. Postgres\n\
             \x20    要另外部署，\n\
             \x20    但并发更好\n\
             \x20 3. Type something.\n\
             ────────────────────────\n\
             \x20 4. Chat about this\n\
             \n\
             Enter to select · ↑/↓ to navigate · Esc to cancel\n",
        )
        .menu
        .unwrap();
        assert_eq!(menu.title, "用哪一种？");
        assert_eq!(menu.selected, 1);
        let notes: Vec<_> = menu.choices.iter().map(|c| c.note.as_str()).collect();
        assert_eq!(notes, ["单文件，够用", "要另外部署， 但并发更好", "", ""]);
    }

    #[test]
    fn numbered_text_above_the_input_line_is_not_a_menu() {
        for text in [
            "> 1. 先改端口\n  2. 再跑测试\n\n● 好的\n\n────────\n❯ \n────────\n  ? for shortcuts\n",
            "❯ 1. 先改端口\n  2. 再跑测试\n\n✻ Thinking… (3s · esc to interrupt)\n",
            "1. 一\n2. 二\n",
            // 还没提交的编号清单停在输入行里。
            "────────\n❯ 1. 先改端口\n  2. 再跑测试\n────────\n  ⏵⏵ accept edits on (shift+tab to cycle)\n",
        ] {
            assert_eq!(at(Tool::Claude, text).menu, None, "{text}");
        }
    }

    #[test]
    fn trust_prompt_without_numbers_is_a_menu() {
        let menu = at(
            Tool::Codex,
            "Do you trust this folder?\n\n› Yes, continue\n  No, quit\n\n  Press enter to continue · ↑/↓\n",
        )
        .menu
        .unwrap();
        assert_eq!(menu.title, "Do you trust this folder?");
        assert_eq!(menu.choices[1].label, "No, quit");
    }

    #[test]
    fn the_model_line_is_read_as_each_cli_writes_it() {
        let engine = |tool, text: &str| {
            let screen = at(tool, text);
            let engine = screen.engine.map(|e| (e.model, e.effort));
            (engine, screen.context)
        };
        let some =
            |model: &str, effort: Option<&str>| Some((model.to_owned(), effort.map(str::to_owned)));
        // 取自 Codex 0.177.3；自定义的模型名里带有分隔点。
        let codex = "› Ask Codex to do anything\n\n  GPT-6.3 Astra · 豆包API high · Standard · Context 12% used · 876K window\n  ← for agents · ? for shortcuts\n";
        assert_eq!(
            engine(Tool::Codex, codex),
            (some("GPT-6.3 Astra · 豆包API", Some("high")), Some(12))
        );
        assert_eq!(
            engine(
                Tool::Codex,
                "› \n\n  gpt-6-luna medium fast · 71% context left\n"
            ),
            (some("gpt-6-luna", Some("medium")), Some(29))
        );
        // 正文里提到强度不算，只看输入行下方。
        assert_eq!(
            engine(
                Tool::Codex,
                "• set effort to high\n\n› \n\n  ? for shortcuts\n"
            ),
            (None, None)
        );
        let claude = " ▐▛███▜▌   Claude Code v2.1.358\n▝▜█████▛▘  Opus 5.6 with high effort · Claude Max\n  ▘▘ ▝▝    ~/demo\n\n────────\n❯ \n────────\n  ? for shortcuts\n";
        assert_eq!(
            engine(Tool::Claude, claude),
            (some("Opus 5.6", Some("high")), None)
        );
    }

    #[test]
    fn idle_and_busy_inputs_are_told_apart() {
        let idle = at(
            Tool::Claude,
            "────────\n❯ Try \"fix lint errors\"\n────────\n  ⏵⏵ accept edits on (shift+tab to cycle)\n",
        );
        assert!(idle.ready && !idle.busy);
        assert_eq!(idle.mode.as_deref(), Some("accept edits on"));
        let busy = at(
            Tool::Claude,
            "✻ Compacting conversation… (12s · esc to interrupt)\n\n────────\n❯ \n────────\n  ? for shortcuts\n",
        );
        assert!(busy.busy && busy.compacting);
        let codex = at(
            Tool::Codex,
            "• Working (3s • esc to interrupt)\n\n› Ask Codex to do anything\n\n  ? for shortcuts\n",
        );
        assert!(codex.busy && codex.ready);
        // Shell 提示符也常用 ❯，没有 CLI 自己的提示就不算。
        assert!(!at(Tool::Claude, "~/work on main\n❯ \n").ready);
    }
}
