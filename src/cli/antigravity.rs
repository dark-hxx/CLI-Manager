//! Antigravity CLI 的 `transcript_full.jsonl`：每个步骤做完才写一行，行里没有会话编号和目录。
//! 工具结果不带编号，按上一条回复里的调用顺序依次对应。
use super::{
    Cli, Evidence, Recalled,
    log::{Log, Progress, Tone, Usage, task_list},
    picture::{self, Picture},
    screen::{
        Asking, Back, COMPACTING, Choice, Engine, MARKED, Menu, RULE, Screen, WriteIn,
        asking_prompt, menu,
    },
    step::{Action, MAX_LABEL, Patch, Step, describe, plan},
    text::{clean, millis, string, tagged, tail},
};
use crate::model::Tool;
use serde_json::Value;
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

pub(super) struct Antigravity;

impl Cli for Antigravity {
    fn tool(&self) -> Tool {
        Tool::Agy
    }

    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn record(&self, log: &mut Log, _session: &str, row: &Value) {
        record(log, row);
    }

    /// 每发一句，都在 `history.jsonl` 记下文字、目录、时刻与会话编号。
    fn evidence(&self) -> Evidence {
        Evidence::History
    }

    fn screen(&self, lines: &[String], _cursor: usize) -> Screen {
        screen(lines)
    }

    fn marks(&self) -> &'static [char] {
        &['>']
    }

    fn panel(&self) -> bool {
        true
    }

    fn commands(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[
            ("/compact", "压缩上下文", "Compact context"),
            ("/clear", "开始新会话", "New session"),
        ]
    }

    /// 收下后要等整轮结束。
    fn jumps(&self) -> bool {
        false
    }

    /// 不认 `@` 与单引号。
    fn quote(&self, path: String) -> String {
        format!("\"{path}\"")
    }

    /// 图片要与文字分开写入。
    fn pieces<'a>(&self, text: &'a str) -> Vec<&'a str> {
        picture::pieces(text)
    }

    fn attached(&self, piece: &str) -> bool {
        picture::attached(piece)
    }

    fn history(&self, root: &Path) -> Vec<PathBuf> {
        vec![
            root.join("history.jsonl"),
            root.join("antigravity-cli").join("history.jsonl"),
        ]
    }

    fn recalled(&self, row: &Value) -> Option<Recalled> {
        if row["type"] == "slash_command" {
            return None;
        }
        Some(Recalled {
            text: row["display"].as_str()?.to_owned(),
            place: Some(row["workspace"].as_str()?.to_owned()),
            pasted: Vec::new(),
        })
    }
}

/// 模型代号末尾带着思考强度，例如 `gemini-4-neon-high`。
const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

fn engine(raw: &str) -> (&str, Option<&str>) {
    raw.rsplit_once('-')
        .filter(|(_, effort)| EFFORTS.contains(effort))
        .map_or((raw, None), |(model, effort)| (model, Some(effort)))
}

/// 清单有时是一段 JSON 文字。
fn steps(args: &Value) -> Cow<'_, Value> {
    args["steps"]
        .as_str()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .map_or(Cow::Borrowed(&args["steps"]), Cow::Owned)
}

/// 只留真正改动的行，前后相同的部分不重复显示。
fn replace(patch: &mut Patch, old: &str, new: &str) {
    let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..], &new[head..]);
    let foot = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    for line in &old[..old.len() - foot] {
        patch.line('-', line);
    }
    for line in &new[..new.len() - foot] {
        patch.line('+', line);
    }
}

fn step(name: &str, args: &Value) -> Step {
    let mut step = Step::new(name);
    match name {
        "run_command" => {
            step.command = clean(string(&args["CommandLine"]), 4000);
            step.label = clean(string(&args["toolSummary"]), MAX_LABEL);
        }
        "read_file" | "edit_file" | "write_file" => {
            step.label = clean(string(&args["Path"]), MAX_LABEL);
            let mut patch = Patch::default();
            if name == "write_file" {
                replace(&mut patch, "", string(&args["Content"]));
            }
            let many = args["Edits"].as_array().map_or(&[][..], Vec::as_slice);
            for edit in std::iter::once(args).chain(many) {
                if edit["Target"].is_string() || edit["Replacement"].is_string() {
                    replace(
                        &mut patch,
                        string(&edit["Target"]),
                        string(&edit["Replacement"]),
                    );
                }
            }
            step.diff = patch.finish();
        }
        "update_steps" => step.label = plan(&steps(args), &["title"]).unwrap_or_default(),
        _ => {
            describe(&mut step, name, args);
            if step.label.is_empty() {
                step.label = [
                    "Role",
                    "Description",
                    "Message",
                    "Prompt",
                    "Action",
                    "title",
                ]
                .iter()
                .find_map(|key| args[*key].as_str().filter(|s| !s.trim().is_empty()))
                .map(|s| clean(s, MAX_LABEL))
                .unwrap_or_default();
            }
        }
    }
    step
}

/// 结果开头写着起止时间，命令还会重复一次退出码。
fn result(raw: &str) -> (Option<i64>, &str) {
    let mut end = None;
    let mut rest = raw;
    while let Some((line, next)) = rest.split_once('\n') {
        if let Some(at) = line.strip_prefix("Completed At:") {
            end = millis(&Value::from(at.trim()));
        } else if !line.starts_with("Created At:") {
            break;
        }
        rest = next;
    }
    if let Some((line, next)) = rest.split_once('\n')
        && line.starts_with("Command exited with code")
    {
        let next = next.trim_start_matches(['\r', '\n']);
        rest = next.strip_prefix("Command output:").unwrap_or(next);
    }
    (end, rest.trim_matches(['\r', '\n']))
}

/// 附件的位置，写成路径或 `file://` 网址。
fn local(uri: &str) -> PathBuf {
    url::Url::parse(uri)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .unwrap_or_else(|| uri.into())
}

fn record(log: &mut Log, row: &Value) {
    let at = millis(&row["created_at"]);
    let content = string(&row["content"]);
    match string(&row["type"]) {
        "USER_INPUT" => {
            // 后面还附有时间、设置变化等给模型看的说明。
            let text = tagged(content, "USER_REQUEST").unwrap_or(content);
            let media = row["media"].as_array().into_iter().flatten();
            let pictures = media.map(|media| match media["uri"].as_str() {
                Some(uri) => Picture::file(local(uri), String::new()),
                None => Picture::data(string(&media["data"])),
            });
            log.waiting.clear();
            log.prompt(at, text, pictures.collect(), false);
        }
        "PLANNER_RESPONSE" => reply(log, at, row, content),
        "GENERIC" => returned(log, at, row, content),
        "CHECKPOINT" => log.mark(at, Tone::Compact, ""),
        // 出错后 CLI 会自己重试，不代表这一轮结束。
        "ERROR_MESSAGE" if row["status"] != "RUNNING" => {
            let text = ["error", "message", "content"]
                .iter()
                .find_map(|key| row[*key].as_str().filter(|s| !s.trim().is_empty()));
            log.mark(at, Tone::Error, text.unwrap_or_default());
        }
        "SYSTEM_MESSAGE" => system(log, at, content),
        _ => {}
    }
}

fn reply(log: &mut Log, at: Option<i64>, row: &Value, content: &str) {
    if let Some(raw) = row["model"].as_str().filter(|s| !s.is_empty()) {
        let (model, effort) = engine(raw);
        log.model = Some(clean(model, 120));
        log.effort = effort.map(str::to_owned);
    }
    let used: u64 = ["input_tokens", "cache_read_tokens", "output_tokens"]
        .iter()
        .filter_map(|key| row[*key].as_u64())
        .sum();
    if used > 0 {
        log.usage = Some(Usage { used, window: None });
    }
    if let Some(out) = row["output_tokens"].as_u64() {
        let step_key = row["step_index"].as_u64().map(|n| n.to_string());
        log.note_output(at, step_key.as_deref(), out);
    }
    if let Some(text) = row["thinking"].as_str() {
        log.thought(at, text, None);
    }
    let calls = row["tool_calls"].as_array().map_or(&[][..], Vec::as_slice);
    log.reply(at, content, calls.is_empty());
    log.waiting.clear();
    for (index, call) in calls.iter().take(64).enumerate() {
        let name = string(&call["name"]);
        let args = &call["args"];
        if name == "update_steps"
            && let Some(list) = task_list(&steps(args), &["title"])
        {
            log.tasks = list;
        }
        let id = format!("agy:{}:{index}", row["step_index"]);
        log.call(at, &id, step(name, args));
        log.waiting.push_back(id);
    }
    if row["status"] == "CANCELED" {
        log.mark(at, Tone::Stopped, "");
    }
    if calls.is_empty() || row["status"] == "CANCELED" {
        log.progress = Progress::Idle;
    }
}

fn returned(log: &mut Log, at: Option<i64>, row: &Value, content: &str) {
    let Some(id) = log.waiting.pop_front() else {
        return;
    };
    let (end, text) = result(content);
    let error = row["status"] == "ERROR";
    // 转入后台的命令先返回一个编号，结果以后由系统消息带来。
    let task = (row["status"] == "RUNNING")
        .then(|| text.lines().next()?.rsplit_once("task id: "))
        .flatten()
        .map(|(_, task)| task.trim().to_owned());
    if let Some(task) = &task {
        log.background.insert(task.clone(), id.clone());
    }
    let code = row["exit_code"].as_i64();
    log.returned(end.or(at), &id, |step| {
        step.code = code;
        step.failed = error || code.is_some_and(|code| code != 0);
        // 读取、编辑和清单的结果只是重复参数或文件内容。
        let quiet = matches!(step.action, Action::Edit | Action::Plan | Action::Read);
        if task.is_none() && (error || !quiet) {
            (step.output, step.output_cut) = tail(text);
        }
    });
}

/// 发给模型的系统消息里，只有这几种也该让用户知道。
fn system(log: &mut Log, at: Option<i64>, content: &str) {
    // 开头的说明文字里也提到这个标签，正文从单独一行的标签开始。
    let Some(body) = content
        .split_once("<SYSTEM_MESSAGE>\n")
        .and_then(|(_, rest)| rest.rsplit_once("</SYSTEM_MESSAGE>"))
        .map(|(body, _)| body.trim())
    else {
        return;
    };
    let body = match body.strip_prefix("[Message] ") {
        Some(rest) => rest.split_once(" content=").map_or("", |(_, text)| text),
        None => body,
    };
    if let Some(text) = body.strip_prefix("[Error]") {
        log.mark(at, Tone::Error, text);
    } else if let Some(text) = body.strip_prefix("[Notice]") {
        log.mark(at, Tone::Notice, text);
    } else if let Some((task, rest)) = body
        .strip_prefix("Task id \"")
        .and_then(|rest| rest.split_once('"'))
    {
        finished(log, at, task, rest.trim());
    }
}

fn finished(log: &mut Log, at: Option<i64>, task: &str, text: &str) {
    let Some(id) = log.background.remove(task) else {
        return;
    };
    let Some((_, detail)) = text.split_once("finished with result:") else {
        // 取消等情况只说明一句。
        if let Some(step) = log.step_mut(&id) {
            let label = [&step.label, &step.command]
                .into_iter()
                .find(|s| !s.is_empty())
                .cloned()
                .unwrap_or_default();
            let line = text.lines().next().unwrap_or_default();
            log.mark(at, Tone::Task, &format!("{label} · {line}"));
        }
        return;
    };
    let code = detail
        .lines()
        .find_map(|line| line.strip_prefix("Command exited with code "))
        .and_then(|s| s.trim_end_matches('.').parse::<i64>().ok());
    let output = detail
        .split_once("Command output:")
        .map_or("", |(_, output)| output);
    let output = output.rsplit_once("\nLog: ").map_or(output, |(s, _)| s);
    let mut label = String::new();
    if let Some(step) = log.step_mut(&id) {
        step.code = code;
        step.failed = code.is_some_and(|code| code != 0);
        step.end = at.or(step.end);
        (step.output, step.output_cut) = tail(output.trim_matches(['\r', '\n']));
        label = if step.label.is_empty() {
            clean(&step.command, 200)
        } else {
            step.label.clone()
        };
    }
    let code = code.map_or(String::new(), |code| format!(" · exit {code}"));
    log.mark(at, Tone::Task, &format!("{label}{code}"));
}

fn is_write_in(label: &str) -> bool {
    let text = label.trim().trim_end_matches(['.', '…']).trim();
    text.eq_ignore_ascii_case("write-in")
        || text.eq_ignore_ascii_case("other")
        || text.eq_ignore_ascii_case("type something")
        || text.eq_ignore_ascii_case("type something else")
        || text.eq_ignore_ascii_case("type your answer")
        || text.eq_ignore_ascii_case("type your own answer")
}

/// 审批与提问面板占用输入行，下方写着怎么选。选项的写法与其他 CLI 相同。
fn options(lines: &[String]) -> Option<Menu> {
    if let Some(menu) = panel(lines) {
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
        if is_write_in(&choice.label) {
            choice.write_in = Some(WriteIn::Enter);
            choice.checked = None;
        }
    }
    Some(menu)
}

/// `/model` 打开的面板：一列模型，下面一条强度滑杆。
fn panel(lines: &[String]) -> Option<Menu> {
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
            write_in: None,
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

/// 识别 Antigravity 的手动填写界面（如选择 `Write-in...` 后出现的 `Your answer:`）。
/// 忽略终端底部空白行，避免高窗口里看不到。
fn asking(lines: &[String], shown: &[&str], boxed: bool) -> Option<Asking> {
    if boxed {
        return None;
    }
    let is_submit_back = |line: &str| {
        line.contains("esc Back")
            && (line.contains("enter Submit")
                || line.contains("enter Next")
                || line.contains("enter Confirm")
                || line.contains("enter Continue"))
    };
    let submit_back = shown.iter().take(3).any(|line| is_submit_back(line));
    let answer_row = lines
        .iter()
        .rposition(|line| line.trim_start().starts_with("Your answer:"))
        .filter(|&row| {
            !lines[row + 1..].iter().any(|line| {
                let text = line.trim();
                RULE.is_match(text) || text.contains("↑/↓ Navigate")
            })
        });
    let anchor = answer_row
        .or_else(|| submit_back.then(|| lines.iter().rposition(|line| is_submit_back(line)))?)?;
    let (context, title, has_options) = asking_prompt(lines, anchor);
    Some(Asking {
        context,
        title,
        back: if submit_back || has_options {
            Back::Escape
        } else {
            Back::Cancel
        },
    })
}

/// 最底下一行：左边是当前能按的键，右边依次是审批模式、模型与强度。
/// 例：`? for shortcuts        plan · Gemini 4 Neon · high · 1 task(s) · /tasks`。
fn screen(lines: &[String]) -> Screen {
    let shown: Vec<&str> = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .take(16)
        .collect();
    let last = shown.first().copied().unwrap_or_default();
    // 上面紧挨着输入框的下边线，说明没有别的面板打开。
    let boxed = shown.get(1).is_some_and(|line| RULE.is_match(line));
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
    let asking = asking(lines, &shown, boxed);
    let menu = if asking.is_some() {
        None
    } else {
        options(lines)
    };
    let confirm = if boxed || asking.is_some() || menu.is_some() {
        None
    } else {
        super::screen::confirm(lines)
    };
    let completing = shown
        .iter()
        .any(|line| line.strip_prefix("> ").is_some_and(|s| s.starts_with('/')));
    let settled = menu.is_none() && confirm.is_none() && asking.is_none();
    let ready = settled && keys == "? for shortcuts";
    Screen {
        ready,
        // 输入行里有字时，左边的按键提示会消失。
        idle: ready || (settled && boxed && known && keys.is_empty()),
        busy: settled && !completing && (keys == "esc to cancel" || keys == HELD),
        compacting: shown.iter().any(|line| COMPACTING.is_match(line)),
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
        confirm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{
        log::{Body, State},
        models::model_label,
    };
    use serde_json::json;

    // 以下各行的字段与写法取自 agy 1.6.4 实际写出的记录。
    fn row(step: u64, kind: &str, fields: Value) -> Value {
        let mut row = json!({"step_index":step,"source":"MODEL","type":kind,"status":"DONE",
            "created_at":format!("2026-12-28T12:17:{:02}Z", 35 + step)});
        for (key, value) in fields.as_object().unwrap() {
            row[key] = value.clone();
        }
        row
    }

    fn user(step: u64, text: &str) -> Value {
        row(
            step,
            "USER_INPUT",
            json!({"content":format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-28T20:17:35+08:00.\n</ADDITIONAL_METADATA>\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection` from None to Gemini 4 Neon (High).\n</USER_SETTINGS_CHANGE>")}),
        )
    }

    fn done(text: &str) -> String {
        format!(
            "Created At: 2026-12-28T20:17:36+08:00\nCompleted At: 2026-12-28T20:17:46+08:00\n{text}"
        )
    }

    fn log(rows: &[Value]) -> Log {
        let mut log = Log::default();
        for row in rows {
            log.read(Tool::Agy, "ignored", row.to_string().as_bytes());
        }
        log
    }

    fn steps_of(log: &Log) -> Vec<&Step> {
        log.items
            .iter()
            .filter_map(|item| match &item.body {
                Body::Step(step) => Some(step),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_turn_pairs_results_in_call_order_and_ends_without_calls() {
        let rows = [
            user(0, "改端口"),
            row(
                1,
                "PLANNER_RESPONSE",
                json!({"model":"gemini-4-neon-high","input_tokens":21000,"cache_read_tokens":500,"output_tokens":80,
                    "thinking":"先看配置","content":"我先看看配置。","tool_calls":[
                    {"name":"update_steps","args":{"steps":[{"title":"看配置","status":"done"},{"title":"改端口","status":"in_progress"}]}},
                    {"name":"edit_file","args":{"Path":"/w/src/config.rs","Target":"a\nhost","Replacement":"a\nhost\nport"}},
                    {"name":"run_command","args":{"CommandLine":"cargo test","toolSummary":"Run tests","WaitMsBeforeAsync":500}}]}),
            ),
            row(2, "GENERIC", json!({"content":done("OK")})),
            row(
                3,
                "GENERIC",
                json!({"content":done("Made 1 replacement in /w/src/config.rs starting at line 1 (+1/-0 lines).")}),
            ),
            row(
                4,
                "GENERIC",
                json!({"exit_code":101,"content":done("Command exited with code 101.\n\nCommand output:\nfailed\r\n")}),
            ),
        ];
        let running = log(&rows);
        assert_eq!(running.progress, Progress::Working);
        assert_eq!(running.model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(running.effort.as_deref(), Some("high"));
        assert_eq!(running.usage.unwrap().used, 21_580);
        assert!(matches!(&running.items[0].body, Body::Prompt { text, .. } if text == "改端口"));
        assert_eq!(running.tasks.len(), 2);
        assert_eq!(running.tasks[0].state, State::Done);
        let steps = steps_of(&running);
        assert_eq!(steps[0].action, Action::Plan);
        assert!(steps[0].label.starts_with("1/2 · 改端口"));
        let diff = steps[1].diff.as_ref().unwrap();
        assert_eq!((diff.added, diff.removed), (1, 0));
        assert_eq!(diff.lines, ["+port"]);
        assert_eq!(
            (steps[2].label.as_str(), steps[2].command.as_str()),
            ("Run tests", "cargo test")
        );
        assert!(steps[2].failed && steps[2].returned);
        assert_eq!(
            (steps[2].code, steps[2].output.as_str()),
            (Some(101), "failed")
        );
        // 用时按结果里写的完成时间算，不是下一行的时间。
        assert_eq!(steps[2].end, millis(&json!("2026-12-28T12:17:46Z")));

        let mut rows = rows.to_vec();
        rows.push(row(
            5,
            "PLANNER_RESPONSE",
            json!({"model":"gemini-4-neon-high","content":"测试没过。"}),
        ));
        let ended = log(&rows);
        assert_eq!(ended.progress, Progress::Idle);
        let Body::Reply { last, by, .. } = &ended.items.last().unwrap().body else {
            panic!()
        };
        assert!(*last);
        assert_eq!(by.as_deref(), Some("Gemini 4 Neon · high"));
    }

    #[test]
    fn several_edits_and_errors_show_what_happened() {
        let log = log(&[
            user(0, "x"),
            row(
                1,
                "PLANNER_RESPONSE",
                json!({"tool_calls":[
                    {"name":"edit_file","args":{"Path":"a.rs","Edits":[{"Target":"b","Replacement":"c"},{"Target":"d\ne","Replacement":"d"}]}},
                    {"name":"write_file","args":{"Path":"b.rs","Content":"一\n二","Overwrite":false}},
                    {"name":"read_file","args":{"Path":"none.txt"}},
                    {"name":"ask_question","args":{"questions":[{"question":"用哪个？","options":["A","B"],"is_multi_select":false}]}}]}),
            ),
            row(2, "GENERIC", json!({"content":done("Applied 2 edits")})),
            row(3, "GENERIC", json!({"content":done("Created file.")})),
            row(
                4,
                "GENERIC",
                json!({"status":"ERROR","error":"file does not exist",
                    "content":done("Encountered error in step execution: file does not exist")}),
            ),
            row(5, "GENERIC", json!({"content":done("A1: B")})),
        ]);
        let steps = steps_of(&log);
        assert_eq!(steps[0].diff.as_ref().unwrap().lines, ["-b", "+c", "-e"]);
        assert_eq!(steps[1].diff.as_ref().unwrap().lines, ["+一", "+二"]);
        assert!(steps[1].output.is_empty());
        assert!(steps[2].failed && steps[2].output.contains("file does not exist"));
        assert_eq!(
            (steps[3].label.as_str(), steps[3].output.as_str()),
            ("用哪个？", "A1: B")
        );
    }

    #[test]
    fn a_background_command_gets_its_result_later() {
        let task = "e56daa82-507a-49b3-a6f6-f43407f6872a/task-2";
        let notice = |body: &str| {
            row(
                4,
                "SYSTEM_MESSAGE",
                json!({"source":"SYSTEM","content":format!("The following is a <SYSTEM_MESSAGE> not actually sent by the user.\n\n<SYSTEM_MESSAGE>\n{body}\n</SYSTEM_MESSAGE>")}),
            )
        };
        let rows = [
            user(0, "后台"),
            row(
                1,
                "PLANNER_RESPONSE",
                json!({"tool_calls":[{"name":"run_command","args":{"CommandLine":"sleep 3; echo done","toolSummary":"Long job"}}]}),
            ),
            row(
                2,
                "GENERIC",
                json!({"status":"RUNNING","content":format!("Created At: 2026-12-28T20:20:34+08:00\nTool is running as a background task with task id: {task}\nTask Description: sleep 3; echo done")}),
            ),
            row(3, "PLANNER_RESPONSE", json!({"content":"先等着。"})),
            notice("给模型看的说明"),
            notice(&format!(
                "[Message] timestamp=2026-12-28T12:20:39Z sender={task} priority=MESSAGE_PRIORITY_HIGH content=Task id \"{task}\" finished with result:\nDuration: 3s\nCommand exited with code 0.\n\nCommand output:\ndone\r\n\nLog: file:///x/task-2.log"
            )),
        ];
        let early = log(&rows[..4]);
        let step = steps_of(&early)[0];
        assert!(step.returned && step.output.is_empty() && step.code.is_none());
        assert_eq!(early.progress, Progress::Idle);
        let late = log(&rows);
        let step = steps_of(&late)[0];
        assert_eq!((step.output.as_str(), step.code), ("done", Some(0)));
        assert!(
            matches!(&late.items.last().unwrap().body, Body::Mark(Tone::Task, text) if text == "Long job · exit 0")
        );
        assert_eq!(late.items.len(), early.items.len() + 1);
    }

    #[test]
    fn interruptions_errors_and_compaction_are_marked() {
        let log = log(&[
            user(0, "x"),
            row(
                1,
                "PLANNER_RESPONSE",
                json!({"status":"CANCELED","thinking":"想到一半"}),
            ),
            row(2, "CHECKPOINT", json!({"content":"# Resuming"})),
            row(
                3,
                "ERROR_MESSAGE",
                json!({"error":"Individual quota reached"}),
            ),
        ]);
        let tones: Vec<_> = log
            .items
            .iter()
            .filter_map(|item| match &item.body {
                Body::Mark(tone, text) => Some((*tone, text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            tones,
            [
                (Tone::Stopped, ""),
                (Tone::Compact, ""),
                (Tone::Error, "Individual quota reached")
            ]
        );
        assert_eq!(log.progress, Progress::Idle);
    }

    #[test]
    fn model_codes_split_into_a_name_and_an_effort() {
        for (raw, name, effort) in [
            ("gemini-4-neon-xhigh", "Gemini 4 Neon", Some("xhigh")),
            ("gemini-3-8-flash", "Gemini 3.8 Flash", None),
            ("claude-opus-5-5-high", "Opus 5.5", Some("high")),
        ] {
            let (model, found) = engine(raw);
            assert_eq!((model_label(model).as_str(), found), (name, effort));
        }
    }

    #[test]
    fn each_picture_is_a_paste_of_its_own_except_for_claude() {
        let text = r#"看看 "C:\temp\a 1.png"  "/tmp/b.JPG" 这两张，还有 "src/logo.png""#;
        let parts = Antigravity.pieces(text);
        assert_eq!(
            parts,
            [
                "看看 ",
                r#""C:\temp\a 1.png""#,
                r#""/tmp/b.JPG""#,
                r#" 这两张，还有 "src/logo.png""#
            ]
        );
        let marks: Vec<_> = parts
            .iter()
            .map(|piece| Antigravity.attached(piece))
            .collect();
        assert_eq!(marks, [false, true, true, false]);
        let codex = crate::cli::adapter(Tool::Codex).unwrap();
        assert_eq!(codex.pieces(text), parts);
        // Claude Code 自己认得正文里的 `@路径`。
        let claude = crate::cli::adapter(Tool::Claude).unwrap();
        assert_eq!(claude.pieces(text), [text]);
        assert_eq!(Antigravity.pieces("你好"), ["你好"]);
    }
}
