//! 把 Claude Code、Codex 与 Antigravity CLI 的主会话记录逐行整理成对话条目。
//! 只看当前行里的文字，不执行命令，不打开记录提到的路径，也不搬图片数据与加密内容。
use crate::{
    files::markdown_blocks::{self, Block},
    model::Tool,
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock},
};

mod antigravity;

const MAX_ITEMS: usize = 3000;
const MAX_TEXT: usize = 64 * 1024;
const MAX_LABEL: usize = 400;
const MAX_OUTPUT: usize = 4 * 1024;
const MAX_DIFF: usize = 160;
const MAX_COLUMNS: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Action {
    Command,
    Read,
    Edit,
    Search,
    Web,
    Agent,
    Plan,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Diff {
    pub(super) added: usize,
    pub(super) removed: usize,
    /// 每行首字符是 `+`、`-`、空格，或 `@` 开头的文件名与分段。
    pub(super) lines: Vec<String>,
    pub(super) cut: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Step {
    pub(super) action: Action,
    pub(super) name: String,
    pub(super) label: String,
    pub(super) command: String,
    pub(super) output: String,
    pub(super) output_cut: bool,
    pub(super) diff: Option<Diff>,
    pub(super) failed: bool,
    pub(super) code: Option<i64>,
    pub(super) end: Option<i64>,
    pub(super) returned: bool,
    /// 原本是外层脚本，已换成它执行的那条命令。
    inner: bool,
}

impl Step {
    fn new(name: &str) -> Self {
        Self {
            action: action(name),
            name: tool_name(name),
            label: String::new(),
            command: String::new(),
            output: String::new(),
            output_cut: false,
            diff: None,
            failed: false,
            code: None,
            end: None,
            returned: false,
            inner: false,
        }
    }

    pub(super) fn detailed(&self) -> bool {
        !self.command.is_empty()
            || !self.output.is_empty()
            || self.diff.is_some()
            || self.label.contains('\n')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Compact,
    /// 用户中断了这一轮。
    Stopped,
    Notice,
    /// CLI 出错后自己在重试。
    Retry,
    Error,
    /// 后台任务有了结果，CLI 会接着做。
    Task,
}

#[derive(Clone)]
pub(super) enum Body {
    Prompt {
        text: String,
        images: usize,
        /// 工作途中插入的一句，不算新的一轮。
        inserted: bool,
    },
    Reply {
        text: String,
        blocks: Arc<[Block]>,
        last: bool,
        /// 写这段回复的模型与思考强度，中途切换后各轮仍显示自己的。
        by: Option<Arc<str>>,
    },
    Thought {
        text: String,
        ms: Option<i64>,
    },
    Step(Step),
    Command {
        text: String,
        output: String,
    },
    Mark(Tone, String),
}

#[derive(Clone)]
pub(super) struct Item {
    pub(super) id: u64,
    /// 毫秒时间戳。
    pub(super) at: Option<i64>,
    pub(super) body: Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Waiting,
    Active,
    Done,
}

/// CLI 自己列的任务清单里的一项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Task {
    id: String,
    pub(super) text: String,
    pub(super) state: State,
}

/// 只由记录得出的进度，是否真的在跑还要结合终端与 Hook。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Progress {
    #[default]
    Idle,
    Sent,
    Thinking,
    Working,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Usage {
    /// 最近一次请求占用的上下文。
    pub(super) used: u64,
    /// 窗口大小。Claude Code 的记录里没有。
    pub(super) window: Option<u64>,
}

#[derive(Default)]
pub(super) struct Log {
    pub(super) items: Vec<Arc<Item>>,
    pub(super) progress: Progress,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) usage: Option<Usage>,
    /// 用户发出的条数，含插入的与本地命令，用来确认刚发的那句已写进记录。
    pub(super) sent: usize,
    pub(super) limited: bool,
    pub(super) tasks: Vec<Task>,
    calls: HashMap<String, u64>,
    /// 新版 Codex 用 `exec` 运行一段脚本，脚本里的命令另有编号。这里是还没返回的那一段。
    script: Option<String>,
    /// Antigravity 的结果不带编号，这里按顺序排着还没返回的调用。
    waiting: VecDeque<String>,
    /// 转入后台的命令：任务编号对应的调用。
    background: HashMap<String, String>,
    next: u64,
    conflict: bool,
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn clean(raw: &str, max: usize) -> String {
    let mut out = String::new();
    for c in raw.trim().chars() {
        if (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        if out.len() + c.len_utf8() > max {
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

/// 去掉终端控制序列。
fn plain(raw: &str) -> std::borrow::Cow<'_, str> {
    static ANSI: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]",
        )
        .expect("ANSI pattern")
    });
    ANSI.replace_all(raw, "")
}

/// 输出通常越靠后越有用，只留最后一段。
fn tail(raw: &str) -> (String, bool) {
    let text = plain(raw);
    let text = text.trim_end();
    let cut = text.len() > MAX_OUTPUT;
    let start = text.ceil_char_boundary(text.len().saturating_sub(MAX_OUTPUT));
    (clean(&text[start..], MAX_OUTPUT + 16), cut)
}

fn action(name: &str) -> Action {
    let name = name.strip_prefix("functions.").unwrap_or(name);
    match name {
        "Bash" | "PowerShell" | "exec" | "exec_command" | "shell" | "shell_command"
        | "local_shell" | "write_stdin" | "BashOutput" | "KillShell" | "run_command"
        | "manage_task" => Action::Command,
        "Read" | "NotebookRead" | "view_image" | "read_file" => Action::Read,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "apply_patch" | "edit_file"
        | "write_file" => Action::Edit,
        "Grep" | "Glob" | "LS" | "LSP" | "ToolSearch" | "list_dir" | "grep_files" => Action::Search,
        "WebFetch" | "WebSearch" | "search_web" => Action::Web,
        "Agent" | "Task" | "spawn_agent" | "send_input" | "wait_agent" | "close_agent"
        | "invoke_subagent" | "define_subagent" | "manage_subagents" | "send_message" | "swarm"
        | "run_workflow" => Action::Agent,
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" | "update_plan"
        | "ExitPlanMode" | "update_steps" => Action::Plan,
        _ => Action::Other,
    }
}

/// `mcp__github__get_issue` → `github · get_issue`。
fn tool_name(name: &str) -> String {
    let label = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .map_or_else(
            || name.to_owned(),
            |(server, tool)| format!("{server} · {tool}"),
        );
    clean(&label, 120)
}

/// `claude-opus-5-6-20260801` → `Opus 5.6`；认不出的照原样显示。
pub(super) fn model_label(raw: &str) -> String {
    let name = raw.rsplit('/').next().unwrap_or(raw);
    let name = name.split('[').next().unwrap_or(name);
    // Codex 界面把 `gpt-6.3-astra` 写作 `GPT-6.3 Astra`。
    if let Some(rest) = name.strip_prefix("gpt-") {
        let words = rest.split('-').map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars).collect::<String>()
        });
        return format!("GPT-{}", words.collect::<Vec<_>>().join(" "));
    }
    // Antigravity 把 `gemini-3-8-flash` 写作 `Gemini 3.8 Flash`。
    let (brand, rest) = match (name.strip_prefix("claude-"), name.strip_prefix("gemini-")) {
        (Some(rest), _) => (None, rest),
        (_, Some(rest)) => (Some("Gemini"), rest),
        _ => return name.to_owned(),
    };
    let mut words = Vec::new();
    let mut version = Vec::new();
    for part in rest.split('-') {
        if part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit()) {
            version.push(part);
        } else if !part.bytes().all(|b| b.is_ascii_digit()) {
            let mut chars = part.chars();
            words.extend(
                chars
                    .next()
                    .map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())),
            );
        }
    }
    let version = (!version.is_empty()).then(|| version.join("."));
    match brand {
        Some(brand) => std::iter::once(brand.to_owned())
            .chain(version)
            .chain(words)
            .collect::<Vec<_>>()
            .join(" "),
        None => {
            words.extend(version);
            words.join(" ")
        }
    }
}

fn millis(v: &Value) -> Option<i64> {
    v.as_str()?
        .parse::<jiff::Timestamp>()
        .ok()
        .map(jiff::Timestamp::as_millisecond)
}

/// 工具结果的文字：字符串，或带 `text` 的分段。
fn readable(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str().or_else(|| p.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(o) => o
            .get("content")
            .or_else(|| o.get("output"))
            .map(readable)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn tagged<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
}

fn without_reminders(raw: &str) -> String {
    const OPEN: &str = "<system-reminder>";
    const CLOSE: &str = "</system-reminder>";
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .find(CLOSE)
            .map_or("", |end| &rest[start + end + CLOSE.len()..]);
    }
    out.push_str(rest);
    out.trim().to_owned()
}

#[derive(Debug, PartialEq)]
enum Typed {
    Prompt(String),
    /// CLI 自己处理的命令：`/model`、`! git status`。
    Local(String),
    Output(String),
    Task(String),
    Interrupted,
    Hidden,
}

/// Claude Code 写进用户行的不一定是用户输入：命令输出、后台通知与注入的说明都在这里分开。
fn typed(raw: &str) -> Typed {
    let head = raw.trim_start();
    if head.starts_with("[Request interrupted by user") {
        return Typed::Interrupted;
    }
    if head.starts_with("<command-name>") || head.starts_with("<command-message>") {
        let Some(name) = tagged(head, "command-name").filter(|s| !s.is_empty()) else {
            return Typed::Hidden;
        };
        let args = tagged(head, "command-args").unwrap_or_default();
        return Typed::Local(format!("{name} {args}").trim_end().to_owned());
    }
    if head.starts_with("<bash-input>")
        && let Some(command) = tagged(head, "bash-input")
    {
        return Typed::Local(format!("! {command}"));
    }
    if head.starts_with("<task-notification>") {
        let parts: Vec<_> = ["summary", "event", "result"]
            .iter()
            .filter_map(|tag| tagged(head, tag))
            .filter(|s| !s.is_empty())
            .collect();
        return Typed::Task(parts.join("\n"));
    }
    let outputs = [
        "local-command-stdout",
        "local-command-stderr",
        "bash-stdout",
        "bash-stderr",
    ];
    if outputs
        .iter()
        .any(|tag| head.starts_with(&format!("<{tag}>")))
    {
        let text: Vec<_> = outputs
            .iter()
            .filter_map(|tag| tagged(head, tag))
            .filter(|s| !s.is_empty())
            .collect();
        return Typed::Output(text.join("\n"));
    }
    if head.starts_with("<local-command-caveat>") {
        return Typed::Hidden;
    }
    let text = without_reminders(raw);
    if text.is_empty() {
        Typed::Hidden
    } else {
        Typed::Prompt(text)
    }
}

fn codex_context(text: &str) -> bool {
    let text = text.trim_start();
    [
        "# AGENTS.md instructions",
        "<user_instructions>",
        "<environment_context>",
        "<user_shell_command>",
        "<codex_internal_context>",
        "<goal_context>",
        "<skill>",
        "<subagent_notification>",
        "<turn_aborted>",
        "<user_action>",
        "<permissions instructions>",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

fn state(raw: &str) -> State {
    match raw {
        "completed" | "done" | "skipped" => State::Done,
        "in_progress" => State::Active,
        _ => State::Waiting,
    }
}

/// 任务编号有的写成数字，有的写成字符串。
fn task_id(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
}

fn task_list(list: &Value, keys: &[&str]) -> Option<Vec<Task>> {
    let tasks: Vec<_> = list
        .as_array()?
        .iter()
        .take(64)
        .enumerate()
        .filter_map(|(index, item)| {
            let text = keys.iter().find_map(|k| item[*k].as_str())?;
            Some(Task {
                id: task_id(&item["id"]).unwrap_or_else(|| index.to_string()),
                text: clean(text, 200),
                state: state(string(&item["status"])),
            })
        })
        .collect();
    (!tasks.is_empty()).then_some(tasks)
}

fn plan(list: &Value, keys: &[&str]) -> Option<String> {
    let steps: Vec<_> = list
        .as_array()?
        .iter()
        .take(64)
        .filter_map(|step| {
            let text = keys.iter().find_map(|k| step[*k].as_str())?;
            Some((string(&step["status"]), clean(text, 200)))
        })
        .collect();
    let done = |s: &str| matches!(s, "completed" | "done");
    let current = steps
        .iter()
        .find(|(s, _)| *s == "in_progress")
        .or_else(|| steps.iter().find(|(s, _)| !done(s)))
        .or(steps.last())?;
    let mut out = format!(
        "{}/{} · {}",
        steps.iter().filter(|(s, _)| done(s)).count(),
        steps.len(),
        current.1
    );
    for (status, text) in &steps {
        let mark = match *status {
            s if done(s) => '✓',
            "in_progress" => '▶',
            _ => '○',
        };
        out.push_str(&format!("\n{mark} {text}"));
    }
    Some(out)
}

#[derive(Default)]
struct Patch(Diff);

impl Patch {
    fn head(&mut self, text: &str) {
        self.show('@', text);
    }

    fn line(&mut self, mark: char, text: &str) {
        match mark {
            '+' => self.0.added += 1,
            '-' => self.0.removed += 1,
            _ => {}
        }
        self.show(mark, text);
    }

    fn show(&mut self, mark: char, text: &str) {
        if self.0.lines.len() >= MAX_DIFF {
            self.0.cut = true;
            return;
        }
        let text: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .take(MAX_COLUMNS)
            .collect();
        self.0
            .lines
            .push(format!("{mark}{}", text.replace('\t', "    ")));
    }

    /// 统一格式或 `apply_patch` 的正文。
    fn unified(&mut self, text: &str) {
        for line in text.lines() {
            if line.starts_with("+++ ") || line.starts_with("--- ") || line.starts_with('\\') {
                continue;
            }
            if let Some(path) = ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
            {
                self.head(path);
            } else if let Some(rest) = line.strip_prefix("@@") {
                self.head(rest.trim().trim_end_matches("@@").trim());
            } else if let Some(mark @ ('+' | '-' | ' ')) = line.chars().next() {
                self.line(mark, &line[1..]);
            }
        }
    }

    fn finish(self) -> Option<Diff> {
        (self.0.added + self.0.removed > 0).then_some(self.0)
    }
}

/// 编辑记录带 `structuredPatch`，新建文件只有全文。
fn claude_diff(result: &Value) -> Option<Diff> {
    let hunks = result["structuredPatch"].as_array()?;
    let mut patch = Patch::default();
    if hunks.is_empty() && result["type"] == "create" {
        for line in string(&result["content"]).lines() {
            patch.line('+', line);
        }
        return patch.finish();
    }
    for hunk in hunks {
        patch.head(&format!("-{} +{}", hunk["oldStart"], hunk["newStart"]));
        for line in hunk["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(string)
            .filter(|line| !line.starts_with('\\'))
        {
            if let Some(mark @ ('+' | '-' | ' ')) = line.chars().next() {
                patch.line(mark, &line[1..]);
            }
        }
    }
    patch.finish()
}

/// `changes` 以文件路径为键。
fn codex_diff(changes: &Value) -> Option<Diff> {
    let mut patch = Patch::default();
    for (path, change) in changes.as_object()? {
        patch.head(path);
        if let Some(text) = change["unified_diff"].as_str() {
            patch.unified(text);
            continue;
        }
        let mark = match string(&change["type"]) {
            "add" => '+',
            "delete" => '-',
            _ => continue,
        };
        for line in string(&change["content"]).lines() {
            patch.line(mark, line);
        }
    }
    patch.finish()
}

fn files_label<'a>(mut files: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = files.next() else {
        return String::new();
    };
    match files.count() {
        0 => clean(first, MAX_LABEL),
        more => format!("{} +{more}", clean(first, MAX_LABEL)),
    }
}

/// 由 shell 包装的命令只显示脚本本身。
fn argv(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return clean(s, 4000);
    }
    let words: Vec<_> = v.as_array().into_iter().flatten().map(string).collect();
    let program = words
        .first()
        .and_then(|p| p.rsplit(['/', '\\']).next())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    let wrapped = words.len() >= 3
        && match program {
            "sh" | "bash" | "zsh" => matches!(words[words.len() - 2], "-lc" | "-c"),
            "powershell" | "pwsh" => words[words.len() - 2].eq_ignore_ascii_case("-command"),
            "cmd" => words[words.len() - 2].eq_ignore_ascii_case("/c"),
            _ => false,
        };
    if wrapped {
        clean(words[words.len() - 1], 4000)
    } else {
        clean(&words.join(" "), 4000)
    }
}

/// 参数里最能说明这一步的一句。
fn describe(step: &mut Step, name: &str, input: &Value) {
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| input[*k].as_str().filter(|s| !s.trim().is_empty()))
            .map(|s| clean(s, MAX_LABEL))
            .unwrap_or_default()
    };
    match step.action {
        Action::Command => {
            step.command = ["command", "cmd"]
                .iter()
                .find(|k| !input[**k].is_null())
                .map(|k| argv(&input[*k]))
                .unwrap_or_default();
            step.label = first(&["description"]);
        }
        Action::Edit => {
            let patch = input["input"]
                .as_str()
                .or_else(|| input["patch"].as_str())
                .or_else(|| input.as_str());
            if let Some(patch) = patch {
                step.label = files_label(patch.lines().filter_map(|line| {
                    ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                        .iter()
                        .find_map(|prefix| line.strip_prefix(prefix))
                }));
                let mut diff = Patch::default();
                diff.unified(patch);
                step.diff = diff.finish();
            } else {
                step.label = first(&["file_path", "notebook_path", "path"]);
            }
        }
        Action::Plan => {
            step.label = plan(&input["todos"], &["content", "subject"])
                .or_else(|| plan(&input["plan"], &["step", "title"]))
                .unwrap_or_else(|| first(&["subject", "plan", "status"]));
        }
        _ if matches!(name, "AskUserQuestion" | "ask_question")
            || name.starts_with("request_user_input") =>
        {
            step.label = input["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .take(4)
                .filter_map(|q| q["question"].as_str())
                .map(|q| clean(q, 300))
                .collect::<Vec<_>>()
                .join("\n");
        }
        _ => {
            step.label = first(&[
                "file_path",
                "path",
                "pattern",
                "query",
                "url",
                "description",
                "title",
                "message",
                "prompt",
            ]);
        }
    }
}

impl Log {
    fn push(&mut self, at: Option<i64>, body: Body) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push(Arc::new(Item { id, at, body }));
        id
    }

    /// 从头部整轮裁掉，避免留下没有提问的半轮。
    pub(super) fn trim(&mut self) {
        if self.items.len() <= MAX_ITEMS {
            return;
        }
        let excess = self.items.len() - MAX_ITEMS;
        let cut = self.items[excess..]
            .iter()
            .position(|item| {
                matches!(
                    item.body,
                    Body::Prompt {
                        inserted: false,
                        ..
                    }
                )
            })
            .map_or(excess, |n| excess + n);
        self.items.drain(..cut);
        self.limited = true;
        let first = self.items.first().map_or(self.next, |item| item.id);
        self.calls.retain(|_, id| *id >= first);
    }

    fn prompt(&mut self, at: Option<i64>, text: &str, images: usize, inserted: bool) {
        self.sent += 1;
        self.push(
            at,
            Body::Prompt {
                text: clean(text, MAX_TEXT),
                images,
                inserted,
            },
        );
        if !inserted {
            self.progress = Progress::Sent;
            // 上一份已经全部做完，新的一轮不再挂着它。
            if self.tasks.iter().all(|task| task.state == State::Done) {
                self.tasks.clear();
            }
        }
    }

    fn task(&mut self, id: String, text: Option<&str>, status: Option<&str>) {
        if status == Some("deleted") {
            self.tasks.retain(|task| task.id != id);
            return;
        }
        let text = text.map(|s| clean(s, 200)).filter(|s| !s.is_empty());
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            if let Some(status) = status {
                task.state = state(status);
            }
            if let Some(text) = text {
                task.text = text;
            }
        } else if let Some(text) = text
            && self.tasks.len() < 64
        {
            self.tasks.push(Task {
                id,
                text,
                state: state(status.unwrap_or_default()),
            });
        }
    }

    /// 清单类工具的参数里就有整份内容或单项的变化。
    fn planned(&mut self, name: &str, input: &Value) {
        let list = match name {
            "TodoWrite" => task_list(&input["todos"], &["content", "subject"]),
            "update_plan" => task_list(&input["plan"], &["step", "title"]),
            "TaskUpdate" => {
                if let Some(id) = task_id(&input["taskId"]) {
                    self.task(id, input["subject"].as_str(), input["status"].as_str());
                }
                None
            }
            _ => None,
        };
        if let Some(list) = list {
            self.tasks = list;
        }
    }

    fn reply(&mut self, at: Option<i64>, text: &str, last: bool) {
        let text = clean(text, MAX_TEXT);
        if text.is_empty() {
            return;
        }
        let blocks = markdown_blocks::parse(&text).into();
        let by = self.model.as_deref().map(|model| {
            let model = model_label(model);
            match self.effort.as_deref() {
                Some(effort) => format!("{model} · {effort}").into(),
                None => model.into(),
            }
        });
        self.push(
            at,
            Body::Reply {
                text,
                blocks,
                last,
                by,
            },
        );
        self.progress = if last {
            Progress::Idle
        } else {
            Progress::Working
        };
    }

    fn thought(&mut self, at: Option<i64>, text: &str, ms: Option<i64>) {
        self.progress = Progress::Thinking;
        let text = clean(text, 8 * 1024);
        // 默认不保存正文，只留时间；太短的不单独占一行。
        if text.is_empty() && ms.is_none_or(|ms| ms < 1000) {
            return;
        }
        if let Some(last) = self.items.last_mut()
            && let Body::Thought {
                text: old,
                ms: spent,
            } = &mut Arc::make_mut(last).body
        {
            if !text.is_empty() {
                if !old.is_empty() {
                    old.push_str("\n\n");
                }
                old.push_str(&text);
            }
            *spent = spent.zip(ms).map(|(a, b)| a + b).or(*spent).or(ms);
            return;
        }
        self.push(at, Body::Thought { text, ms });
    }

    fn mark(&mut self, at: Option<i64>, tone: Tone, text: &str) {
        let text = clean(&plain(text), 2000);
        if text.is_empty() && !matches!(tone, Tone::Compact | Tone::Stopped) {
            return;
        }
        // 连续重试只留最新一次；一次压缩会写几种记录。
        if let Some(last) = self.items.last_mut()
            && matches!(last.body, Body::Mark(old, _) if old == tone && matches!(tone, Tone::Retry | Tone::Compact))
        {
            let last = Arc::make_mut(last);
            last.at = at;
            last.body = Body::Mark(tone, text);
            return;
        }
        self.push(at, Body::Mark(tone, text));
    }

    fn local(&mut self, at: Option<i64>, text: &str) {
        self.sent += 1;
        self.push(
            at,
            Body::Command {
                text: clean(text, 2000),
                output: String::new(),
            },
        );
    }

    fn output(&mut self, at: Option<i64>, text: &str) {
        let (text, _) = tail(text);
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.items.last_mut()
            && matches!(&last.body, Body::Command { output, .. } if output.is_empty())
            && let Body::Command { output, .. } = &mut Arc::make_mut(last).body
        {
            *output = text;
            return;
        }
        self.push(
            at,
            Body::Command {
                text: String::new(),
                output: text,
            },
        );
    }

    fn call(&mut self, at: Option<i64>, id: &str, step: Step) {
        self.progress = Progress::Working;
        if !id.is_empty()
            && let Some(old) = self.step_mut(id)
        {
            // 命令回执有时先于调用落盘，仍是同一步。
            if old.label.is_empty() {
                old.label = step.label;
            }
            if old.command.is_empty() {
                old.command = step.command;
            }
            return;
        }
        let key = self.push(at, Body::Step(step));
        if !id.is_empty() {
            self.calls.insert(id.to_owned(), key);
        }
    }

    fn step_mut(&mut self, id: &str) -> Option<&mut Step> {
        let key = *self.calls.get(id)?;
        let index = self.items.binary_search_by_key(&key, |item| item.id).ok()?;
        match &mut Arc::make_mut(&mut self.items[index]).body {
            Body::Step(step) => Some(step),
            _ => None,
        }
    }

    fn returned(&mut self, at: Option<i64>, id: &str, apply: impl FnOnce(&mut Step)) {
        self.progress = Progress::Working;
        if let Some(step) = self.step_mut(id) {
            step.returned = true;
            step.end = step.end.or(at);
            apply(step);
        }
    }

    /// 一轮结束时把最后一段回复标成答复；旧版记录没有阶段字段。
    fn settle(&mut self) {
        self.progress = Progress::Idle;
        for item in self.items.iter_mut().rev() {
            match &item.body {
                Body::Reply { last: false, .. } => {
                    if let Body::Reply { last, .. } = &mut Arc::make_mut(item).body {
                        *last = true;
                    }
                    return;
                }
                Body::Mark(..) => {}
                _ => return,
            }
        }
    }

    pub(super) fn conflicted(&self) -> bool {
        self.conflict
    }

    /// `session` 为已核对的会话 ID；记录里出现别的主会话就停止显示。
    pub(super) fn read(&mut self, tool: Tool, session: &str, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            self.limited |= !line.trim_ascii().is_empty();
            return;
        };
        match tool {
            Tool::Claude => self.claude(session, &row),
            Tool::Codex => self.codex(session, &row),
            Tool::Agy => self.antigravity(&row),
            _ => {}
        }
    }

    fn claude(&mut self, session: &str, row: &Value) {
        if row["isSidechain"] == true {
            return;
        }
        if row["sessionId"].as_str().is_some_and(|id| id != session) {
            self.conflict = true;
            return;
        }
        let at = millis(&row["timestamp"]);
        match string(&row["type"]) {
            "user" if row["isMeta"] != true && row["isCompactSummary"] != true => {
                self.claude_user(at, row)
            }
            "assistant" => self.claude_reply(at, row),
            "system" => self.claude_system(at, row),
            "attachment" => {
                let a = &row["attachment"];
                if a["type"] != "queued_command" {
                    return;
                }
                let text = readable(&a["prompt"]);
                match (string(&a["commandMode"]), typed(&text)) {
                    ("task-notification", Typed::Task(text)) => self.mark(at, Tone::Task, &text),
                    ("prompt", Typed::Prompt(text))
                        if a["origin"]["kind"].as_str().is_none_or(|k| k == "human") =>
                    {
                        self.prompt(at, &text, 0, true)
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn claude_user(&mut self, at: Option<i64>, row: &Value) {
        let content = &row["message"]["content"];
        // 新建任务的编号只写在结果里。
        let task = &row["toolUseResult"]["task"];
        if let Some(id) = task_id(&task["id"]) {
            self.task(id, task["subject"].as_str(), task["status"].as_str());
        }
        let mut text = String::new();
        let mut images = 0;
        if let Some(s) = content.as_str() {
            text.push_str(s);
        }
        for part in content.as_array().into_iter().flatten() {
            match string(&part["type"]) {
                "text" => {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(string(&part["text"]));
                }
                "image" => images += 1,
                "tool_result" => {
                    let failed = part["is_error"] == true;
                    let diff = claude_diff(&row["toolUseResult"]).filter(|_| !failed);
                    let (output, cut) = tail(&readable(&part["content"]));
                    self.returned(at, string(&part["tool_use_id"]), |step| {
                        step.failed = failed;
                        if diff.is_some() {
                            step.diff = diff;
                        } else {
                            step.output = output;
                            step.output_cut = cut;
                        }
                    });
                }
                _ => {}
            }
        }
        match typed(&text) {
            Typed::Prompt(text) => self.prompt(at, &text, images, false),
            Typed::Hidden if images > 0 => self.prompt(at, "", images, false),
            Typed::Local(text) if text.starts_with('!') || row["rowSource"] == "local" => {
                self.local(at, &text)
            }
            // `/init` 这类会交给模型，照旧算一轮。
            Typed::Local(text) => self.prompt(at, &text, images, false),
            Typed::Output(text) => {
                self.output(at, &text);
                // 命令已有结果，不会再有回复。没有 rowSource 的记录只能这样认。
                if self.progress == Progress::Sent {
                    self.progress = Progress::Idle;
                }
            }
            Typed::Task(text) => self.mark(at, Tone::Task, &text),
            Typed::Interrupted => {
                self.mark(at, Tone::Stopped, "");
                self.progress = Progress::Idle;
            }
            Typed::Hidden => {}
        }
    }

    fn claude_reply(&mut self, at: Option<i64>, row: &Value) {
        let message = &row["message"];
        let parts = message["content"].as_array().map_or(&[][..], Vec::as_slice);
        if message["model"] == "<synthetic>" {
            let text = readable(&message["content"]);
            if row["isApiErrorMessage"] == true || text.trim_start().starts_with("API Error") {
                self.mark(at, Tone::Error, &text);
            }
            self.progress = Progress::Idle;
            return;
        }
        if let Some(model) = message["model"].as_str() {
            self.model = Some(clean(model, 120));
        }
        let used: u64 = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|key| message["usage"][*key].as_u64())
        .sum();
        if used > 0 {
            self.usage = Some(Usage { used, window: None });
        }
        if let Some(effort) = ["effort", "perTurnEffort"]
            .iter()
            .find_map(|k| row[*k].as_str())
        {
            self.effort = Some(clean(effort, 24));
        }
        let last = matches!(
            string(&message["stop_reason"]),
            "end_turn" | "stop_sequence"
        );
        for part in parts {
            match string(&part["type"]) {
                "text" => self.reply(at, string(&part["text"]), last),
                "thinking" | "redacted_thinking" => self.thought(
                    at,
                    string(&part["thinking"]),
                    row["thinkingDurationMs"].as_f64().map(|ms| ms as i64),
                ),
                "tool_use" => {
                    let name = string(&part["name"]);
                    self.planned(name, &part["input"]);
                    let mut step = Step::new(name);
                    describe(&mut step, name, &part["input"]);
                    self.call(at, string(&part["id"]), step);
                }
                _ => {}
            }
        }
    }

    fn claude_system(&mut self, at: Option<i64>, row: &Value) {
        let content = string(&row["content"]);
        match string(&row["subtype"]) {
            "compact_boundary" => {
                let tokens = row["compactMetadata"]["preTokens"].as_u64();
                let text = tokens.map_or(String::new(), |n| format!("{}k tokens", n / 1000));
                self.mark(at, Tone::Compact, &text);
            }
            "api_error" => {
                let error = &row["error"];
                let text = [
                    error,
                    &error["message"],
                    &error["error"]["message"],
                    &error["error"]["error"]["message"],
                ]
                .into_iter()
                .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()))
                .unwrap_or("API Error");
                let count = row["retryAttempt"]
                    .as_u64()
                    .zip(row["maxRetries"].as_u64())
                    .map_or(String::new(), |(n, max)| format!(" · {n}/{max}"));
                self.mark(at, Tone::Retry, &format!("{text}{count}"));
            }
            "informational" | "model_refusal_fallback" => self.mark(at, Tone::Notice, content),
            // 离开一阵后 CLI 写的回顾，末尾带一句如何关闭的说明。
            "away_summary" => {
                let text = content.trim_end();
                let text = text
                    .strip_suffix("(disable recaps in /config)")
                    .or_else(|| text.strip_suffix("(turn off recaps in /config)"))
                    .unwrap_or(text);
                self.mark(at, Tone::Notice, text);
            }
            // 每轮结束都会写；答复没带停止原因时靠它收尾。还有后台任务时这一轮并未结束。
            "turn_duration"
                if ["pendingBackgroundAgentCount", "pendingWorkflowCount"]
                    .iter()
                    .all(|key| row[*key].as_u64().unwrap_or(0) == 0) =>
            {
                self.settle()
            }
            "model_refusal_no_fallback" => {
                self.mark(at, Tone::Error, content);
                self.progress = Progress::Idle;
            }
            "local_command" => match typed(content) {
                Typed::Local(text) => self.local(at, &text),
                Typed::Output(text) => self.output(at, &text),
                _ => {}
            },
            _ => {}
        }
    }

    fn codex(&mut self, session: &str, row: &Value) {
        let p = &row["payload"];
        let at = millis(&row["timestamp"]);
        match string(&row["type"]) {
            "session_meta" => {
                self.conflict |= p["id"].as_str().is_some_and(|id| id != session);
            }
            "turn_context" => {
                if let Some(model) = p["model"].as_str() {
                    self.model = Some(clean(model, 120));
                }
                self.effort = p["effort"].as_str().map(|s| clean(s, 24));
            }
            "response_item" => self.codex_response(at, p),
            "event_msg" => self.codex_event(at, p),
            _ => {}
        }
    }

    fn codex_response(&mut self, at: Option<i64>, p: &Value) {
        let id = string(&p["call_id"]);
        match string(&p["type"]) {
            "message" => {
                let text = readable(&p["content"]);
                match string(&p["role"]) {
                    "user" if !codex_context(&text) => {
                        let images = p["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|c| c["type"] == "input_image")
                            .count();
                        let text = text.trim();
                        if !text.is_empty() || images > 0 {
                            // 工作途中补充的一句由正在跑的这一轮接住。
                            let busy =
                                matches!(self.progress, Progress::Working | Progress::Thinking);
                            self.prompt(at, text, images, busy);
                        }
                    }
                    "assistant" => {
                        let last = p["phase"] == "final_answer";
                        self.reply(at, &text, last);
                    }
                    _ => {}
                }
            }
            "reasoning" => {
                let text = readable(&p["summary"]);
                self.thought(at, &text, None);
            }
            "function_call" | "custom_tool_call" => {
                let name = string(&p["name"]);
                let raw = p.get("arguments").unwrap_or(&p["input"]);
                let parsed = raw
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .filter(Value::is_object);
                if let Some(input) = &parsed {
                    self.planned(name.strip_prefix("functions.").unwrap_or(name), input);
                }
                let mut step = Step::new(name);
                describe(&mut step, name, parsed.as_ref().unwrap_or(raw));
                if name == "exec" {
                    step.command = clean(string(raw), 4000);
                    self.script = Some(id.to_owned());
                }
                self.call(at, id, step);
            }
            "local_shell_call" => {
                let mut step = Step::new("local_shell");
                step.command = argv(&p["action"]["command"]);
                self.call(at, id, step);
            }
            "web_search_call" => {
                let action = &p["action"];
                let mut step = Step::new("WebSearch");
                step.label = clean(
                    action["query"]
                        .as_str()
                        .or_else(|| action["url"].as_str())
                        .unwrap_or_default(),
                    MAX_LABEL,
                );
                step.failed = p["status"] == "failed";
                step.returned = true;
                step.end = at;
                self.call(at, string(&p["id"]), step);
            }
            "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
                let raw = readable(&p["output"]);
                let code = exit_code(&raw);
                let (output, cut) = tail(&raw);
                self.script.take_if(|script| script == id);
                self.returned(at, id, |step| {
                    if step.inner {
                        return;
                    }
                    if step.code.is_none() {
                        step.code = code;
                        step.failed |= code.is_some_and(|c| c != 0);
                    }
                    if step.output.is_empty() && step.diff.is_none() {
                        step.output = output;
                        step.output_cut = cut;
                    }
                });
            }
            _ => {}
        }
    }

    fn codex_event(&mut self, at: Option<i64>, p: &Value) {
        match string(&p["type"]) {
            "task_started" | "turn_started" => {
                if self.progress == Progress::Idle {
                    self.progress = Progress::Sent;
                }
            }
            "task_complete" | "turn_completed" => {
                if let Some(text) = p["error"]["message"].as_str().or(p["error"].as_str()) {
                    self.mark(at, Tone::Error, text);
                }
                self.settle();
            }
            "turn_aborted" => {
                match p["message"].as_str().filter(|s| !s.trim().is_empty()) {
                    Some(text) => self.mark(at, Tone::Notice, text),
                    None => self.mark(at, Tone::Stopped, ""),
                }
                self.progress = Progress::Idle;
            }
            "token_count" => {
                let info = &p["info"];
                if let Some(used) = info["last_token_usage"]["total_tokens"].as_u64() {
                    self.usage = Some(Usage {
                        used,
                        window: info["model_context_window"].as_u64().filter(|n| *n > 0),
                    });
                }
            }
            "error" => self.mark(at, Tone::Error, string(&p["message"])),
            "stream_error" => self.mark(at, Tone::Retry, string(&p["message"])),
            "warning" => self.mark(at, Tone::Notice, string(&p["message"])),
            "context_compacted" => self.mark(at, Tone::Compact, ""),
            "exec_command_end" => self.codex_command(at, string(&p["call_id"]), p),
            "patch_apply_end" => {
                self.codex_patch(at, string(&p["call_id"]), p, p["success"] == false)
            }
            "item_completed" => {
                let item = &p["item"];
                let id = string(&item["id"]);
                let failed = item["status"].as_str().is_some_and(|s| s != "completed");
                match string(&item["type"]) {
                    "CommandExecution" => self.codex_command(at, id, item),
                    "FileChange" => self.codex_patch(at, id, item, failed),
                    "ContextCompaction" => self.mark(at, Tone::Compact, ""),
                    "McpToolCall" => {
                        let name = format!(
                            "mcp__{}__{}",
                            string(&item["server"]),
                            string(&item["tool"])
                        );
                        let error = item["error"]["message"].as_str();
                        let (output, cut) =
                            tail(&error.map_or_else(
                                || readable(&item["result"]["content"]),
                                str::to_owned,
                            ));
                        self.completed(at, id, Step::new(&name), |step| {
                            step.failed = failed || error.is_some();
                            step.output = output;
                            step.output_cut = cut;
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// 只写在完成事件里的一步，补上调用再记结果。
    fn completed(&mut self, at: Option<i64>, id: &str, step: Step, apply: impl FnOnce(&mut Step)) {
        if id.is_empty() {
            return;
        }
        if !self.calls.contains_key(id) {
            // 外层脚本让位给它执行的第一条命令，不显示成两步。
            let outer = self.script.take();
            if let Some(outer) = outer
                && let Some(slot) = self.step_mut(&outer)
            {
                *slot = step;
                slot.inner = true;
                let key = self.calls[&outer];
                self.calls.insert(id.to_owned(), key);
            } else {
                self.call(at, id, step);
            }
        }
        self.returned(at, id, apply);
    }

    fn codex_command(&mut self, at: Option<i64>, id: &str, p: &Value) {
        let mut step = Step::new("exec_command");
        step.command = argv(&p["command"]);
        let output = ["aggregated_output", "formatted_output", "stdout"]
            .iter()
            .find_map(|k| p[*k].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or_default();
        let (output, cut) = tail(output);
        let code = p["exit_code"].as_i64();
        self.completed(at, id, step, |step| {
            step.code = code;
            step.failed = code.is_some_and(|c| c != 0);
            if !output.is_empty() {
                step.output = output;
                step.output_cut = cut;
            }
        });
    }

    fn codex_patch(&mut self, at: Option<i64>, id: &str, p: &Value, failed: bool) {
        let mut step = Step::new("apply_patch");
        let label = files_label(
            p["changes"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str)),
        );
        step.label.clone_from(&label);
        let diff = codex_diff(&p["changes"]).filter(|_| !failed);
        let (output, cut) = tail(&format!(
            "{}\n{}",
            string(&p["stderr"]),
            string(&p["stdout"])
        ));
        self.completed(at, id, step, |step| {
            step.failed = failed;
            if step.label.is_empty() {
                step.label = label;
            }
            if failed {
                step.diff = None;
                step.output = output;
                step.output_cut = cut;
            } else if diff.is_some() {
                step.diff = diff;
                step.output.clear();
            }
        });
    }
}

fn exit_code(raw: &str) -> Option<i64> {
    raw.lines().take(6).find_map(|line| {
        ["Process exited with code ", "Exit code: "]
            .iter()
            .find_map(|prefix| line.trim().strip_prefix(prefix))?
            .trim()
            .parse()
            .ok()
    })
}

#[cfg(test)]
mod tests;
