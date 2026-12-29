use super::*;
use serde_json::json;

const ID: &str = "12345678-1234-1234-1234-123456789abc";

fn log(tool: Tool, rows: &[Value]) -> Log {
    let mut log = Log::default();
    for row in rows {
        log.read(tool, ID, row.to_string().as_bytes());
    }
    log
}

fn step(log: &Log, index: usize) -> &Step {
    match &log.items[index].body {
        Body::Step(step) => step,
        _ => panic!("expected a step at {index}"),
    }
}

fn outline(log: &Log) -> Vec<String> {
    log.items
        .iter()
        .map(|item| match &item.body {
            Body::Prompt { text, inserted, .. } => {
                format!("{}{text}", if *inserted { "+" } else { ">" })
            }
            Body::Reply { text, last, .. } => format!("{}{text}", if *last { "=" } else { "~" }),
            Body::Thought { text, ms } => format!("?{text}{ms:?}"),
            Body::Step(step) => format!("${}", step.name),
            Body::Command { text, output } => format!("!{text}|{output}"),
            Body::Mark(tone, text) => format!("{tone:?}:{text}"),
        })
        .collect()
}

fn claude(content: Value, stop: &str) -> Value {
    json!({"type":"assistant","sessionId":ID,"timestamp":"2026-12-28T01:00:05Z","effort":"high",
        "message":{"role":"assistant","model":"claude-opus-5-6","stop_reason":stop,"content":content}})
}

fn typed_by_user(content: Value) -> Value {
    json!({"type":"user","sessionId":ID,"timestamp":"2026-12-28T01:00:00Z",
        "message":{"role":"user","content":content}})
}

#[test]
fn claude_turn_pairs_results_and_ends_on_the_native_stop_reason() {
    let log = log(
        Tool::Claude,
        &[
            typed_by_user(json!("改端口<system-reminder>内部</system-reminder>")),
            claude(
                json!([{"type":"thinking","thinking":"","signature":"x"}]),
                "tool_use",
            ),
            claude(json!([{"type":"text","text":"我先看配置"}]), "tool_use"),
            claude(
                json!([{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"src/a.rs"}}]),
                "tool_use",
            ),
            json!({"type":"user","sessionId":ID,"timestamp":"2026-12-28T01:00:07Z",
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"e1","content":"updated"}]},
                "toolUseResult":{"structuredPatch":[{"oldStart":3,"newStart":3,
                    "lines":[" a","-b","+c","+d","\\ No newline at end of file"]}]}}),
            claude(
                json!([{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"cargo test","description":"Run tests"}}]),
                "tool_use",
            ),
            json!({"type":"user","sessionId":ID,"timestamp":"2026-12-28T01:00:09Z",
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","is_error":true,
                    "content":[{"type":"text","text":"\u{1b}[31mfailed\u{1b}[0m"}]}]}}),
            claude(json!([{"type":"text","text":"**完成**"}]), "end_turn"),
        ],
    );
    assert_eq!(
        outline(&log),
        [">改端口", "~我先看配置", "$Edit", "$Bash", "=**完成**"]
    );
    let edit = step(&log, 2);
    let diff = edit.diff.as_ref().unwrap();
    assert_eq!((diff.added, diff.removed), (2, 1));
    assert_eq!(diff.lines, ["@-3 +3", " a", "-b", "+c", "+d"]);
    assert!(edit.returned && !edit.failed && edit.output.is_empty());
    let bash = step(&log, 3);
    assert_eq!(
        (bash.label.as_str(), bash.command.as_str()),
        ("Run tests", "cargo test")
    );
    assert!(bash.failed && bash.output == "failed");
    assert_eq!(log.progress, Progress::Idle);
    assert_eq!(log.model.as_deref(), Some("claude-opus-5-6"));
    assert_eq!(log.effort.as_deref(), Some("high"));
}

#[test]
fn a_command_that_already_answered_does_not_leave_the_turn_open() {
    let name = "<command-name>/effort</command-name>\n<command-args>low</command-args>";
    let done = "<local-command-stdout>Set effort level to low</local-command-stdout>";
    for local in [true, false] {
        let mut rows = [typed_by_user(json!(name)), typed_by_user(json!(done))];
        if local {
            rows.iter_mut()
                .for_each(|row| row["rowSource"] = json!("local"));
        }
        assert_eq!(log(Tool::Claude, &rows).progress, Progress::Idle, "{local}");
    }
    // 交给模型的命令没有自己的输出，仍要等回复。
    let init = typed_by_user(json!("<command-name>/init</command-name>"));
    assert_eq!(log(Tool::Claude, &[init]).progress, Progress::Sent);
}

#[test]
fn claude_rows_that_are_not_typed_by_the_user_are_told_apart() {
    let log = log(
        Tool::Claude,
        &[
            json!({"type":"user","isMeta":true,"message":{"role":"user","content":"注入"}}),
            json!({"type":"user","isSidechain":true,"message":{"role":"user","content":"子代理"}}),
            typed_by_user(json!("<bash-input>git status</bash-input>")),
            typed_by_user(json!(
                "<bash-stdout>clean</bash-stdout><bash-stderr></bash-stderr>"
            )),
            json!({"type":"user","rowSource":"local","message":{"role":"user",
                "content":"<command-name>/model</command-name><command-args>opus</command-args>"}}),
            typed_by_user(json!(
                "<command-name>/init</command-name><command-args></command-args>"
            )),
            claude(
                json!([{"type":"tool_use","id":"a","name":"Bash","input":{"command":"ls"}}]),
                "tool_use",
            ),
            json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"顺便看看"}}),
            typed_by_user(json!([{"type":"text","text":"[Request interrupted by user]"}])),
            json!({"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":152000}}),
            json!({"type":"system","subtype":"api_error","error":{"message":"overloaded"},"retryAttempt":1,"maxRetries":10}),
            json!({"type":"system","subtype":"api_error","error":{"message":"overloaded"},"retryAttempt":2,"maxRetries":10}),
            typed_by_user(json!(
                "<task-notification><summary>构建完成</summary></task-notification>"
            )),
        ],
    );
    assert_eq!(
        outline(&log),
        [
            "!! git status|clean",
            "!/model opus|",
            ">/init",
            "$Bash",
            "+顺便看看",
            "Stopped:",
            "Compact:152k tokens",
            "Retry:overloaded · 2/10",
            "Task:构建完成",
        ]
    );
    assert_eq!(log.sent, 4);
    assert_eq!(log.progress, Progress::Idle);
}

#[test]
fn a_failed_request_ends_the_turn_and_stays_visible() {
    let mut row = claude(
        json!([{"type":"text","text":"API Error: 529"}]),
        "stop_sequence",
    );
    row["message"]["model"] = json!("<synthetic>");
    row["isApiErrorMessage"] = json!(true);
    let log = log(Tool::Claude, &[typed_by_user(json!("你好")), row]);
    assert_eq!(outline(&log), [">你好", "Error:API Error: 529"]);
    assert_eq!(log.progress, Progress::Idle);
}

fn response(payload: Value) -> Value {
    json!({"type":"response_item","timestamp":"2026-12-28T01:00:00Z","payload":payload})
}

fn event(payload: Value) -> Value {
    json!({"type":"event_msg","timestamp":"2026-12-28T01:00:04Z","payload":payload})
}

fn said(role: &str, text: &str) -> Value {
    response(json!({"type":"message","role":role,"content":[{"type":"input_text","text":text}]}))
}

#[test]
fn codex_commands_keep_one_step_across_their_records() {
    let log = log(
        Tool::Codex,
        &[
            json!({"type":"session_meta","payload":{"id":ID}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6","effort":"high"}}),
            event(json!({"type":"task_started"})),
            said("user", "<environment_context>cwd</environment_context>"),
            said("user", "跑测试"),
            response(
                json!({"type":"reasoning","summary":[{"type":"summary_text","text":"想一想"}]}),
            ),
            response(
                json!({"type":"function_call","name":"exec_command","call_id":"c1",
                "arguments":"{\"cmd\":\"cargo test\"}"}),
            ),
            event(
                json!({"type":"item_completed","item":{"type":"CommandExecution","id":"c1",
                "command":["bash","-lc","cargo test"],"exit_code":101,"aggregated_output":"boom"}}),
            ),
            response(
                json!({"type":"function_call_output","call_id":"c1","output":"Exit code: 101\nboom"}),
            ),
            said("assistant", "没过"),
            event(json!({"type":"task_complete"})),
        ],
    );
    assert_eq!(
        outline(&log),
        [">跑测试", "?想一想None", "$exec_command", "=没过"]
    );
    let run = step(&log, 2);
    assert_eq!(run.command, "cargo test");
    assert_eq!((run.code, run.failed), (Some(101), true));
    assert_eq!(run.output, "boom");
    assert_eq!(log.progress, Progress::Idle);
    assert_eq!(log.effort.as_deref(), Some("high"));
}

#[test]
fn a_codex_script_gives_way_to_the_command_it_ran() {
    let ran = |id: &str, command: &str| {
        event(
            json!({"type":"item_completed","item":{"type":"CommandExecution","id":id,
            "command":["/bin/bash","-lc",command],"exit_code":0,"aggregated_output":command,"status":"completed"}}),
        )
    };
    let script = |id: &str| {
        response(json!({"type":"custom_tool_call","name":"exec","call_id":id,
            "input":"await tools.exec_command({cmd:\"ls\"})"}))
    };
    let done = |id: &str| {
        response(json!({"type":"custom_tool_call_output","call_id":id,
            "output":[{"type":"input_text","text":"wrapper"}]}))
    };
    let running = log(Tool::Codex, &[script("o1")]);
    assert!(step(&running, 0).command.contains("exec_command"));
    let log = log(
        Tool::Codex,
        &[
            script("o1"),
            ran("i1", "ls"),
            ran("i2", "pwd"),
            done("o1"),
            script("o2"),
            done("o2"),
            ran("i3", "date"),
        ],
    );
    let shown: Vec<_> = (0..log.items.len())
        .map(|i| {
            (
                step(&log, i).command.as_str(),
                step(&log, i).output.as_str(),
            )
        })
        .collect();
    assert_eq!(shown[0], ("ls", "ls"));
    assert_eq!(shown[1], ("pwd", "pwd"));
    assert_eq!(shown[2].1, "wrapper");
    assert_eq!(shown[3], ("date", "date"));
    assert_eq!(shown.len(), 4);
}

#[test]
fn turn_duration_settles_a_reply_without_a_stop_reason() {
    let mut open = claude(json!([{"type":"text","text":"好了"}]), "");
    open["message"]["stop_reason"] = Value::Null;
    let waiting =
        json!({"type":"system","subtype":"turn_duration","pendingBackgroundAgentCount":1});
    let ended = json!({"type":"system","subtype":"turn_duration","durationMs":900});
    let rows = [typed_by_user(json!("一")), open, waiting];
    assert_eq!(outline(&log(Tool::Claude, &rows)), [">一", "~好了"]);
    let rows = [
        rows[0].clone(),
        rows[1].clone(),
        ended,
        json!({"type":"system","subtype":"away_summary","content":"在改端口。 (disable recaps in /config)"}),
    ];
    let log = log(Tool::Claude, &rows);
    assert_eq!(outline(&log), [">一", "=好了", "Notice:在改端口。"]);
    assert_eq!(log.progress, Progress::Idle);
}

#[test]
fn codex_patches_show_files_and_line_counts() {
    let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@ fn main\n-old\n+new\n*** Add File: b.txt\n+hi\n*** End Patch";
    let log = log(
        Tool::Codex,
        &[
            response(
                json!({"type":"custom_tool_call","name":"apply_patch","call_id":"p1","input":patch}),
            ),
            event(
                json!({"type":"patch_apply_end","call_id":"p1","success":true,"changes":{
                "src/a.rs":{"type":"update","unified_diff":"@@ -1 +1 @@\n-old\n+new"},
                "b.txt":{"type":"add","content":"hi\n"}}}),
            ),
            event(
                json!({"type":"item_completed","item":{"type":"FileChange","id":"p2","status":"failed",
                "stderr":"no match","changes":{"c.rs":{"type":"update","unified_diff":"@@ -1 +1 @@\n-a\n+b"}}}}),
            ),
        ],
    );
    let done = step(&log, 0);
    assert_eq!(done.label, "src/a.rs +1");
    let diff = done.diff.as_ref().unwrap();
    assert_eq!((diff.added, diff.removed), (2, 1));
    let failed = step(&log, 1);
    assert!(failed.failed && failed.diff.is_none() && failed.output == "no match");
}

#[test]
fn a_message_sent_while_codex_works_joins_the_running_turn() {
    let log = log(
        Tool::Codex,
        &[
            said("user", "一"),
            response(
                json!({"type":"function_call","name":"exec_command","call_id":"c","arguments":"{\"cmd\":\"ls\"}"}),
            ),
            said("user", "二"),
            event(json!({"type":"turn_aborted","reason":"interrupted"})),
        ],
    );
    assert_eq!(outline(&log), [">一", "$exec_command", "+二", "Stopped:"]);
    assert_eq!(log.progress, Progress::Idle);
}

#[test]
fn foreign_sessions_are_flagged() {
    let mut row = typed_by_user(json!("你好"));
    row["sessionId"] = json!("01234567-abcd-4321-8abc-000000000000");
    assert!(log(Tool::Claude, &[row]).conflicted());
    let meta = json!({"type":"session_meta","payload":{"id":"other"}});
    assert!(log(Tool::Codex, &[meta]).conflicted());
}

#[test]
fn trimming_drops_whole_turns_and_forgets_their_calls() {
    let mut log = Log::default();
    for n in 0..MAX_ITEMS / 2 + 20 {
        let id = format!("t{n}");
        for row in [
            typed_by_user(json!(format!("{n}"))),
            claude(
                json!([{"type":"tool_use","id":id,"name":"Bash","input":{"command":"ls"}}]),
                "tool_use",
            ),
        ] {
            log.read(Tool::Claude, ID, row.to_string().as_bytes());
        }
    }
    log.trim();
    assert!(log.items.len() <= MAX_ITEMS && log.limited);
    assert!(matches!(log.items[0].body, Body::Prompt { .. }));
    assert!(!log.calls.contains_key("t0"));
    assert_eq!(log.calls.len(), log.items.len() / 2);
}

#[test]
fn long_output_keeps_its_end_on_a_character_boundary() {
    let (text, cut) = tail(&format!("{}结尾", "头".repeat(5000)));
    assert!(cut && text.ends_with("结尾") && text.len() <= MAX_OUTPUT + 16);
    assert_eq!(exit_code("Chunk\nProcess exited with code 3\n"), Some(3));
    assert_eq!(exit_code("fine"), None);
}

#[test]
fn task_lists_follow_every_way_the_clis_write_them() {
    let shown = |log: &Log| -> Vec<(String, State)> {
        log.tasks
            .iter()
            .map(|t| (t.text.clone(), t.state))
            .collect()
    };
    let call = |name: &str, input: Value| {
        claude(
            json!([{"type":"tool_use","id":name,"name":name,"input":input}]),
            "tool_use",
        )
    };
    let mut rows = vec![
        typed_by_user(json!("开始")),
        call(
            "TodoWrite",
            json!({"todos":[{"content":"甲","status":"completed"},{"content":"乙","status":"in_progress"}]}),
        ),
    ];
    assert_eq!(
        shown(&log(Tool::Claude, &rows)),
        [("甲".into(), State::Done), ("乙".into(), State::Active)]
    );
    rows[1] = json!({"type":"user","sessionId":ID,"message":{"role":"user","content":[]},
        "toolUseResult":{"task":{"id":"7","subject":"丙"}}});
    rows.push(call(
        "TaskUpdate",
        json!({"taskId":"7","status":"in_progress"}),
    ));
    assert_eq!(
        shown(&log(Tool::Claude, &rows)),
        [("丙".into(), State::Active)]
    );
    // 没做完的留到下一轮，全部做完后才收起。
    rows.push(typed_by_user(json!("继续")));
    assert_eq!(log(Tool::Claude, &rows).tasks.len(), 1);
    rows.push(call(
        "TaskUpdate",
        json!({"taskId":"7","status":"completed"}),
    ));
    rows.push(typed_by_user(json!("再来")));
    assert!(log(Tool::Claude, &rows).tasks.is_empty());
    let codex = log(
        Tool::Codex,
        &[response(
            json!({"type":"function_call","name":"update_plan","call_id":"p",
            "arguments":"{\"plan\":[{\"step\":\"丁\",\"status\":\"pending\"}]}"}),
        )],
    );
    assert_eq!(shown(&codex), [("丁".into(), State::Waiting)]);
}

#[test]
fn model_names_read_like_the_cli_shows_them() {
    for (raw, label) in [
        ("claude-opus-5-6", "Opus 5.6"),
        ("claude-sonnet-5-6-20261001", "Sonnet 5.6"),
        ("api/claude-haiku-5-5[1m]", "Haiku 5.5"),
        ("gpt-6-codex", "GPT-6 Codex"),
        ("gpt-6.3-astra", "GPT-6.3 Astra"),
    ] {
        assert_eq!(model_label(raw), label);
    }
}
