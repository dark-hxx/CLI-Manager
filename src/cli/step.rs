//! 工具调用整理成的一步：做什么、对什么做、结果与改动。
use super::{
    entry::{self, Block},
    picture::Picture,
    text::{clean, string},
};
use serde_json::Value;

pub(super) const MAX_LABEL: usize = 400;
const MAX_DIFF: usize = 160;
const MAX_COLUMNS: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Action {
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
pub(crate) struct Diff {
    pub(crate) added: usize,
    pub(crate) removed: usize,
    /// 每行首字符是 `+`、`-`、空格，或 `@` 开头的文件名与分段。
    pub(crate) lines: Vec<String>,
    pub(crate) cut: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Step {
    pub(crate) action: Action,
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) command: String,
    pub(crate) output: String,
    pub(crate) output_cut: bool,
    pub(crate) diff: Option<Diff>,
    /// 工具读到或生成的图片。
    pub(crate) pictures: Vec<Picture>,
    pub(crate) failed: bool,
    pub(crate) code: Option<i64>,
    pub(crate) end: Option<i64>,
    pub(crate) returned: bool,
    /// 原本是外层脚本，已换成它执行的那条命令。
    pub(super) inner: bool,
}

impl Step {
    pub(super) fn new(name: &str) -> Self {
        Self {
            action: action(name),
            name: tool_name(name),
            label: String::new(),
            command: String::new(),
            output: String::new(),
            output_cut: false,
            diff: None,
            pictures: Vec::new(),
            failed: false,
            code: None,
            end: None,
            returned: false,
            inner: false,
        }
    }

    pub(crate) fn detailed(&self) -> bool {
        !self.command.is_empty()
            || !self.output.is_empty()
            || self.diff.is_some()
            || !self.pictures.is_empty()
            || self.label.contains('\n')
    }
}

/// 工具结果里的图片。
pub(super) fn pictures(content: &Value) -> Vec<Picture> {
    let parts = entry::parts(content).iter();
    parts
        .filter_map(|part| match entry::block(part)? {
            Block::Image(part) => Some(Picture::part(part)),
            _ => None,
        })
        .collect()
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

pub(super) fn plan(list: &Value, keys: &[&str]) -> Option<String> {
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
pub(super) struct Patch(Diff);

impl Patch {
    pub(super) fn head(&mut self, text: &str) {
        self.show('@', text);
    }

    pub(super) fn line(&mut self, mark: char, text: &str) {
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
    pub(super) fn unified(&mut self, text: &str) {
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

    pub(super) fn finish(self) -> Option<Diff> {
        (self.0.added + self.0.removed > 0).then_some(self.0)
    }
}

pub(super) fn files_label<'a>(mut files: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = files.next() else {
        return String::new();
    };
    match files.count() {
        0 => clean(first, MAX_LABEL),
        more => format!("{} +{more}", clean(first, MAX_LABEL)),
    }
}

/// 由 shell 包装的命令只显示脚本本身。
pub(super) fn argv(v: &Value) -> String {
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
pub(super) fn describe(step: &mut Step, name: &str, input: &Value) {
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
