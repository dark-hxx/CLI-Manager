//! Codex。记录是 `sessions/<日期>/rollout-*.jsonl`：正式内容在 `response_item`，过程在 `event_msg`，
//! 同一条消息两边常各写一份。
use super::{
    Cli, Evidence, Recalled,
    entry::{self, Block, Entry, Role},
    log::{Log, Progress, Tone, Usage},
    models::{Model, usable},
    picture::{self, Picture, is_picture},
    screen::{self, Asking, Back, Screen, WriteIn, re},
    step::{self, Diff, MAX_LABEL, Patch, Step, argv, describe, files_label},
    text::{clean, millis, readable, string, tail},
};
use crate::model::Tool;
use regex::Regex;
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path, sync::LazyLock};

const MAX_FILE: u64 = 8 * 1024 * 1024;
static FOOTER: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bfor shortcuts\b|\bfor agents\b|\bcontext left\b"));
static INPUT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[›»](?:\s+(?:Ask Codex to do anything|Message Codex))?$"));
/// 例：`GPT-6.3 Astra high · Standard · Context 0% used`。模型名里可能带有 `·`。
static ENGINE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(\S.{1,63}?)\s+(none|minimal|low|medium|high|xhigh|max|ultra|persistent)(?:\s+fast)?(?:\s+·.*)?$",
    )
});
/// 例：`<image name=[Image #1] path="…">`，后面跟着图片与 `</image>`。
static IMAGE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\s*(?:<image(?: name=(\[[^\]\n]{1,40}\]))?[^>\n]*>|</image>)\s*$"));
/// `request_user_input` 里可直接手动填写的选项。
static FREEFORM: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:type your own answer|type your answer|write your own answer|type something(?:\s+else)?(?:\.{1,3}|…)?|write-in(?:\.{1,3}|…)?|other(?:\.{1,3}|…)?|自定义输入|手动输入|手动填写|自己填写|输入其他内容)$",
    )
});
/// 选中后本身就是行内输入的选项（不需要先回车再展开独立框）。
static INLINE_FREEFORM: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:type your own answer|type your answer|write your own answer|type something(?:\s+else)?(?:\.{1,3}|…)?)$",
    )
});
static NONE_ABOVE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^none of the above\.?$"));
static NOTES_HINT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:notes?|tab|type|answer)\b"));
/// Codex `request_user_input` 处于文本输入态时的页脚或输入框占位。
static SUBMIT_HINT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)enter\s+(?:to\s+)?(?:submit|continue|confirm|next)|esc\s+to\s+(?:return|go\s+back|clear\s+notes)|tab\s+or\s+esc",
    )
});
static QUESTION_FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)enter\s+(?:to\s+)?submit|esc\s+to\s+(?:return|go\s+back|clear\s+notes)|tab\s+(?:to\s+add\s+notes|or\s+esc)",
    )
});
static ANSWER_BOX: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:type your answer(?:\s*\([^)]*\))?\.?|add notes(?:\s*\([^)]*\))?\.?|your answer:?|write your answer\.?|type your own answer\.?)$",
    )
});
static QUESTION_HEADER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^question\s+\d+/\d+\b"));

const INJECTED: [&str; 11] = [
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
];

pub(super) struct Codex;

impl Cli for Codex {
    fn tool(&self) -> Tool {
        Tool::Codex
    }

    fn name(&self) -> &'static str {
        "Codex"
    }

    fn record(&self, log: &mut Log, session: &str, row: &Value) {
        record(log, session, row);
    }

    fn entry<'a>(&self, row: &'a Value) -> Option<Entry<'a>> {
        let payload = &row["payload"];
        let kind = string(&payload["type"]);
        let alone = || Some(Entry::new(None, std::slice::from_ref(payload), payload));
        let copy = |role, content| {
            Some(Entry {
                echo: true,
                ..Entry::new(Some(role), entry::parts(content), payload)
            })
        };
        match (string(&row["type"]), kind) {
            // 子代理之间的来往，由子代理面板核对双方后再显示。
            ("response_item", "agent_message") => None,
            ("response_item", "message" | "") => {
                // 有的版本把消息再包一层。
                let message = if payload["message"].is_object() {
                    &payload["message"]
                } else {
                    payload
                };
                let role = match string(&message["role"]) {
                    "user" => Role::User,
                    "assistant" => Role::Assistant,
                    "developer" | "system" => Role::System,
                    _ => return None,
                };
                let parts = entry::parts(&message["content"]);
                Some(Entry::new(Some(role), parts, message))
            }
            (
                "response_item",
                "function_call"
                | "custom_tool_call"
                | "function_call_output"
                | "custom_tool_call_output"
                | "reasoning",
            ) => alone(),
            ("event_msg", "user_message")
                if payload["kind"].as_str().is_none_or(|kind| kind == "plain") =>
            {
                copy(Role::User, &payload["message"])
            }
            ("event_msg", "agent_message") => copy(Role::Assistant, &payload["message"]),
            ("event_msg", "item_completed") => {
                let item = &payload["item"];
                match string(&item["type"]) {
                    "UserMessage" => copy(Role::User, &item["content"]),
                    "AgentMessage" => copy(Role::Assistant, &item["content"]),
                    _ => None,
                }
            }
            ("event_msg", "patch_apply_end" | "error" | "turn_aborted") => alone(),
            ("turn_context", _) => Some(Entry {
                model: Some(payload["model"].as_str()?),
                ..Entry::new(None, &[], payload)
            }),
            _ => None,
        }
    }

    fn injected(&self) -> &'static [&'static str] {
        &INJECTED
    }

    fn evidence(&self) -> Evidence {
        Evidence::Records
    }

    fn screen(&self, lines: &[String], cursor: usize) -> Screen {
        let mut frame = screen::frame(lines, cursor);
        let ready = frame.empty(&INPUT, &FOOTER);
        if !ready {
            if let Some(asking) = asking(lines, cursor, &frame.shown) {
                frame.menu = None;
                frame.asking = Some(asking);
            } else if let Some(menu) = &mut frame.menu {
                let notes_footer = frame
                    .shown
                    .iter()
                    .take(3)
                    .any(|s| NOTES_HINT.is_match(s) || SUBMIT_HINT.is_match(s));
                let question = QUESTION_HEADER.is_match(&menu.title)
                    || QUESTION_HEADER.is_match(&menu.context);
                for choice in &mut menu.choices {
                    let label = choice.label.trim();
                    if FREEFORM.is_match(label)
                        || (NONE_ABOVE.is_match(label)
                            && (NOTES_HINT.is_match(&choice.note) || notes_footer || question))
                    {
                        choice.write_in = Some(WriteIn::Enter);
                        choice.checked = None;
                    }
                }
                if menu
                    .choices
                    .get(menu.selected)
                    .is_some_and(|choice| INLINE_FREEFORM.is_match(choice.label.trim()))
                {
                    let menu = frame.menu.take().expect("menu checked");
                    frame.asking = Some(Asking {
                        context: menu.context,
                        title: menu.title,
                        back: Back::Move(menu.selected > 0),
                    });
                }
            } else {
                frame.confirm = screen::confirm(lines);
            }
        }
        let engine = screen::engine(frame.below, &ENGINE);
        Screen {
            known: ready || engine.is_some(),
            signed: lines.iter().any(|line| line.contains("OpenAI Codex (v")),
            engine,
            ready,
            ..frame.screen()
        }
    }

    fn marks(&self) -> &'static [char] {
        &['›']
    }

    fn animates(&self) -> bool {
        true
    }

    fn process(&self, name: &str) -> bool {
        name == "codex" || name.starts_with("codex-")
    }

    fn models(&self, home: &Path) -> Vec<Model> {
        catalog(home)
    }

    fn switch_effort(&self, level: &str) -> String {
        format!("/model --reasoning={level}")
    }

    fn commands(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[
            ("/compact", "压缩上下文", "Compact context"),
            ("/new", "开始新会话", "New session"),
            ("/review", "审查改动", "Review changes"),
            ("/init", "生成 AGENTS.md", "Create AGENTS.md"),
        ]
    }

    /// 图片靠完整路径才会成为附件。
    fn relative(&self, path: &Path) -> bool {
        !is_picture(path)
    }

    fn quote(&self, path: String) -> String {
        if is_picture(Path::new(&path)) {
            format!("\"{path}\"")
        } else if path.chars().any(char::is_whitespace) && !path.contains('\'') {
            format!("'{path}'")
        } else {
            path
        }
    }

    /// 夹在文字里的图片路径它不当附件，要单独粘贴。
    fn pieces<'a>(&self, text: &'a str) -> Vec<&'a str> {
        picture::pieces(text)
    }

    fn attached(&self, piece: &str) -> bool {
        picture::attached(piece)
    }

    /// 不分项目，与终端里按上键看到的一致。
    fn recalled(&self, row: &Value) -> Option<Recalled> {
        Some(Recalled {
            text: row["text"].as_str()?.to_owned(),
            place: None,
            pasted: Vec::new(),
        })
    }
}

/// 识别 Codex `request_user_input` 正停在文本输入框（纯自由问答，或选择 `None of the above` / 按 Tab 展开的补充输入框）。
fn asking(lines: &[String], cursor: usize, shown: &[&str]) -> Option<Asking> {
    if shown
        .iter()
        .take(4)
        .any(|s| screen::INPUT_FOOTER.is_match(s) || screen::is_busy(s))
    {
        return None;
    }
    let hint_row = lines.iter().rposition(|line| {
        let text = screen::unbox(line).1;
        SUBMIT_HINT.is_match(text)
    })?;
    let tail_non_empty = lines[hint_row + 1..]
        .iter()
        .filter(|line| !line.trim().is_empty())
        .count();
    if tail_non_empty > 2 {
        return None;
    }
    let floor = hint_row.saturating_sub(14);
    // 1. 明确的输入框占位（如 `Type your answer`、`Add notes`、`Your answer:`）。
    let placeholder_row = (floor..hint_row).rev().find(|&row| {
        let text = screen::unbox(&lines[row]).1;
        let inner = text.trim_start_matches(['›', '»', ' ']);
        !screen::OPTION.is_match(text) && ANSWER_BOX.is_match(inner)
    });
    if let Some(anchor) = placeholder_row {
        let (context, title, has_options) = screen::asking_prompt(lines, anchor);
        return Some(Asking {
            context,
            title,
            back: if has_options {
                Back::Escape
            } else {
                Back::Cancel
            },
        });
    }
    // 2. 选项下方出现输入提示符 `›` 或光标已落进问答输入框（排除普通审批菜单的空行）。
    let has_question = (hint_row.saturating_sub(24)..hint_row)
        .any(|row| QUESTION_HEADER.is_match(screen::unbox(&lines[row]).1));
    let question_hint = QUESTION_FOOTER.is_match(screen::unbox(&lines[hint_row]).1);
    if let Some((_, last_opt)) = screen::options_above(lines, hint_row) {
        let between = last_opt + 1..hint_row;
        let has_prompt = between
            .clone()
            .any(|row| screen::unbox(&lines[row]).1.starts_with(['›', '»']));
        let cursor_in_box = (has_question || question_hint) && between.contains(&cursor);
        if has_prompt || cursor_in_box {
            let (context, title, _) = screen::asking_prompt(lines, last_opt + 1);
            return Some(Asking {
                context,
                title,
                back: Back::Escape,
            });
        }
        return None;
    }
    // 3. 无选项的纯自由回答问题（只有 `Question N/M` 与 `enter to submit` / `enter to next`）。
    if has_question {
        let (context, title, _) = screen::asking_prompt(lines, hint_row);
        return Some(Asking {
            context,
            title,
            back: Back::Cancel,
        });
    }
    None
}

fn read(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_FILE)
        .then(|| fs::read_to_string(path).ok())
        .flatten()
}

/// 自定义清单在前，其次是它自己缓存的。没有清单时返回空，由调用方改用它自己的选择菜单。
fn catalog(home: &Path) -> Vec<Model> {
    let config = read(&home.join("config.toml")).and_then(|text| text.parse::<toml::Table>().ok());
    let custom = config
        .as_ref()
        .and_then(|config| config.get("model_catalog_json")?.as_str())
        .map(|path| home.join(path.trim()));
    let mut seen = HashSet::new();
    custom
        .into_iter()
        .chain([home.join("models_cache.json")])
        .filter_map(|path| serde_json::from_str::<Value>(&read(&path)?).ok())
        .flat_map(|value| listed(&value))
        .filter(|model| seen.insert(model.id.clone()))
        .collect()
}

/// Parse a raw Codex `models_cache.json` payload without reading local disk.
pub(crate) fn parse_models_json(raw: &str) -> Vec<Model> {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    listed(&value)
        .into_iter()
        .filter(|model| seen.insert(model.id.clone()))
        .collect()
}

/// 只列 CLI 自己会放进选择菜单的，按它的优先顺序。
fn listed(value: &Value) -> Vec<Model> {
    let word = |value: &Value| {
        let text = value.as_str().map(str::trim).unwrap_or_default();
        text.chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>()
    };
    let mut models: Vec<(i64, Model)> = value["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| matches!(model["visibility"].as_str(), None | Some("list")))
        .filter_map(|model| {
            let id = word(&model["slug"]);
            let name = word(&model["display_name"]);
            let efforts = model["supported_reasoning_levels"].as_array();
            let efforts = efforts.into_iter().flatten().map(|l| word(&l["effort"]));
            let priority = model["priority"].as_i64().unwrap_or(i64::MAX);
            let model = Model {
                name: if name.is_empty() { id.clone() } else { name },
                note: word(&model["description"]),
                efforts: efforts.filter(|level| usable(level)).collect(),
                id,
            };
            usable(&model.id).then_some((priority, model))
        })
        .collect();
    models.sort_by_key(|(priority, _)| *priority);
    models.into_iter().map(|(_, model)| model).collect()
}

/// 用户行里由 CLI 写进去的说明，不是用户的话。
fn context(text: &str) -> bool {
    let text = text.trim_start();
    INJECTED.iter().any(|prefix| text.starts_with(prefix))
}

/// `changes` 以文件路径为键。
fn diff(changes: &Value) -> Option<Diff> {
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

fn record(log: &mut Log, session: &str, row: &Value) {
    let p = &row["payload"];
    let at = millis(&row["timestamp"]);
    match string(&row["type"]) {
        "session_meta" => {
            log.conflict |= p["id"].as_str().is_some_and(|id| id != session);
        }
        "turn_context" => {
            if let Some(model) = p["model"].as_str() {
                log.model = Some(clean(model, 120));
            }
            log.effort = p["effort"].as_str().map(|s| clean(s, 24));
        }
        "response_item" => response(log, at, p),
        "event_msg" => event(log, at, p),
        _ => {}
    }
}

fn response(log: &mut Log, at: Option<i64>, p: &Value) {
    let id = string(&p["call_id"]);
    match string(&p["type"]) {
        "message" => {
            let mut text = Vec::new();
            let mut pictures: Vec<Picture> = Vec::new();
            let mut mark = String::new();
            for part in entry::parts(&p["content"]) {
                match entry::block(part) {
                    // 图片前后各有一段标签，写明它在正文里的编号。
                    Some(Block::Text(tag)) if IMAGE.is_match(tag) => {
                        mark = IMAGE.captures(tag).map_or_else(String::new, |found| {
                            found.get(1).map_or("", |name| name.as_str()).to_owned()
                        });
                    }
                    // 新类型也带文字时照样显示，好过漏掉一段话。
                    Some(Block::Text(part) | Block::Unknown(part)) => text.push(part),
                    Some(Block::Image(part)) => pictures.push(Picture {
                        mention: std::mem::take(&mut mark),
                        ..Picture::part(part)
                    }),
                    _ => {}
                }
            }
            let text = text.join("\n");
            match string(&p["role"]) {
                "user" if !context(&text) => {
                    let text = text.trim();
                    // 没当成附件时，正文里还留着路径。
                    if pictures.is_empty() {
                        pictures = picture::quoted(text);
                    }
                    if !text.is_empty() || !pictures.is_empty() {
                        // 工作途中补充的一句由正在跑的这一轮接住。
                        let busy = matches!(log.progress, Progress::Working | Progress::Thinking);
                        log.prompt(at, text, pictures, busy);
                    }
                }
                "assistant" => {
                    let last = p["phase"] == "final_answer";
                    log.reply(at, &text, last);
                }
                _ => {}
            }
        }
        "reasoning" => {
            let text = readable(&p["summary"]);
            log.thought(at, &text, None);
        }
        "function_call" | "custom_tool_call" => {
            let Some(Block::Call { id, name, input }) = entry::block(p) else {
                return;
            };
            let parsed = input
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(Value::is_object);
            if let Some(input) = &parsed {
                log.planned(name.strip_prefix("functions.").unwrap_or(name), input);
            }
            let mut step = Step::new(name);
            describe(&mut step, name, parsed.as_ref().unwrap_or(input));
            if name == "exec" {
                step.command = clean(string(input), 4000);
                log.script = Some(id.to_owned());
            }
            log.call(at, id, step);
        }
        "local_shell_call" => {
            let mut step = Step::new("local_shell");
            step.command = argv(&p["action"]["command"]);
            log.call(at, id, step);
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
            log.call(at, string(&p["id"]), step);
        }
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let raw = readable(&p["output"]);
            let pictures = step::pictures(&p["output"]);
            let code = exit_code(&raw);
            let (output, cut) = tail(&raw);
            log.script.take_if(|script| script == id);
            log.returned(at, id, |step| {
                step.pictures = pictures;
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

fn event(log: &mut Log, at: Option<i64>, p: &Value) {
    match string(&p["type"]) {
        "task_started" | "turn_started" => {
            log.moved(at);
            if log.progress == Progress::Idle {
                log.progress = Progress::Sent;
            }
        }
        "task_complete" | "turn_completed" => {
            if let Some(text) = p["error"]["message"].as_str().or(p["error"].as_str()) {
                log.mark(at, Tone::Error, text);
            }
            log.settle();
        }
        "turn_aborted" => {
            match p["message"].as_str().filter(|s| !s.trim().is_empty()) {
                Some(text) => log.mark(at, Tone::Notice, text),
                None => log.mark(at, Tone::Stopped, ""),
            }
            log.progress = Progress::Idle;
        }
        "token_count" => {
            let info = &p["info"];
            if let Some(used) = info["last_token_usage"]["total_tokens"].as_u64() {
                log.usage = Some(Usage {
                    used,
                    window: info["model_context_window"].as_u64().filter(|n| *n > 0),
                });
            }
            log.note_total_output(
                at,
                info["total_token_usage"]["output_tokens"].as_u64(),
                info["last_token_usage"]["output_tokens"].as_u64(),
            );
        }
        "error" => log.mark(at, Tone::Error, string(&p["message"])),
        "stream_error" => log.mark(at, Tone::Retry, string(&p["message"])),
        "warning" => log.mark(at, Tone::Notice, string(&p["message"])),
        "context_compacted" => log.mark(at, Tone::Compact, ""),
        "exec_command_end" => command(log, at, string(&p["call_id"]), p),
        "patch_apply_end" => patch(log, at, string(&p["call_id"]), p, p["success"] == false),
        "item_completed" => {
            let item = &p["item"];
            let id = string(&item["id"]);
            let failed = item["status"].as_str().is_some_and(|s| s != "completed");
            match string(&item["type"]) {
                "CommandExecution" => command(log, at, id, item),
                "FileChange" => patch(log, at, id, item, failed),
                "ContextCompaction" => log.mark(at, Tone::Compact, ""),
                "McpToolCall" => {
                    let name = format!(
                        "mcp__{}__{}",
                        string(&item["server"]),
                        string(&item["tool"])
                    );
                    let error = item["error"]["message"].as_str();
                    let (output, cut) = tail(
                        &error.map_or_else(|| readable(&item["result"]["content"]), str::to_owned),
                    );
                    log.completed(at, id, Step::new(&name), |step| {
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

fn command(log: &mut Log, at: Option<i64>, id: &str, p: &Value) {
    let mut step = Step::new("exec_command");
    step.command = argv(&p["command"]);
    let output = ["aggregated_output", "formatted_output", "stdout"]
        .iter()
        .find_map(|k| p[*k].as_str().filter(|s| !s.trim().is_empty()))
        .unwrap_or_default();
    let (output, cut) = tail(output);
    let code = p["exit_code"].as_i64();
    log.completed(at, id, step, |step| {
        step.code = code;
        step.failed = code.is_some_and(|c| c != 0);
        if !output.is_empty() {
            step.output = output;
            step.output_cut = cut;
        }
    });
}

fn patch(log: &mut Log, at: Option<i64>, id: &str, p: &Value, failed: bool) {
    let mut step = Step::new("apply_patch");
    let label = files_label(
        p["changes"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().map(String::as_str)),
    );
    step.label.clone_from(&label);
    let diff = diff(&p["changes"]).filter(|_| !failed);
    let (output, cut) = tail(&format!(
        "{}\n{}",
        string(&p["stderr"]),
        string(&p["stdout"])
    ));
    log.completed(at, id, step, |step| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::models::current;
    use serde_json::json;

    #[test]
    fn the_codex_list_keeps_its_order_and_drops_what_it_hides() -> std::io::Result<()> {
        let home = tempfile::tempdir()?;
        assert!(catalog(home.path()).is_empty());
        fs::write(
            home.path().join("models_cache.json"),
            json!({"models":[
                {"slug":"gpt-6-luna","display_name":"GPT-6 Luna","priority":2,"visibility":"list"},
                {"slug":"secret","display_name":"X","priority":0,"visibility":"hide"},
                {"slug":"gpt-6.3-astra","display_name":"GPT-6.3 Astra","priority":1,"description":"最新",
                 "supported_reasoning_levels":[{"effort":"low"},{"effort":"high"},{"effort":"bad level"}]},
                {"slug":"has space","display_name":"Y"},{"display_name":"no slug"}
            ]})
            .to_string(),
        )?;
        fs::write(
            home.path().join("mine.json"),
            json!({"models":[{"slug":"gpt-6.3-astra","display_name":"GPT-6.3 Astra · 豆包API"}]})
                .to_string(),
        )?;
        let ids = |models: &[Model]| models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let models = catalog(home.path());
        assert_eq!(ids(&models), ["gpt-6.3-astra", "gpt-6-luna"]);
        assert_eq!(models[0].efforts, ["low", "high"]);
        // 自己指定的清单优先，同名的不重复。
        fs::write(
            home.path().join("config.toml"),
            "model_catalog_json='mine.json'\n",
        )?;
        let models = catalog(home.path());
        assert_eq!(ids(&models), ["gpt-6.3-astra", "gpt-6-luna"]);
        assert_eq!(models[0].name, "GPT-6.3 Astra · 豆包API");
        let found = current(&models, "GPT-6.3 Astra · 豆包API").unwrap();
        assert_eq!(found.id, "gpt-6.3-astra");
        assert_eq!(current(&models, "GPT-6 Luna").unwrap().id, "gpt-6-luna");
        assert!(current(&models, "别的").is_none());
        Ok(())
    }

    #[test]
    fn the_exit_code_is_read_from_the_first_lines() {
        assert_eq!(exit_code("Chunk\nProcess exited with code 3\n"), Some(3));
        assert_eq!(exit_code("fine"), None);
    }
}
