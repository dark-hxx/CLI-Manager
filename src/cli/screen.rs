//! 从终端当前屏幕识别 CLI 的选择菜单与忙闲。只读文字，识别不出时按普通输出处理。
use regex::Regex;
use std::sync::LazyLock;

/// 选中这一项后终端如何进入手动填写状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteIn {
    /// 光标移到该项后即可直接输入（如 Claude Code 的 `Type something.`）。
    Inline,
    /// 光标移到该项后按回车打开输入框（如 Antigravity 的 `Write-in...`、Codex 的 `None of the above`）。
    Enter,
}

/// 从手动填写状态回到选项列表或取消的方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Back {
    /// 按 Esc 返回选项列表。
    Escape,
    /// 光标停在行内输入项上，按方向键（true = 上，false = 下）离开该项回到选项列表。
    Move(bool),
    /// 没有可返回的选项列表，按 Esc 取消提问。
    Cancel,
}

/// 终端正停在手动填写回答的界面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asking {
    pub(crate) context: String,
    pub(crate) title: String,
    pub(crate) back: Back,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) label: String,
    pub(crate) note: String,
    /// 多选题里是否已勾选；单选没有。
    pub(crate) checked: Option<bool>,
    /// 选中这一项后会进入手动填写，而不是直接结束提问。
    pub(crate) write_in: Option<WriteIn>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    /// 菜单上方的内容，例如待批准的命令。批准前必须看得到。
    pub(crate) context: String,
    pub(crate) title: String,
    pub(crate) choices: Vec<Choice>,
    pub(crate) selected: usize,
    /// 模型面板里当前这一项可选的思考强度，左右键切换。
    pub(crate) levels: Vec<String>,
    pub(crate) level: usize,
}

impl Menu {
    pub(crate) fn multiple(&self) -> bool {
        self.choices.iter().any(|c| c.checked.is_some())
    }
}

/// 终端正停在按确认键继续（或按 Esc 取消）的提示界面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Confirm {
    /// 提示标题（通常是第一段）。
    pub(crate) title: String,
    /// 标题下方的详细说明正文（保留分段）。
    pub(crate) detail: String,
    /// 终端底部原始按键提示。
    pub(crate) hint: String,
    /// 提示中是否包含可按 Esc 取消/返回/跳过。
    pub(crate) cancelable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Engine {
    pub(crate) model: String,
    pub(crate) effort: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Screen {
    pub(crate) menu: Option<Menu>,
    pub(crate) confirm: Option<Confirm>,
    pub(crate) busy: bool,
    pub(crate) compacting: bool,
    /// 空的输入行，下方是该 CLI 自己的提示。
    pub(crate) ready: bool,
    /// 画面明确写着空闲。Antigravity 中断后不写记录，只有画面知道。
    pub(crate) idle: bool,
    /// 正等着填写一段回答。
    pub(crate) asking: Option<Asking>,
    /// 底部显示的审批模式。
    pub(crate) mode: Option<String>,
    /// 当前模型与思考强度，按 CLI 自己显示的写法。
    pub(crate) engine: Option<Engine>,
    /// 上下文已用的百分比。
    pub(crate) context: Option<u8>,
    /// 输入行、状态行是这个 CLI 才有的样子。
    pub(crate) known: bool,
    /// 画面上有它的启动标题。退出后还会留着，只在第一次启动时算数。
    pub(crate) signed: bool,
}

impl Screen {
    pub(crate) fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    pub(crate) fn is_confirming(&self) -> bool {
        self.confirm.is_some()
    }

    /// 终端正停在需要用户交互确认、选择或输入的界面。
    pub(crate) fn waiting_user(&self) -> bool {
        self.menu.is_some() || self.confirm.is_some() || self.asking.is_some()
    }
}

pub(crate) fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("screen pattern")
}

pub(super) static OPTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"^([›❯▶➤>]\s*)?([0-9]{1,2})[.)]\s+(.+)$"));
pub(super) static MARKED: LazyLock<Regex> = LazyLock::new(|| re(r"^[›❯▶➤>]\s+(.+)$"));
pub(super) static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^[─━═╌▔╭╮╰╯┌┐└┘\-\s]{3,}$"));
static SETTING: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(?:select (?:model|reasoning)|advanced reasoning|all models)\b"));
static HISTORY: LazyLock<Regex> = LazyLock::new(|| re(r"^[›❯•●⏺]\s"));
/// 选项后面隔着几个空格的是它的说明。
static COLUMNS: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));
pub(super) static HINT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)↑\s*/?\s*↓|enter\s+(?:to\s+)?(?:confirm|select|continue|submit)|esc\s+to\s+(?:cancel|back|go\s+back|return|skip)",
    )
});
/// 例：`✻ Thinking… (12s · esc to interrupt)`、`• Working (3s • esc to interrupt)`。
/// 前后要有它的分隔符：正文里提到这句话不算。
static BUSY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(?:^|[(·•|]\s*)esc to interrupt\s*(?:[)·•|]|$)"));
pub(super) static COMPACTING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:[*✢✳✶✻✽·•⠁-⣿]\s*)?(?:auto-)?compacting\s+(?:conversation|context)\s*(?:…|\.{3}|\()",
    )
});
/// 输入行下方才有的提示。选择菜单会占用输入行，不会和它们同时出现。
pub(super) static INPUT_FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\? for shortcuts|shift\+tab to cycle|\bfor agents\b|\bcontext left\b")
});
static CONFIRM_ENTER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|(?:[·•|/]|\s{2,}|\bor|\band)\s+)(?:press\s+)?(?:(?:enter|return)\s+(?:to\s+)?(?:continue|confirm|proceed|accept|acknowledge|dismiss|retry|close)|any\s+key\s+to\s+continue)(?:\s*(?:…|\.{3}))?(?:\s*$|\s*(?:[·•|/]|\s{2,}|\bor\b|\band\b))",
    )
});
static CONFIRM_CANCEL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|(?:[·•|/]|\s{2,}|\bor|\band)\s+)(?:press\s+)?esc(?:ape)?\s+(?:to\s+)?(?:cancel|back|go\s+back|return|skip|reject|dismiss|close|quit|exit)\b",
    )
});
static CONFIRM_EXCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)↑|↓|←|→|\bnavigate\b|\btoggle\b|\bselect\b|\bcomplete\b|\bsubmit\b|\bsave\b|\bshortcuts\b|\bshift\+tab\b|\bfor agents\b|\bcontext left\b",
    )
});

/// 正在运行的提示行；带有回车提交/选择说明的问答页脚（如 `enter to submit answer | esc to interrupt`）不算忙。
pub(super) fn is_busy(line: &str) -> bool {
    BUSY.is_match(line) && !HINT.is_match(line) && !line.starts_with(['❯', '›', '»', '>'])
}

fn checkbox(label: &str) -> (String, Option<bool>) {
    for (mark, on) in [
        ("[ ] ", false),
        ("[x] ", true),
        ("[X] ", true),
        ("☐ ", false),
        ("☑ ", true),
    ] {
        if let Some(rest) = label.strip_prefix(mark) {
            return (rest.to_owned(), Some(on));
        }
    }
    (label.to_owned(), None)
}

static CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bcontext (\d{1,3})% (used|left)|\b(\d{1,3})% context (left|used)"));

const EDGE: [char; 5] = ['│', '┃', '|', ' ', '\u{a0}'];

/// 去掉两侧的边框，保留左边的缩进数。
pub(super) fn unbox(line: &str) -> (usize, &str) {
    let inner = line.trim_end_matches(EDGE);
    let text = inner.trim_start_matches(EDGE);
    let indent = inner[..inner.len() - text.len()].chars().count();
    (indent, text)
}

/// 在 `anchor` 之前紧挨着的一组完整编号选项（`1..=k`，至少 2 项），返回 `(首项行号, 末项行号)`。
pub(super) fn options_above(lines: &[String], anchor: usize) -> Option<(usize, usize)> {
    let rows: Vec<_> = lines.iter().map(|line| unbox(line)).collect();
    let bound = anchor.min(rows.len());
    let floor = bound.saturating_sub(32);
    let mut skipped = 0usize;
    let mut last = None;
    for row in (floor..bound).rev() {
        let (indent, text) = rows[row];
        if OPTION.is_match(text) {
            last = Some(row);
            break;
        }
        if indent == 0 && HISTORY.is_match(text) {
            return None;
        }
        if !text.is_empty() && !RULE.is_match(text) {
            skipped += 1;
            if skipped > 3 {
                return None;
            }
        }
    }
    let last = last?;
    let mut numbers: Vec<(usize, usize)> = Vec::new();
    let mut notes = 0usize;
    for row in (floor..=last).rev() {
        let (_, text) = rows[row];
        if let Some(c) = OPTION.captures(text) {
            let number: usize = c[2].parse().ok()?;
            numbers.push((row, number));
            notes = 0;
            if number == 1 {
                break;
            }
        } else if !text.is_empty() && !RULE.is_match(text) {
            notes += 1;
            if notes > 3 {
                return None;
            }
        }
    }
    numbers.reverse();
    if numbers.len() < 2
        || numbers
            .iter()
            .enumerate()
            .any(|(i, (_, number))| *number != i + 1)
    {
        return None;
    }
    Some((numbers[0].0, last))
}

/// 手动填写界面上方的上下文、问题标题，以及是否附带可返回的选项列表。
pub(super) fn asking_prompt(lines: &[String], anchor: usize) -> (String, String, bool) {
    let rows: Vec<_> = lines.iter().map(|line| unbox(line)).collect();
    if let Some((first, _)) = options_above(lines, anchor) {
        let (context, title) = heading(&rows, first);
        (context, title, true)
    } else {
        let (context, title) = heading(&rows, anchor.min(rows.len()));
        (context, title, false)
    }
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

/// 底部带编号的选项，或没有编号但下方有操作提示的几项。
pub(super) fn menu(lines: &[String]) -> Option<Menu> {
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
            let (label, checked) = checkbox(parts.next()?);
            let note: Vec<_> = parts.chain(std::mem::take(&mut notes)).collect();
            found.push(Found {
                row,
                number: c[2].parse().ok()?,
                marked: c.get(1).is_some(),
                choice: Choice {
                    label,
                    note: note.join(" "),
                    checked,
                    write_in: None,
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
        || below.any(|s| is_busy(s) || INPUT_FOOTER.is_match(s) || s.starts_with(['❯', '›', '»']))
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

/// 底部不带选项列表的按键确认/继续提示（如 `enter to continue · esc to cancel`）。
pub(super) fn confirm(lines: &[String]) -> Option<Confirm> {
    let rows: Vec<_> = lines.iter().map(|line| unbox(line)).collect();
    let end = rows.iter().rposition(|(_, s)| !s.is_empty())? + 1;
    let mut below_non_empty = 0usize;
    let mut found_hint = None;
    for row in (end.saturating_sub(5)..end).rev() {
        let (_, text) = rows[row];
        if text.is_empty() || RULE.is_match(text) {
            continue;
        }
        if INPUT_FOOTER.is_match(text)
            || is_busy(text)
            || text.starts_with(['❯', '›', '»', '⏵', '⏸'])
            || text == ">"
            || text.starts_with("> ")
        {
            return None;
        }
        if !HISTORY.is_match(text)
            && text.chars().count() <= 120
            && CONFIRM_ENTER.is_match(text)
            && !CONFIRM_EXCLUDE.is_match(text)
        {
            found_hint = Some((row, text));
            break;
        }
        below_non_empty += 1;
        if below_non_empty > 1 {
            break;
        }
    }
    let (hint_row, hint_text) = found_hint?;
    if options_above(lines, hint_row).is_some() {
        return None;
    }
    let floor = hint_row.saturating_sub(36);
    let mut above: Vec<&str> = Vec::new();
    for &(indent, text) in rows[floor..hint_row].iter().rev() {
        if indent == 0 && HISTORY.is_match(text) {
            break;
        }
        if text.is_empty() || RULE.is_match(text) {
            if above.iter().any(|s| !s.is_empty()) {
                if RULE.is_match(text) {
                    break;
                }
                above.push("");
            }
            continue;
        }
        above.push(text);
    }
    above.reverse();
    let first = above.iter().position(|s| !s.is_empty())?;
    let last = above.iter().rposition(|s| !s.is_empty())?;
    let body = &above[first..=last];
    let (title, detail) = match body.iter().position(|s| s.is_empty()) {
        Some(split) => (
            body[..split].join(" "),
            body[split + 1..].join("\n").trim().to_owned(),
        ),
        None if body.len() <= 3 => (body.join(" "), String::new()),
        None => (body[0].to_owned(), body[1..].join("\n").trim().to_owned()),
    };
    Some(Confirm {
        title,
        detail,
        hint: hint_text.to_owned(),
        cancelable: CONFIRM_CANCEL.is_match(hint_text),
    })
}

/// 没有编号的菜单（例如是否信任目录）：下方有操作提示，上方一段连续选项。
fn plain_menu(rows: &[(usize, &str)], end: usize) -> Option<Menu> {
    let hint = (end.saturating_sub(8)..end)
        .rev()
        .find(|&i| HINT.is_match(rows[i].1))?;
    let mut last = hint.checked_sub(1)?;
    while rows[last].1.is_empty() || RULE.is_match(rows[last].1) {
        last = last.checked_sub(1)?;
        if hint - last > 3 {
            return None;
        }
    }
    let mut first = last;
    while first > 0
        && !rows[first - 1].1.is_empty()
        && !RULE.is_match(rows[first - 1].1)
        && last - first < 9
    {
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
                write_in: None,
            })
            .collect(),
        selected,
        levels: Vec::new(),
        level: 0,
    })
}

/// 第一处写着模型的地方：第一组是模型，第二组是思考强度。
pub(super) fn engine(rows: &[String], pattern: &Regex) -> Option<Engine> {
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

/// 有输入行的 CLI 画面里共同的部分。
pub(super) struct Frame<'a> {
    /// 最下面的若干行，由下往上，不含空行。
    pub(super) shown: Vec<&'a str>,
    /// 光标所在的一行。
    at: &'a str,
    /// 光标下方的几行，提示与状态行在这里。
    pub(super) below: &'a [String],
    pub(super) menu: Option<Menu>,
    pub(super) confirm: Option<Confirm>,
    pub(super) asking: Option<Asking>,
}

pub(super) fn frame(lines: &[String], cursor: usize) -> Frame<'_> {
    Frame {
        shown: lines
            .iter()
            .rev()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .take(16)
            .collect(),
        at: lines.get(cursor).map_or("", |line| unbox(line).1),
        below: lines
            .get(cursor + 1..(cursor + 7).min(lines.len()))
            .unwrap_or_default(),
        menu: menu(lines),
        confirm: None,
        asking: None,
    }
}

impl Frame<'_> {
    /// 输入行是空的，下方是这个 CLI 自己的提示。
    pub(super) fn empty(&self, input: &Regex, footer: &Regex) -> bool {
        self.menu.is_none()
            && self.confirm.is_none()
            && self.asking.is_none()
            && input.is_match(self.at)
            && footer.is_match(&self.below.join("\n"))
    }

    pub(super) fn screen(self) -> Screen {
        let busy = self.shown.iter().any(|s| is_busy(s));
        let waiting = self.menu.is_some() || self.confirm.is_some() || self.asking.is_some();
        Screen {
            busy: busy && !waiting,
            compacting: self.shown.iter().any(|s| COMPACTING.is_match(s)),
            context: context(self.below),
            menu: self.menu,
            confirm: self.confirm,
            asking: self.asking,
            ..Screen::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli::models::ladder, model::Tool};

    fn read(tool: Tool, lines: &[String], cursor: usize) -> Screen {
        crate::cli::adapter(tool).unwrap().screen(lines, cursor)
    }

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
        let steps = ladder(&menu).unwrap();
        assert_eq!(
            steps,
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
        assert!(ladder(&approval).is_none());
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
        let steps = ladder(&advanced).unwrap();
        assert_eq!(steps, [(0, "max"), (1, "ultra")]);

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

    // 以下画面取自 Claude Code 2.1.358 的真实终端，接的是第三方模型。
    #[test]
    fn claude_names_any_model_in_its_banner() {
        let read = |text: &str| at(Tool::Claude, text).engine;
        let some = |model: &str, effort: Option<&str>| {
            Some(Engine {
                model: model.into(),
                effort: effort.map(Into::into),
            })
        };
        let tail = "\n────────\n❯ \n────────\n  ⏵⏵ auto mode on (shift+tab to cycle)\n";
        let wide = |model: &str, folder: &str| {
            format!(
                " ▐▛███▛█   Claude Code v2.1.358\n▝▜██████▀  {model}\n ▝▝   ▝▝   {folder}\n{tail}"
            )
        };
        for (line, folder, model, effort) in [
            (
                "apikey/gpt-6.3-astra · API Usage Billing",
                "/work/demo",
                "GPT-6.3 Astra",
                None,
            ),
            (
                "GPT-6.3 Astra · 大肥鱼 · API Usage Billing",
                "D:\\work\\demo",
                "GPT-6.3 Astra · 大肥鱼",
                None,
            ),
            (
                "glm-5.2 with high effort · Amazon Bedrock",
                "~/demo",
                "glm-5.2",
                Some("high"),
            ),
            ("Opus 5.6 · Claude Max", "~/demo", "Opus 5.6", None),
        ] {
            assert_eq!(read(&wide(line, folder)), some(model, effort), "{line}");
        }
        // 窄的时候计费方式另起一行，强度写在输入行上方。
        let narrow = format!(
            "           Claude Code v2.1.358\n ▐▛███▛█   GPT-6.3 Astra · 大肥鱼\n▝▜██████▀  API Usage Billing\n ▝▝   ▝▝   /…/demo\n\n                      ● high · /effort{tail}"
        );
        assert_eq!(read(&narrow), some("GPT-6.3 Astra · 大肥鱼", Some("high")));
        // 没有启动标题就不猜。
        assert_eq!(read(tail), None);
        assert_eq!(
            read(&format!("Claude Code v2.1.358\n/work/demo\n{tail}")),
            None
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
        // 对话正文里提到这句话，不是真的在忙。
        let quoted = at(
            Tool::Claude,
            "● 画面上有 `esc to interrupt` 就算在忙，见 esc to interrupt 的说明\n\n────────\n❯ \n────────\n  ? for shortcuts\n",
        );
        assert!(quoted.ready && !quoted.busy);
        let footer = at(
            Tool::Claude,
            "────────\n❯ \n────────\n  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt · ← for agents\n",
        );
        assert!(footer.busy);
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
        assert_eq!(many.choices[2].write_in, Some(WriteIn::Enter));
        let write_text = "Question 1/1: 用哪个？\n\n  1. SQLite\n  2. Postgres\n> 3. Write-in...\n\n  Your answer:\n\n\n\n\n  enter Submit · esc Back\nesc to cancel       Gemini 4 Neon · high\n";
        let write = agy(write_text);
        let asking = write.asking.as_ref().unwrap();
        assert_eq!(asking.title, "Question 1/1: 用哪个？");
        assert_eq!(asking.back, Back::Escape);
        assert!(write.menu.is_none() && !write.busy);
        // 终端底部存在大量空白行时，仍必须识别出正在等待输入。
        let padded = agy(&format!("{write_text}{}", "\n".repeat(30)));
        assert_eq!(padded.asking, write.asking);
        assert!(padded.menu.is_none() && !padded.busy);
        // 回到普通输入框后，上方历史里残留的 `Your answer:` 不再误判。
        let resumed = agy(
            "  Your answer:\n  MySQL\n{rule}\n>\n{rule}\n? for shortcuts                                   Gemini 4 Neon · high\n",
        );
        assert!(resumed.asking.is_none() && resumed.ready && !resumed.busy);
    }

    #[test]
    fn claude_write_in_option_enters_asking_when_focused() {
        let base = "────────────────────────\n\
             \x20☐ 数据库\n\
             \n\
             用哪一种？\n\
             \n\
             \x20 1. SQLite\n\
             \x20    单文件，够用\n\
             ❯ 2. Postgres\n\
             \x20    要另外部署\n\
             \x20 3. Type something.\n\
             ────────────────────────\n\
             \x20 4. Chat about this\n\
             \n\
             Enter to select · ↑/↓ to navigate · Esc to cancel\n";
        let screen = at(Tool::Claude, base);
        let menu = screen.menu.as_ref().unwrap();
        assert!(screen.asking.is_none());
        assert_eq!(menu.choices[2].write_in, Some(WriteIn::Inline));
        assert_eq!(menu.choices[3].write_in, None);

        // 光标移到 `Type something.` 后，Claude 正在行内等待输入。
        let focused = base
            .replace("❯ 2. Postgres", "  2. Postgres")
            .replace("  3. Type something.", "❯ 3. Type something.");
        let screen = at(Tool::Claude, &focused);
        assert!(screen.menu.is_none() && !screen.busy);
        let asking = screen.asking.unwrap();
        assert_eq!(asking.title, "用哪一种？");
        assert_eq!(asking.back, Back::Move(true));

        // 多选题里的 `Type something.` 同样识别为手动填写，不按普通复选框处理。
        let multi = "────────────────────────\n\
             需要哪些？\n\
             \n\
             ❯ 1. [ ] 缓存\n\
             \x20 2. [x] 日志\n\
             \x20 3. [ ] Type something.\n\
             \n\
             Enter to select · ↑/↓ to navigate · Esc to cancel\n";
        let multi_menu = at(Tool::Claude, multi).menu.unwrap();
        assert!(multi_menu.multiple());
        assert_eq!(multi_menu.choices[0].checked, Some(false));
        assert_eq!(multi_menu.choices[1].checked, Some(true));
        assert_eq!(multi_menu.choices[2].checked, None);
        assert_eq!(multi_menu.choices[2].write_in, Some(WriteIn::Inline));

        let multi_focused = multi
            .replace("❯ 1. [ ] 缓存", "  1. [ ] 缓存")
            .replace("  3. [ ] Type something.", "❯ 3. [ ] Type something.");
        let multi_asking = at(Tool::Claude, &multi_focused);
        assert!(multi_asking.menu.is_none() && multi_asking.asking.is_some());

        // `Type something else` 同样识别为行内手动填写项。
        let else_menu = "────────────────────────\n\
             Ask · 下一步\n\
             \n\
             你希望我接下来优先做什么?\n\
             \n\
             ❯ 1. 修复问题\n\
             \x20    定位并修复一个现有问题\n\
             \x20 2. 开发需求\n\
             \x20    实现或调整一个功能\n\
             \x20 3. 分析代码\n\
             \x20    解释代码、流程或影响范围\n\
             \x20 4. Type something else\n\
             \n\
             Enter to select · ↑/↓ to navigate · Esc to cancel\n";
        let else_screen = at(Tool::Claude, else_menu);
        let menu = else_screen.menu.unwrap();
        assert_eq!(menu.choices.len(), 4);
        assert_eq!(menu.choices[3].label, "Type something else");
        assert_eq!(menu.choices[3].write_in, Some(WriteIn::Inline));

        // 权限提示里停在行内反馈项上时保留待批准上下文。
        let feedback = "╭─────────────────────────────────────────╮\n\
             │ Bash command                            │\n\
             │                                         │\n\
             │   rm -rf build                          │\n\
             │                                         │\n\
             │ Do you want to proceed?                 │\n\
             │   1. Yes                                │\n\
             │   2. Yes, and don't ask again           │\n\
             │ ❯ 3. Tell Claude what to do differently │\n\
             ╰─────────────────────────────────────────╯\n";
        let screen = at(Tool::Claude, feedback);
        assert!(screen.menu.is_none() && !screen.busy);
        let asking = screen.asking.unwrap();
        assert_eq!(asking.title, "Do you want to proceed?");
        assert!(asking.context.contains("rm -rf build"));
        assert_eq!(asking.back, Back::Move(true));
    }

    #[test]
    fn codex_request_user_input_handles_choices_notes_and_freeform() {
        // 页脚里的 `| esc to interrupt` 不能被当成正在忙，否则整个提问菜单都会丢失。
        let question = "Question 1/1 (1 unanswered)\n\
             Which database do you prefer?\n\
             \n\
             › 1. SQLite (Recommended)   Single file, easy setup\n\
             \x20 2. Postgres               Better concurrency\n\
             \x20 3. None of the above      Optionally, add details in notes (tab).\n\
             \n\
             tab to add notes | enter to submit answer | esc to interrupt\n";
        let screen = at(Tool::Codex, question);
        assert!(!screen.busy && screen.asking.is_none());
        let menu = screen.menu.unwrap();
        assert_eq!(menu.choices.len(), 3);
        assert_eq!(menu.choices[2].write_in, Some(WriteIn::Enter));

        // 选中 `None of the above` 并展开 notes / answer 输入框后进入 asking。
        let notes = "Question 1/1 (1 unanswered)\n\
             Which database do you prefer?\n\
             \n\
             \x20 1. SQLite (Recommended)   Single file, easy setup\n\
             \x20 2. Postgres               Better concurrency\n\
             › 3. None of the above      Optionally, add details in notes (tab).\n\
             \n\
             \x20 Type your answer\n\
             \n\
             enter to submit answer | esc to go back\n";
        let screen = at(Tool::Codex, notes);
        assert!(screen.menu.is_none() && !screen.busy);
        let asking = screen.asking.unwrap();
        assert!(asking.title.contains("Which database do you prefer?"));
        assert_eq!(asking.back, Back::Escape);

        // 选项下方出现 `› ` 输入提示符或光标落入输入区，也必须识别为 asking。
        let prompt_lines = lines(
            "Question 1/1 (1 unanswered)\n\
             Which database do you prefer?\n\
             \n\
             \x20 1. SQLite\n\
             \x20 2. Postgres\n\
             › 3. None of the above\n\
             \n\
             › \n\
             enter to submit answer | esc to interrupt\n",
        );
        let screen = read(Tool::Codex, &prompt_lines, 7);
        assert!(screen.menu.is_none() && !screen.busy);
        assert_eq!(screen.asking.as_ref().unwrap().back, Back::Escape);

        // 无选项的纯自由输入问题。
        let freeform = "Question 1/1 (1 unanswered)\n\
             What should the API endpoint be named?\n\
             \n\
             Type your answer\n\
             \n\
             enter to submit answer | esc to interrupt\n";
        let screen = read(Tool::Codex, &lines(freeform), 3);
        assert!(screen.menu.is_none() && !screen.busy);
        let asking = screen.asking.unwrap();
        assert!(asking.title.contains("API endpoint"));
        assert_eq!(asking.back, Back::Cancel);

        // 行内 `Type your own answer` 被选中后同样进入 asking。
        let inline = "Question 1/1\n\
             Which database do you prefer?\n\
             \n\
             \x20 1. SQLite\n\
             \x20 2. Postgres\n\
             › 3. Type your own answer\n\
             \n\
             enter to submit answer | esc to interrupt\n";
        let screen = at(Tool::Codex, inline);
        assert!(screen.menu.is_none() && !screen.busy);
        assert_eq!(screen.asking.as_ref().unwrap().back, Back::Move(true));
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

    #[test]
    fn claude_auto_mode_notice_confirm_is_detected() {
        let text = concat!(
            "  Stop hook failed\n",
            "  └ cmdlet error\n\n",
            "● 档案确认：广州华智正式 WMS 的 DBX 连接名是 广州华智正式WMS (172.16.50.23:1433, 库 estsh_mes_esdata, SQL Server)。按铁律先列出 DBX 连接全量核对名称，再执行只读查询。\n",
            "  Calling dbx · waiting for auto mode check… (ctrl+o to expand)\n",
            "────────────────────────────────────────────────────────────────────────────\n",
            "We're changing auto mode to no longer charge for classifier requests in Claude Code.\n\n",
            "However, this session isn't eligible because your requests go through ai-gw.estsh.com, which isn't compatible with this update.\n\n",
            "Auto mode works for now, and its classifier requests will end by February 16, 2027. After that, in sessions like this one, actions that need a check ask you first or don't run.\n\n",
            "To fix it and access the new version of auto mode, ask your gateway to implement: https://code.claude.com/docs/en/auto-mode-classifier-billing\n",
            "enter to continue · esc to cancel\n",
        );
        let screen = read(Tool::Claude, &lines(text), 0);
        assert!(screen.menu.is_none());
        assert!(!screen.busy && !screen.ready);
        let confirm = screen.confirm.expect("confirm should be detected");
        assert_eq!(
            confirm.title,
            "We're changing auto mode to no longer charge for classifier requests in Claude Code."
        );
        assert!(confirm.detail.contains("ai-gw.estsh.com"));
        assert!(
            confirm
                .detail
                .contains("https://code.claude.com/docs/en/auto-mode-classifier-billing")
        );
        assert!(!confirm.detail.contains("Calling dbx"));
        assert!(!confirm.detail.contains("档案确认"));
        assert!(confirm.cancelable);
    }

    #[test]
    fn confirm_variants_and_false_positive_guards() {
        let press_enter = read(
            Tool::Codex,
            &lines(
                "────────────\n\
                 Rate limit updated.\n\n\
                 Press enter to continue\n",
            ),
            0,
        );
        let confirm = press_enter.confirm.expect("codex press enter");
        assert_eq!(confirm.title, "Rate limit updated.");
        assert_eq!(confirm.detail, "");
        assert!(!confirm.cancelable);

        let boxed = read(
            Tool::Claude,
            &lines(
                "╭───────────────────────────────────╮\n\
                 │ Session migration notice          │\n\
                 │                                   │\n\
                 │ Your config will be upgraded.     │\n\
                 │                                   │\n\
                 │ Enter to confirm · Esc to cancel  │\n\
                 ╰───────────────────────────────────╯\n",
            ),
            0,
        );
        let confirm = boxed.confirm.expect("boxed confirm");
        assert_eq!(confirm.title, "Session migration notice");
        assert_eq!(confirm.detail, "Your config will be upgraded.");
        assert!(confirm.cancelable);

        let agy_confirm = agy(
            "{rule}\n\
             Account status updated.\n\n\
             Please review before continuing.\n\n\
             enter Continue · esc Cancel\n\
                              Gemini 4 Neon · high\n",
        );
        assert!(agy_confirm.menu.is_none() && !agy_confirm.busy && !agy_confirm.ready);
        let confirm = agy_confirm.confirm.expect("agy confirm");
        assert_eq!(confirm.title, "Account status updated.");
        assert_eq!(confirm.detail, "Please review before continuing.");
        assert!(confirm.cancelable);

        let boxed_plain = read(
            Tool::Claude,
            &lines(
                "╭───────────────────────────╮\n\
                 │ Do you trust this folder? │\n\
                 │                           │\n\
                 │ ❯ Yes, proceed            │\n\
                 │   No, exit                │\n\
                 │ ───────────────────────── │\n\
                 │ Enter to confirm          │\n\
                 ╰───────────────────────────╯\n",
            ),
            0,
        );
        assert!(boxed_plain.confirm.is_none());
        let menu = boxed_plain.menu.expect("boxed plain menu");
        assert_eq!(menu.choices.len(), 2);
        assert_eq!(menu.choices[0].label, "Yes, proceed");

        for (tool, text) in [
            (
                Tool::Claude,
                "Some output\nEnter to continue is shown at the bottom.\n",
            ),
            (Tool::Claude, "● Enter to continue\n"),
            (
                Tool::Claude,
                "────────\n❯ \n────────\n  ? for shortcuts\n",
            ),
            (
                Tool::Claude,
                "Enter to continue\n✻ Thinking… (3s · esc to interrupt)\n",
            ),
            (
                Tool::Agy,
                "{rule}\n>\n{rule}\nesc to cancel                     Gemini 4 Neon · high\n",
            ),
            (
                Tool::Agy,
                "Choose:\n\n  > A\n    B\n\n  ↑/↓ Navigate · enter Continue\n          Gemini 4 Neon · high\n",
            ),
        ] {
            let screen = read(tool, &lines(&text.replace("{rule}", RULE_LINE)), 0);
            assert_eq!(screen.confirm, None, "{text}");
        }
    }
}
