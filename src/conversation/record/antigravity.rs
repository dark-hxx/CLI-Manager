//! Antigravity CLI 的 `transcript_full.jsonl`：每个步骤做完才写一行，行里没有会话编号和目录。
//! 工具结果不带编号，按上一条回复里的调用顺序依次对应。
use super::{
    Action, Log, MAX_LABEL, Patch, Progress, Step, Tone, Usage, clean, describe, millis, plan,
    string, tagged, tail, task_list,
};
use serde_json::Value;
use std::borrow::Cow;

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

impl Log {
    pub(super) fn antigravity(&mut self, row: &Value) {
        let at = millis(&row["created_at"]);
        let content = string(&row["content"]);
        match string(&row["type"]) {
            "USER_INPUT" => {
                // 后面还附有时间、设置变化等给模型看的说明。
                let text = tagged(content, "USER_REQUEST").unwrap_or(content);
                let images = row["media"].as_array().map_or(0, Vec::len);
                self.waiting.clear();
                self.prompt(at, text, images, false);
            }
            "PLANNER_RESPONSE" => self.antigravity_reply(at, row, content),
            "GENERIC" => self.antigravity_result(at, row, content),
            "CHECKPOINT" => self.mark(at, Tone::Compact, ""),
            // 出错后 CLI 会自己重试，不代表这一轮结束。
            "ERROR_MESSAGE" if row["status"] != "RUNNING" => {
                let text = ["error", "message", "content"]
                    .iter()
                    .find_map(|key| row[*key].as_str().filter(|s| !s.trim().is_empty()));
                self.mark(at, Tone::Error, text.unwrap_or_default());
            }
            "SYSTEM_MESSAGE" => self.antigravity_system(at, content),
            _ => {}
        }
    }

    fn antigravity_reply(&mut self, at: Option<i64>, row: &Value, content: &str) {
        if let Some(raw) = row["model"].as_str().filter(|s| !s.is_empty()) {
            let (model, effort) = engine(raw);
            self.model = Some(clean(model, 120));
            self.effort = effort.map(str::to_owned);
        }
        let used: u64 = ["input_tokens", "cache_read_tokens", "output_tokens"]
            .iter()
            .filter_map(|key| row[*key].as_u64())
            .sum();
        if used > 0 {
            self.usage = Some(Usage { used, window: None });
        }
        if let Some(text) = row["thinking"].as_str() {
            self.thought(at, text, None);
        }
        let calls = row["tool_calls"].as_array().map_or(&[][..], Vec::as_slice);
        self.reply(at, content, calls.is_empty());
        self.waiting.clear();
        for (index, call) in calls.iter().take(64).enumerate() {
            let name = string(&call["name"]);
            let args = &call["args"];
            if name == "update_steps"
                && let Some(list) = task_list(&steps(args), &["title"])
            {
                self.tasks = list;
            }
            let id = format!("agy:{}:{index}", row["step_index"]);
            self.call(at, &id, step(name, args));
            self.waiting.push_back(id);
        }
        if row["status"] == "CANCELED" {
            self.mark(at, Tone::Stopped, "");
        }
        if calls.is_empty() || row["status"] == "CANCELED" {
            self.progress = Progress::Idle;
        }
    }

    fn antigravity_result(&mut self, at: Option<i64>, row: &Value, content: &str) {
        let Some(id) = self.waiting.pop_front() else {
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
            self.background.insert(task.clone(), id.clone());
        }
        let code = row["exit_code"].as_i64();
        self.returned(end.or(at), &id, |step| {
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
    fn antigravity_system(&mut self, at: Option<i64>, content: &str) {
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
            self.mark(at, Tone::Error, text);
        } else if let Some(text) = body.strip_prefix("[Notice]") {
            self.mark(at, Tone::Notice, text);
        } else if let Some((task, rest)) = body
            .strip_prefix("Task id \"")
            .and_then(|rest| rest.split_once('"'))
        {
            self.antigravity_task(at, task, rest.trim());
        }
    }

    fn antigravity_task(&mut self, at: Option<i64>, task: &str, text: &str) {
        let Some(id) = self.background.remove(task) else {
            return;
        };
        let Some((_, detail)) = text.split_once("finished with result:") else {
            // 取消等情况只说明一句。
            if let Some(step) = self.step_mut(&id) {
                let label = [&step.label, &step.command]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_default();
                let line = text.lines().next().unwrap_or_default();
                self.mark(at, Tone::Task, &format!("{label} · {line}"));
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
        if let Some(step) = self.step_mut(&id) {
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
        self.mark(at, Tone::Task, &format!("{label}{code}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        conversation::record::{Body, State, model_label},
        model::Tool,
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
}
