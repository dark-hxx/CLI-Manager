//! 从终端当前屏幕识别 CLI 的选择菜单与忙闲。只读文字，识别不出时按普通输出处理。
use crate::model::Tool;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub(super) label: String,
    pub(super) note: String,
    /// 多选题里是否已勾选；单选没有。
    pub(super) checked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Menu {
    /// 菜单上方的内容，例如待批准的命令。批准前必须看得到。
    pub(super) context: String,
    pub(super) title: String,
    pub(super) choices: Vec<Choice>,
    pub(super) selected: usize,
    /// 模型面板里当前这一项可选的思考强度，左右键切换。
    pub(super) levels: Vec<String>,
    pub(super) level: usize,
}

impl Menu {
    pub(super) fn multiple(&self) -> bool {
        self.choices.iter().any(|c| c.checked.is_some())
    }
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
    /// 画面明确写着空闲。Antigravity 中断后不写记录，只有画面知道。
    pub(super) idle: bool,
    /// 正等着填写一段回答。
    pub(super) asking: bool,
    /// 底部显示的审批模式。
    pub(super) mode: Option<String>,
    /// 当前模型与思考强度，按 CLI 自己显示的写法。
    pub(super) engine: Option<Engine>,
    /// 上下文已用的百分比。
    pub(super) context: Option<u8>,
    /// 输入行、状态行是这个 CLI 才有的样子。
    pub(super) known: bool,
    /// 画面上有它的启动标题。退出后还会留着，只在第一次启动时算数。
    pub(super) signed: bool,
}

pub(super) fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("screen pattern")
}

static OPTION: LazyLock<Regex> = LazyLock::new(|| re(r"^([›❯▶➤>]\s*)?([0-9]{1,2})[.)]\s+(.+)$"));
static MARKED: LazyLock<Regex> = LazyLock::new(|| re(r"^[›❯▶➤>]\s+(.+)$"));
static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^[─━═╌▔╭╮╰╯┌┐└┘\-\s]{3,}$"));
static SETTING: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(?:select (?:model|reasoning)|advanced reasoning|all models)\b"));
static HISTORY: LazyLock<Regex> = LazyLock::new(|| re(r"^[›❯•●⏺]\s"));
/// 选项后面隔着几个空格的是它的说明。
static COLUMNS: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));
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
    LazyLock::new(|| re(r"^[›»](?:\s+(?:Ask Codex to do anything|Message Codex))?$"));

/// 例：`GPT-6.3 Astra high · Standard · Context 0% used`。模型名里可能带有 `·`。
static CODEX_ENGINE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(\S.{1,63}?)\s+(none|minimal|low|medium|high|xhigh|max|ultra|persistent)(?:\s+fast)?(?:\s+·.*)?$",
    )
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
    for &(indent, text) in rows[..first].iter().rev() {
        // 顶格的提问或回复是之前的对话，不属于这个菜单。
        if indent == 0 && HISTORY.is_match(text) {
            break;
        }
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
    // 设置类菜单上方只有启动信息，不是要批准的内容。
    if SETTING.is_match(&title) {
        return (String::new(), title);
    }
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
            let mut parts = COLUMNS.splitn(c.get(3)?.as_str().trim(), 2);
            let label = parts.next()?.to_owned();
            let note: Vec<_> = parts.chain(std::mem::take(&mut notes)).collect();
            found.push(Found {
                row,
                number: c[2].parse().ok()?,
                marked: c.get(1).is_some(),
                choice: Choice {
                    label,
                    note: note.join(" "),
                    checked: None,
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
        || below
            .any(|s| BUSY.is_match(s) || INPUT_FOOTER.is_match(s) || s.starts_with(['❯', '›', '»']))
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
    let end = &mut choices.last_mut()?.note;
    if !note.is_empty() {
        if !end.is_empty() {
            end.push(' ');
        }
        end.push_str(&note.join(" "));
    }
    Some(Menu {
        context,
        title,
        choices,
        selected,
        levels: Vec::new(),
        level: 0,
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
                checked: None,
            })
            .collect(),
        selected,
        levels: Vec::new(),
        level: 0,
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

/// 审批与提问面板占用输入行，下方写着怎么选。选项的写法与其他 CLI 相同。
fn antigravity_menu(lines: &[String]) -> Option<Menu> {
    if let Some(menu) = model_menu(lines) {
        return Some(menu);
    }
    // 思考时最底下一行也写着 `esc to cancel`，只有带方向键说明的才是选项。
    lines
        .iter()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(2)
        .find(|line| line.contains("↑/↓ Navigate"))?;
    // 提示可以改用快捷键，不是问题的一部分。
    let lines: Vec<_> = lines
        .iter()
        .filter(|line| !line.trim().starts_with("shift+tab to auto-approve"))
        .cloned()
        .collect();
    let mut menu = menu(&lines)?;
    // 斜杠命令的补全列表看起来也像菜单。
    if menu.choices.iter().any(|c| c.label.starts_with('/')) {
        return None;
    }
    for choice in &mut menu.choices {
        for (mark, on) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if let Some(label) = choice.label.strip_prefix(mark) {
                choice.checked = Some(on);
                choice.label = label.to_owned();
                break;
            }
        }
    }
    Some(menu)
}

/// `/model` 打开的面板：一列模型，下面一条强度滑杆。
fn model_menu(lines: &[String]) -> Option<Menu> {
    let start = lines.iter().rposition(|s| s.trim() == "Switch Model")?;
    let rows = &lines[start + 1..];
    let end = rows
        .iter()
        .position(|s| s.contains("Navigate") && s.contains("Select"))?;
    let rows = &rows[..end];
    let search = rows
        .iter()
        .position(|s| s.trim_start().starts_with("Search:"))?;
    let effort = rows
        .iter()
        .position(|s| s.trim_start().starts_with("Effort"));
    let list = rows.get(search + 1..effort.unwrap_or(rows.len()))?;
    let mut selected = None;
    let mut choices = Vec::new();
    for line in list {
        let text = line.trim();
        if text.is_empty() || RULE.is_match(text) {
            continue;
        }
        let label = MARKED
            .captures(text)
            .and_then(|c| c.get(1))
            .map_or(text, |m| {
                selected = Some(choices.len());
                m.as_str()
            });
        let (label, note) = match label.split_once("(current") {
            Some((label, rest)) => (label, format!("current{}", rest.trim_end_matches(')'))),
            None => (label, String::new()),
        };
        choices.push(Choice {
            label: label.trim().to_owned(),
            note,
            checked: None,
        });
    }
    let (levels, level) = effort
        .and_then(|row| {
            let knobs: Vec<_> = rows[row]
                .chars()
                .filter(|c| matches!(c, '●' | '◉' | '○'))
                .collect();
            let names: Vec<_> = rows
                .get(row + 1)?
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            let at = knobs.iter().position(|c| *c == '◉')?;
            (names.len() == knobs.len()).then_some((names, at))
        })
        .unwrap_or_default();
    Some(Menu {
        context: String::new(),
        title: "Switch Model".into(),
        choices,
        selected: selected?,
        levels,
        level,
    })
}

/// 工作途中又收到消息时，Antigravity 的按键提示换成这一句。
const HELD: &str = "Press up to edit queued messages";

/// 最底下一行：左边是当前能按的键，右边依次是审批模式、模型与强度。
/// 例：`? for shortcuts        plan · Gemini 4 Neon · high · 1 task(s) · /tasks`。
fn antigravity(lines: &[String]) -> Screen {
    let mut below = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty());
    let last = below.next().unwrap_or_default();
    // 上面紧挨着输入框的下边线，说明没有别的面板打开。
    let boxed = below.next().is_some_and(|line| RULE.is_match(line));
    let (keys, rest) = ["? for shortcuts", "esc to cancel", HELD]
        .iter()
        .find_map(|keys| Some((*keys, last.strip_prefix(keys)?)))
        .unwrap_or(("", last));
    let mut parts = rest.split(" · ").map(str::trim).peekable();
    let mode = parts.next_if(|s| matches!(*s, "accept-edits" | "auto" | "plan"));
    let model = parts.next().filter(|s| !s.is_empty());
    let effort = parts.next().filter(|s| {
        matches!(
            *s,
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
        )
    });
    // 没有按键提示时，要认得出强度才算这一行，免得把正文当成模型名。
    let known = !keys.is_empty() || effort.is_some();
    let asking = lines
        .iter()
        .rev()
        .take(12)
        .any(|line| line.trim_start().starts_with("Your answer:"));
    let menu = if asking {
        None
    } else {
        antigravity_menu(lines)
    };
    let completing = lines.iter().rev().take(16).any(|line| {
        line.trim_start()
            .strip_prefix("> ")
            .is_some_and(|s| s.starts_with('/'))
    });
    let settled = menu.is_none() && !asking;
    let ready = settled && keys == "? for shortcuts";
    Screen {
        ready,
        // 输入行里有字时，左边的按键提示会消失。
        idle: ready || (settled && boxed && known && keys.is_empty()),
        busy: settled && !completing && (keys == "esc to cancel" || keys == HELD),
        compacting: lines
            .iter()
            .rev()
            .take(14)
            .any(|line| COMPACTING.is_match(line.trim())),
        mode: (known && model.is_some()).then(|| {
            match mode {
                Some("accept-edits") => "accept edits",
                Some("auto") => "auto mode",
                Some(_) => "plan mode",
                None => "default mode",
            }
            .to_owned()
        }),
        engine: model.filter(|_| known).map(|model| Engine {
            model: model.to_owned(),
            effort: effort.map(str::to_owned),
        }),
        context: None,
        known: known && model.is_some(),
        signed: false,
        asking,
        menu,
    }
}

pub(super) fn read(tool: Tool, lines: &[String], cursor: usize) -> Screen {
    if tool == Tool::Agy {
        return antigravity(lines);
    }
    let shown: Vec<_> = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .take(16)
        .collect();
    let busy = shown
        .iter()
        .any(|s| BUSY.is_match(s) && !s.starts_with(['❯', '›', '»', '>']));
    let menu = menu(lines);
    let at = lines.get(cursor).map_or("", |line| unbox(line).1);
    let below = lines
        .get(cursor + 1..(cursor + 7).min(lines.len()))
        .unwrap_or_default();
    let footer = below.join("\n");
    let ready = menu.is_none()
        && match tool {
            Tool::Claude => CLAUDE_INPUT.is_match(at) && CLAUDE_FOOTER.is_match(&footer),
            Tool::Codex => CODEX_INPUT.is_match(at) && CODEX_FOOTER.is_match(&footer),
            _ => false,
        };
    let mode = (tool == Tool::Claude)
        .then(|| {
            shown
                .iter()
                .take(6)
                .find_map(|s| Some(MODE.captures(s)?[1].to_owned()))
        })
        .flatten();
    let engine = engine(tool, lines, below);
    let title = match tool {
        Tool::Claude => "Claude Code v",
        _ => "OpenAI Codex (v",
    };
    Screen {
        // Claude Code 的模型写在启动标题里，不算状态行。
        known: ready || mode.is_some() || (tool == Tool::Codex && engine.is_some()),
        signed: lines.iter().any(|line| line.contains(title)),
        engine,
        context: context(below),
        ready,
        idle: false,
        asking: false,
        busy: busy && menu.is_none(),
        compacting: shown.iter().any(|s| COMPACTING.is_match(s)),
        mode,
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
    fn earlier_messages_are_not_part_of_a_menu() {
        // 取自 Codex 0.177 的强度选择。
        let menu = at(
            Tool::Codex,
            "permissions: YOLO mode\n\n› 延迟10s回复我\n\n• 动画测试完成\n\n  Select Reasoning Level for GPT-6.3 Astra · 豆包API\n\n  1. Low\n  2. Medium\n› 3. High (default) (current)\n  4. Extra high\n  5. Persistent            Keep working on long-running tasks\n  6. More reasoning…       Max and Ultra consume usage limits faster\n\n  enter default · s session · esc back\n",
        )
        .menu
        .unwrap();
        assert_eq!(
            menu.title,
            "Select Reasoning Level for GPT-6.3 Astra · 豆包API"
        );
        assert_eq!((menu.context.as_str(), menu.selected), ("", 2));
        assert_eq!(menu.choices[4].label, "Persistent");
        assert_eq!(menu.choices[4].note, "Keep working on long-running tasks");
        let ladder = super::super::dial::ladder(&menu).unwrap();
        assert_eq!(
            ladder,
            [(0, "low"), (1, "medium"), (2, "high"), (3, "xhigh")]
        );
        let approval = at(
            Tool::Codex,
            "› 清理一下\n\n• 我来清理\n\n  Would you like to run the following command?\n\n  $ rm -rf build\n\n› 1. Yes, proceed\n  2. No, tell Codex what to do\n\n  Press enter to confirm or esc to cancel\n",
        )
        .menu
        .unwrap();
        // 待批准的命令仍然看得到，之前的对话不混进来。
        let all = format!("{}\n{}", approval.context, approval.title);
        assert!(all.contains("$ rm -rf build") && !all.contains("我来清理"));
        assert!(super::super::dial::ladder(&approval).is_none());
    }

    #[test]
    fn setting_menus_are_read_as_the_real_clis_draw_them() {
        // Codex 0.177.4 与 Claude Code 2.1.358 的真实画面。
        let advanced = at(
            Tool::Codex,
            "  >_ OpenAI Codex (v0.177.4)\n     /work\n\n  Advanced Reasoning\n  ⚠ Consumes usage limits faster\n\n› 1. Max    For difficult problems when quality matters more than speed · higher usage\n  2. Ultra  For demanding work using multiple agents · highest usage\n\n  enter default · s session · esc back\n",
        )
        .menu
        .unwrap();
        assert_eq!(advanced.context, "");
        assert_eq!(
            advanced.choices[1].note,
            "For demanding work using multiple agents · highest usage"
        );
        let ladder = super::super::dial::ladder(&advanced).unwrap();
        assert_eq!(ladder, [(0, "max"), (1, "ultra")]);

        let model = at(
            Tool::Claude,
            "❯ /effort low\n  ⎿  Set effort level to low\n\n▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔\n  Select model\n  Your pick is the default for new sessions. For other models, use --model.\n\n    1. Default (recommended)  Use the default model (currently Opus 5.6)\n  ❯ 2. Sonnet ✔               Sonnet 5.6 · Most efficient for simpler tasks\n    3. Haiku                  Haiku 5.5 · Fastest for quick answers · $0.10/$0.50 per Mtok ($0.50/$2.50 for prompts\n                              over 100k)\n\n  ○ Low effort ←/→ to adjust\n\n  ↑/↓ to navigate · s to use this session only · enter to save · esc to cancel\n",
        )
        .menu
        .unwrap();
        assert!(model.title.starts_with("Select model Your pick") && model.context.is_empty());
        assert_eq!((model.choices.len(), model.selected), (3, 1));
        assert_eq!(model.choices[0].label, "Default (recommended)");
        assert!(model.choices[2].note.ends_with("for prompts over 100k)"));

        // 长清单滚动后只剩一截，编号也不全：不当成菜单，免得选错。
        let scrolled = "  Select Model and Effort\n\n↑\n  8. GPT-6-Luna               Fast\n  9. GPT-5.6-Sol              Legacy\n      GPT-5.6-Terra           Legacy\n›     GPT-5.5                 Legacy\n\n  enter select · esc back\n";
        assert!(at(Tool::Codex, scrolled).menu.is_none());
    }

    #[test]
    fn the_highest_codex_levels_change_how_its_footer_looks() {
        // Codex 0.177.4 换到 Max、Ultra、Persistent 后的真实画面，光标在输入行。
        let input = |mark: &str, footer: &str| {
            let rows = format!(
                "• Model changed\n────────\n{mark} Ask Codex to do anything\n────────\n{footer}\n  ← for agents · ? for shortcuts\n"
            );
            read(Tool::Codex, &lines(&rows), 2)
        };
        let effort = |screen: &Screen| screen.engine.as_ref().and_then(|e| e.effort.clone());
        // 动画盖住模型那一行，输入行还在。
        let playing = input("›", "              M            A            X");
        assert!(playing.ready && playing.engine.is_none());
        // Ultra 的输入行换了一个符号。
        let ultra = input("»", "  GPT-6.3-Astra ultra · /work");
        assert!(ultra.ready && ultra.menu.is_none());
        assert_eq!(effort(&ultra).as_deref(), Some("ultra"));
        let long = input("›", "  GPT-6.3-Astra persistent · /work");
        assert_eq!(effort(&long).as_deref(), Some("persistent"));
        // 回复里的编号清单在 Ultra 下也不是菜单。
        let list =
            "› 1. 一\n  2. 二\n\n» Ask Codex to do anything\n\n  GPT-6.3-Astra ultra · /work\n";
        assert!(at(Tool::Codex, list).menu.is_none());
    }

    #[test]
    fn only_what_the_cli_itself_draws_proves_who_is_running() {
        let idle = "────────\n› Ask Codex to do anything\n────────\n  GPT-6.3-Astra high · /work\n  ← for agents · ? for shortcuts\n";
        let codex = read(Tool::Codex, &lines(idle), 1);
        assert!(codex.known && !codex.signed);
        // 退出后标题还留在上面，下面已经是别的程序。
        let left = "  >_ OpenAI Codex (v0.177.4)\n\nPS D:\\work> gemini\n\n> Type your message or @path/to/file\n  ~/work   no sandbox   gemini-4-pro\n";
        let gemini = read(Tool::Codex, &lines(left), 4);
        assert!(!gemini.known && gemini.signed);
        let title = " ▐▛███▜▌   Claude Code v2.1.358\n▝▜█████▛▘  Opus 5.6 · API Usage Billing\n\nPS D:\\work> ";
        let claude = read(Tool::Claude, &lines(title), 3);
        assert!(!claude.known && claude.signed && claude.engine.is_some());
        let mode = "❯ 写到一半\n────────\n  ⏵⏵ auto mode on (shift+tab to cycle)\n";
        assert!(read(Tool::Claude, &lines(mode), 0).known);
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

    // 以下画面取自 agy 1.6.4 的真实终端，96 列。
    const RULE_LINE: &str = "────────────────────────────────────────";

    fn agy(text: &str) -> Screen {
        read(Tool::Agy, &lines(&text.replace("{rule}", RULE_LINE)), 0)
    }

    #[test]
    fn antigravity_says_idle_or_busy_on_its_last_line() {
        let idle = agy(
            "{rule}\n>\n{rule}\n? for shortcuts                                   Gemini 4 Neon · high\n",
        );
        assert!(idle.ready && idle.idle && !idle.busy);
        assert_eq!(idle.mode.as_deref(), Some("default mode"));
        let engine = idle.engine.unwrap();
        assert_eq!(
            (engine.model.as_str(), engine.effort.as_deref()),
            ("Gemini 4 Neon", Some("high"))
        );
        // 窄终端里左右两段会贴在一起；后面还可能跟着后台任务数。
        let plan = agy(
            "> Plan mode: research & plan only (shift+tab to cycle)\n{rule}\n? for shortcutsplan · Gemini 3.1 Pro · low · 1 task(s) · /tasks\n",
        );
        assert!(plan.ready);
        assert_eq!(plan.mode.as_deref(), Some("plan mode"));
        assert_eq!(plan.engine.unwrap().model, "Gemini 3.1 Pro");
        let busy = agy(
            "> 改端口\n\n● Explored 1 file (config.rs)\n⢿ 0/3 steps · Reading file...\n  ⎿  ● 看配置\n     ○ 跑测试\n{rule}\n>\n{rule}\nesc to cancel                     Gemini 4 Neon · high\n",
        );
        assert!(busy.busy && !busy.ready && !busy.idle && busy.menu.is_none());
        let thinking = agy(
            "      Gemini 4 Neon (High)\n      /w/demo\n{rule}\n> 慢\n⣾ Generating...\n{rule}\n>\n{rule}\nesc to cancel                     Gemini 4 Neon · high\n",
        );
        assert!(thinking.busy && thinking.menu.is_none());
        // 工作途中又收到一句：提示换了，仍在工作，模型也没变。
        let held = agy(
            "> 慢\n⣾ Generating...\n{rule}\n>\n{rule}\nPress up to edit queued messages      Gemini 4 Neon · high\n",
        );
        assert!(held.busy && !held.idle && !held.ready);
        assert_eq!(held.engine.unwrap().model, "Gemini 4 Neon");
        // 输入行里有字时左边没有提示，也是空闲。
        let typing = agy("{rule}\n> 把端口\n{rule}\n                       Gemini 4 Neon · high\n");
        assert!(!typing.busy && !typing.ready && typing.idle && typing.engine.is_some());
        let text = agy("普通输出 · 第二段\n");
        assert!(text.engine.is_none() && text.mode.is_none());
    }

    #[test]
    fn antigravity_approvals_show_what_will_happen() {
        let edit = agy(
            "● Edited 1 file (config.rs)\n\nPending edit\n{rule}\n\n/w/src/config.rs  +2 -1\n  1  -  pub host: String,\n  1  +  pub host: String,\n\n  shift+tab to auto-approve file edits\nAccept this file edit?\n> 1. Yes, accept this change\n  2. No, reject this change\n\n  ↑/↓ Navigate · f full diff\nesc to cancel       Gemini 4 Neon · high · ⚑ 1 needs you · alt+[ agents\n",
        );
        assert!(!edit.busy && !edit.ready);
        let menu = edit.menu.unwrap();
        assert_eq!(menu.title, "Accept this file edit?");
        assert!(menu.context.starts_with("/w/src/config.rs  +2 -1"));
        assert_eq!((menu.choices.len(), menu.selected), (2, 0));
        assert!(!menu.multiple());
        let command = agy(
            "Command\n{rule}\n\nRequesting permission for:\n   cargo test; echo ok\n\nRun this command?\n> 1. Yes, run command\n  2. Yes, and always allow in this conversation for commands that start with 'cargo'\n  3. No, cancel\n\n  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command\nesc to cancel       Gemini 4 Neon · high\n",
        )
        .menu
        .unwrap();
        assert_eq!(command.title, "Run this command?");
        assert!(command.context.ends_with("cargo test; echo ok"));
        let trust = agy(
            "Accessing workspace:\n\n/w/demo\n\nDo you trust the contents of this project?\n\nAntigravity CLI requires permission to read, edit, and execute files here.\n\n> Yes, I trust this folder\n  No, exit\n\n  ↑/↓ Navigate · enter Confirm\n                 Gemini 4 Neon · high\n",
        )
        .menu
        .unwrap();
        assert_eq!(trust.choices[1].label, "No, exit");
    }

    #[test]
    fn antigravity_questions_can_take_several_or_written_answers() {
        let many = agy(
            "? 要哪些功能？\n\nQuestion\n{rule}\n\nQuestion 1/1: 要哪些功能？\n\n> 1. [ ] 缓存\n  2. [x] 日志\n  3. Write-in...\n\n  ↑/↓ Navigate · space Toggle · enter Submit · esc Skip\nesc to cancel       Gemini 4 Neon · high\n",
        )
        .menu
        .unwrap();
        assert!(many.multiple());
        let checks: Vec<_> = many.choices.iter().map(|c| c.checked).collect();
        assert_eq!(checks, [Some(false), Some(true), None]);
        assert_eq!(many.choices[1].label, "日志");
        let write = agy(
            "Question 1/1: 用哪个？\n\n  1. SQLite\n  2. Postgres\n> 3. Write-in...\n\n  Your answer:\n\n\n\n\n  enter Submit · esc Back\nesc to cancel       Gemini 4 Neon · high\n",
        );
        assert!(write.asking && write.menu.is_none() && !write.busy);
    }

    #[test]
    fn antigravity_lists_that_are_not_questions_are_left_alone() {
        for text in [
            "{rule}\n> /c\n{rule}\n> /changelog              Show release notes\n  /clear                  Clear conversation\n\n  ↑/↓ Navigate · enter Select · tab Complete\nesc to cancel       Gemini 4 Neon · high\n",
            "Choose your color scheme:\n\n  > terminal\n    light\n    dark\n\n    [Next]\n\n  ↑/↓ Navigate · enter Confirm\n          Gemini 4 Neon · high\n",
            "  > [ ] Yes, I agree to help improve Antigravity CLI by allowing\n      Google to collect and use my Interactions data\n\n    [Previous]      [Done]\n\n\n  ↑/↓ Navigate · enter Toggle\n          Gemini 4 Neon · high\n",
        ] {
            let screen = agy(text);
            assert_eq!(screen.menu, None, "{text}");
            assert!(!screen.busy && !screen.idle, "{text}");
        }
    }

    #[test]
    fn antigravity_model_panel_lists_models_and_efforts() {
        let menu = agy(
            "Switch Model\n\n  Search:\n          ────────────────────\n\n> Gemini 4 Neon     (current · 512K)\n  Gemini 4 Carbon\n  Gemini 3.1 Pro\n\n  Effort  ◂      ●━━━━━━━━━━●━━━━━━━━━━◉──────────○      ▸\n                low      medium      high       xhigh\n            Deeper reasoning for complex problems — slower but stronger\n\nKeyboard: ↑/↓ Navigate  ←/→ Effort  enter Select  esc Go Back\n\n            Gemini 4 Neon · high\n",
        )
        .menu
        .unwrap();
        let labels: Vec<_> = menu.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Gemini 4 Neon", "Gemini 4 Carbon", "Gemini 3.1 Pro"]
        );
        assert_eq!(menu.choices[0].note, "current · 512K");
        assert_eq!(menu.levels, ["low", "medium", "high", "xhigh"]);
        assert_eq!((menu.selected, menu.level), (0, 2));
    }
}
