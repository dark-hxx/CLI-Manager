use super::*;
use serde_json::json;
use std::{fs::OpenOptions, io::Write, path::Path};

fn load(tool: Tool, path: &Path) -> Option<Arc<Composition>> {
    let mut log = CompositionLog::new(tool).unwrap();
    log.read(&mut File::open(path).unwrap(), &|| true).unwrap()
}

fn tokens(result: &Composition, kind: Kind) -> u64 {
    result
        .segments
        .iter()
        .find(|segment| segment.kind == kind)
        .map_or(0, |segment| segment.tokens)
}

// 返回分类下某个固定键或名称的 Token；不存在时为 0。
fn item(result: &Composition, kind: Kind, name: &str) -> u64 {
    let segment = result.segments.iter().find(|segment| segment.kind == kind);
    let entry = segment.and_then(|segment| {
        segment.items.iter().find(|item| match &item.label {
            Label::Key(key) => *key == name,
            Label::Text(text) => &**text == name,
        })
    });
    entry.map_or(0, |item| item.tokens)
}

// 构造带用量的助手记录；prompt 为该请求的真实输入总量。
fn assistant(uuid: &str, parent: &str, id: &str, prompt: u64, content: Value) -> Value {
    json!({
        "type": "assistant", "uuid": uuid, "parentUuid": parent, "sessionId": "s1",
        "timestamp": "2026-12-23T01:00:00Z",
        "message": {
            "id": id, "model": "claude-test", "content": content,
            "usage": { "input_tokens": 1, "cache_read_input_tokens": prompt - 1, "cache_creation_input_tokens": 0 }
        }
    })
}

fn user(uuid: &str, parent: Value, content: Value) -> Value {
    json!({ "type": "user", "uuid": uuid, "parentUuid": parent, "sessionId": "s1", "message": { "content": content } })
}

fn attachment(uuid: &str, parent: &str, body: Value) -> Value {
    json!({ "type": "attachment", "uuid": uuid, "parentUuid": parent, "attachment": body })
}

// 工具快照：内置工具与 MCP 工具描述等长，便于核对比例。
fn snapshot(uuid: &str, parent: &str) -> Value {
    attachment(
        uuid,
        parent,
        json!({
            "type": "prompt_snapshot", "systemPrompt": ["s".repeat(3600)],
            "tools": [
                { "name": "Read", "description": "r".repeat(3600), "schema": {} },
                { "name": "mcp__docs__find", "description": "m".repeat(3600), "schema": {} },
                { "name": "mcp__docs__open", "description": "m".repeat(3600), "schema": {} }
            ]
        }),
    )
}

fn write_log(path: &Path, records: &[Value]) {
    std::fs::write(
        path,
        records
            .iter()
            .map(|record| format!("{record}\n"))
            .collect::<String>(),
    )
    .unwrap();
}

fn assert_exact_total(result: &Composition, total: u64) {
    assert_eq!(result.total, total);
    assert_eq!(
        result
            .segments
            .iter()
            .map(|segment| segment.tokens)
            .sum::<u64>(),
        total
    );
}

// 首个请求约 4000 估算 Token，真实 8000，即固定系数约为 2。
fn opening() -> Vec<Value> {
    vec![
        user("u1", Value::Null, json!("hi")),
        assistant(
            "a1",
            "u1",
            "m1",
            8000,
            json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": { "file_path": "src/a.rs" } }]),
        ),
        snapshot("p1", "a1"),
    ]
}

#[test]
// 固定部分按首个请求校准，会话变长后不随之膨胀；分类之和等于真实总量。
fn keeps_fixed_parts_stable_while_the_conversation_grows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    write_log(&file, &records);
    let first = load(Tool::Claude, &file).unwrap();
    assert!(!first.partial);
    assert_exact_total(&first, 8000);
    let mcp = tokens(&first, Kind::Mcp);
    assert!((3900..=4100).contains(&mcp), "mcp={mcp}");

    records.push(user(
        "r1",
        json!("a1"),
        json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(36_000) }]),
    ));
    records.push(assistant(
        "a2",
        "r1",
        "m2",
        48_000,
        json!([{ "type": "text", "text": "ok" }]),
    ));
    write_log(&file, &records);
    let grown = load(Tool::Claude, &file).unwrap();
    assert_exact_total(&grown, 48_000);
    assert!(tokens(&grown, Kind::Mcp).abs_diff(mcp) <= 1);
    let files = grown
        .segments
        .iter()
        .find(|segment| segment.kind == Kind::Files)
        .unwrap();
    assert!(files.tokens > 39_000);
    assert_eq!(files.items[0].label, text_label("src/a.rs"));
    let docs = grown
        .segments
        .iter()
        .find(|segment| segment.kind == Kind::Mcp)
        .unwrap();
    assert_eq!(
        (
            docs.items.len(),
            docs.items[0].label.clone(),
            docs.items[0].count
        ),
        (1, text_label("docs"), 2)
    );
}

#[test]
// 回退后的废弃分支、子代理记录和无 uuid 的 API 影子记录都不计入。
fn ignores_abandoned_branches_sidechains_and_shadow_records() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    let mut sidechain = assistant(
        "side",
        "a1",
        "side",
        999_999,
        json!([{ "type": "text", "text": "x" }]),
    );
    sidechain["isSidechain"] = json!(true);
    records.push(user("old", json!("a1"), json!([{ "type": "image" }])));
    records.push(user("new", json!("a1"), json!("go")));
    records.push(assistant("a2", "new", "m2", 9000, json!([])));
    records.push(sidechain);
    records.push(json!({ "type": "api-request-blob", "message": { "content": "x".repeat(9000) } }));
    write_log(&file, &records);
    let result = load(Tool::Claude, &file).unwrap();
    assert_exact_total(&result, 9000);
    let conversation = result
        .segments
        .iter()
        .find(|segment| segment.kind == Kind::Conversation)
        .unwrap();
    assert!(
        conversation
            .items
            .iter()
            .all(|item| item.label != Label::Key("images"))
    );
}

#[test]
// 并行工具调用拆成多行时，父链未经过的兄弟行及其结果也要计入。
fn includes_parallel_tool_results_outside_the_parent_chain() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    records.push(assistant(
        "a1b",
        "a1",
        "m1",
        8000,
        json!([{ "type": "tool_use", "id": "t2", "name": "Bash", "input": {} }]),
    ));
    records.push(user(
        "r1",
        json!("a1"),
        json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(3600) }]),
    ));
    records.push(user(
        "r2",
        json!("a1b"),
        json!([{ "type": "tool_result", "tool_use_id": "t2", "content": "y".repeat(3600) }]),
    ));
    records.push(assistant("a2", "r2", "m2", 12_000, json!([])));
    write_log(&file, &records);
    let result = load(Tool::Claude, &file).unwrap();
    assert_exact_total(&result, 12_000);
    assert!(tokens(&result, Kind::Files).abs_diff(tokens(&result, Kind::ToolResults)) <= 1);
    assert!(tokens(&result, Kind::ToolResults) > 1500);
}

#[test]
// 压缩后只保留摘要与保留段，被丢弃的历史不再计入。
fn counts_only_retained_content_after_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    records.push(user(
        "dropped",
        json!("a1"),
        json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(90_000) }]),
    ));
    records.push(user("kept", json!("dropped"), json!([{ "type": "image" }])));
    records.push(json!({
        "type": "system", "subtype": "compact_boundary", "uuid": "b1", "parentUuid": null,
        "compactMetadata": {
            "preservedSegment": { "headUuid": "kept", "anchorUuid": "sum", "tailUuid": "kept" },
            "preservedMessages": { "anchorUuid": "sum", "uuids": ["kept"] }
        }
    }));
    let mut summary = user("sum", json!("b1"), json!("z".repeat(3600)));
    summary["isCompactSummary"] = json!(true);
    records.push(summary);
    // 压缩后的消息可能接在保留段末尾，也可能接在摘要之后，两种父链结果应一致。
    for parent in ["kept", "sum"] {
        let mut log = records.clone();
        log.push(user("next", json!(parent), json!("go")));
        log.push(assistant("a2", "next", "m2", 12_000, json!([])));
        write_log(&file, &log);
        let result = load(Tool::Claude, &file).unwrap();
        assert_exact_total(&result, 12_000);
        assert_eq!(tokens(&result, Kind::Files), 0, "parent={parent}");
        let conversation = result
            .segments
            .iter()
            .find(|segment| segment.kind == Kind::Conversation)
            .unwrap();
        for key in ["images", "summary"] {
            assert_eq!(
                conversation
                    .items
                    .iter()
                    .filter(|item| item.label == Label::Key(key))
                    .count(),
                1,
                "parent={parent}"
            );
        }
    }
}

#[test]
// 没有工具快照的日志把差额标为推算，不冒充完整数据。
fn marks_missing_tool_snapshot_as_inferred() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    write_log(
        &file,
        &[
            user("u1", Value::Null, json!("h".repeat(360))),
            assistant("a1", "u1", "m1", 8000, json!([])),
        ],
    );
    let result = load(Tool::Claude, &file).unwrap();
    assert!(result.partial);
    assert_exact_total(&result, 8000);
    assert_eq!(tokens(&result, Kind::Inferred), 7900);
}

#[test]
// 同一解析状态续读只消费完整行；日志被截断或改写后重新解析。
fn resumes_from_complete_lines_and_resets_after_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut log = CompositionLog::new(Tool::Claude).unwrap();
    let mut read = || log.read(&mut File::open(&file).unwrap(), &|| true).unwrap();
    write_log(&file, &[user("u1", Value::Null, json!("hi"))]);
    assert!(read().is_none());

    let line = format!("{}\n", assistant("a1", "u1", "m1", 5000, json!([])));
    let (head, tail) = line.split_at(40);
    let mut writer = OpenOptions::new().append(true).open(&file).unwrap();
    writer.write_all(head.as_bytes()).unwrap();
    assert!(read().is_none());
    writer.write_all(tail.as_bytes()).unwrap();
    let ready = read().unwrap();
    assert_exact_total(&ready, 5000);
    // 内容未变时直接复用结果。
    assert!(Arc::ptr_eq(&ready, &read().unwrap()));

    write_log(&file, &[user("u9", Value::Null, json!("reset"))]);
    assert!(read().is_none());
}

#[test]
fn rejects_unlinkable_sources_and_stops_when_no_longer_current() {
    assert!(CompositionLog::new(Tool::Pwsh).is_none());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s1.jsonl");
    write_log(&file, &opening());
    let mut log = CompositionLog::new(Tool::Claude).unwrap();
    assert!(
        log.read(&mut File::open(&file).unwrap(), &|| false)
            .is_err()
    );
    assert!(
        log.read(&mut File::open(&file).unwrap(), &|| true)
            .unwrap()
            .is_some()
    );
}

// 约 count 千估算 Token 的文本。
fn text(count: usize) -> String {
    "x".repeat(count * 3600)
}

fn assert_near(actual: u64, expected: u64) {
    assert!(
        actual.abs_diff(expected) <= expected / 20 + 30,
        "actual={actual} expected={expected}"
    );
}

fn codex_item(payload: Value) -> Value {
    json!({ "type": "response_item", "payload": payload })
}

fn codex_message(role: &str, kind: &str, body: String) -> Value {
    codex_item(json!({
        "type": "message", "role": role, "content": [{ "type": "input_text", "text": body }],
        "internal_chat_message_metadata_passthrough": { "content_item_kinds": [kind] }
    }))
}

fn codex_usage(input: u64, output: u64, reasoning: u64) -> Value {
    json!({ "type": "event_msg", "timestamp": "2026-12-23T01:00:00Z", "payload": { "type": "token_count", "info": {
        "last_token_usage": { "input_tokens": input, "output_tokens": output, "reasoning_output_tokens": reasoning, "total_tokens": input + output }
    } } })
}

// Codex 开场：系统提示词 0.8k、规则 0.8k、用户消息 1k。
fn codex_opening() -> Vec<Value> {
    vec![
        json!({ "type": "session_meta", "payload": { "id": "c1", "base_instructions": { "text": text(1) } } }),
        json!({ "type": "turn_context", "payload": { "model": "gpt-test" } }),
        codex_message("user", "agents_md.instructions", text(1)),
        codex_message("user", "user.text", text(1)),
    ]
}

#[test]
// Codex 总量含输出；请求之后写入的工具结果不计入，读取命令的结果归入文件。
fn codex_counts_output_and_excludes_later_tool_results() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rollout.jsonl");
    let mut records = codex_opening();
    records.extend([
        codex_item(json!({ "type": "reasoning", "encrypted_content": "e".repeat(9000) })),
        codex_item(
            json!({ "type": "function_call", "call_id": "k1", "name": "shell", "arguments": "{}" }),
        ),
        codex_item(json!({ "type": "function_call_output", "call_id": "k1", "output": text(4) })),
        codex_usage(6600, 1000, 1000),
        codex_usage(6600, 1000, 1000),
    ]);
    write_log(&file, &records);
    let first = load(Tool::Codex, &file).unwrap();
    assert!(first.partial);
    assert_exact_total(&first, 7600);
    assert_eq!(tokens(&first, Kind::ToolResults), 0);
    assert_near(item(&first, Kind::Conversation, "thinking"), 1000);
    assert_near(item(&first, Kind::Memory, "AGENTS.md"), 800);
    assert_near(tokens(&first, Kind::Inferred), 4000);

    records.extend([
        json!({ "type": "event_msg", "payload": { "type": "item_completed", "item": {
            "type": "CommandExecution", "id": "k1", "parsed_cmd": [{ "type": "read", "path": "src/a.rs" }]
        } } }),
        codex_item(json!({ "type": "function_call", "call_id": "k2", "name": "find", "namespace": "mcp__docs", "arguments": "{}" })),
        codex_item(json!({ "type": "function_call_output", "call_id": "k2", "output": text(2) })),
        codex_item(json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "ok" }] })),
        codex_usage(13_600, 10, 0),
    ]);
    write_log(&file, &records);
    let grown = load(Tool::Codex, &file).unwrap();
    assert_exact_total(&grown, 13_610);
    assert_near(item(&grown, Kind::Files, "src/a.rs"), 4000);
    assert_near(item(&grown, Kind::ToolResults, "mcp__docs__find"), 2000);
    assert_near(tokens(&grown, Kind::Inferred), 4000);
}

#[test]
// Codex 压缩只替换历史，工具定义继续计入；回退丢弃对应轮次。
fn codex_keeps_definitions_across_compaction_and_applies_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rollout.jsonl");
    let answer = || {
        codex_item(
            json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "ok" }] }),
        )
    };
    let mut records = codex_opening();
    records.insert(2, codex_item(json!({ "type": "additional_tools", "tools": [
        { "type": "namespace", "name": "functions", "tools": [{ "name": "shell", "description": text(1) }] },
        { "type": "namespace", "name": "mcp__docs", "tools": [{ "name": "find", "description": text(1) }] }
    ] })));
    records.extend([
        answer(),
        codex_usage(4600, 0, 0),
        codex_message("user", "user.text", text(20)),
        answer(),
        codex_usage(24_600, 0, 0),
    ]);
    records.push(
        json!({ "type": "compacted", "payload": { "message": "", "replacement_history": [
        codex_message("user", "agents_md.instructions", text(1))["payload"],
        codex_message("user", "compaction.summary", text(1))["payload"]
    ] } }),
    );
    write_log(&file, &records);
    assert_exact_total(&load(Tool::Codex, &file).unwrap(), 24_600);

    records.extend([
        codex_usage(0, 0, 0),
        codex_message("user", "user.text", text(30)),
        json!({ "type": "event_msg", "payload": { "type": "thread_rolled_back", "num_turns": 1 } }),
        codex_message("user", "user.text", text(2)),
        answer(),
        codex_usage(6600, 0, 0),
    ]);
    write_log(&file, &records);
    let result = load(Tool::Codex, &file).unwrap();
    assert!(!result.partial);
    assert_exact_total(&result, 6600);
    assert_near(item(&result, Kind::Tools, "shell"), 1000);
    assert_near(item(&result, Kind::Mcp, "docs"), 1000);
    assert_near(item(&result, Kind::Conversation, "summary"), 1000);
    assert_near(item(&result, Kind::Conversation, "user"), 2000);
}

#[test]
// Antigravity 无工具定义快照，差额归入推算；工具结果按顺序匹配文件、Skill 与 MCP 工具。
fn antigravity_splits_files_skills_tools_and_marks_inferred_fixed_overhead() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("transcript_full.jsonl");
    let records = vec![
        json!({
            "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
            "content": text(1), "media": [{ "mimeType": "image/png" }]
        }),
        json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "model": "gemini-4-neon-high", "input_tokens": 2500, "cache_read_tokens": 27_500, "output_tokens": 200,
            "thinking": text(1),
            "tool_calls": [
                { "name": "read_file", "args": { "Path": "F:/work/app/src/main.rs" } },
                { "name": "read_file", "args": { "Path": "C:/skills/find-docs/SKILL.md" } },
                { "name": "call_mcp_tool", "args": { "ServerName": "gitnexus", "ToolName": "query" } }
            ]
        }),
        // 同一 step_index 的重复快照刷新总量，不重复追加工具调用与思考内容。
        json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "model": "gemini-4-neon-high", "input_tokens": 2500, "cache_read_tokens": 27_500, "output_tokens": 260,
            "thinking": text(1),
            "tool_calls": [
                { "name": "read_file", "args": { "Path": "F:/work/app/src/main.rs" } }
            ]
        }),
        // RUNNING 中间状态不消费待匹配工具队列。
        json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "RUNNING",
            "content": "running..."
        }),
        json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "content": text(6)
        }),
        json!({
            "step_index": 3, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "content": text(3)
        }),
        json!({
            "step_index": 4, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "content": text(2)
        }),
        json!({
            "step_index": 5, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
            "content": text(1)
        }),
        json!({
            "step_index": 6, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "model": "gemini-4-neon-high", "input_tokens": 13_000, "cache_read_tokens": 30_000, "output_tokens": 100,
            "content": "done"
        }),
    ];
    write_log(&file, &records);
    let result = load(Tool::Agy, &file).unwrap();
    assert!(result.partial);
    assert_exact_total(&result, 43_000);
    assert_near(tokens(&result, Kind::Inferred), 27_500);
    assert_near(item(&result, Kind::Files, "F:/work/app/src/main.rs"), 6000);
    assert_near(item(&result, Kind::Skills, "find-docs"), 3000);
    assert_near(
        item(&result, Kind::ToolResults, "mcp__gitnexus__query"),
        2000,
    );
    assert_near(item(&result, Kind::System, "environment"), 1000);
    assert_near(item(&result, Kind::Conversation, "images"), 1500);
    assert_near(item(&result, Kind::Conversation, "thinking"), 1000);
}

#[test]
// Antigravity 可结合工作区规则与 Skills 清单进一步拆出固定开销，仍保持 partial 与总量一致。
fn antigravity_local_hints_split_workspace_rules_and_skill_listing_from_overhead() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("agy-root");
    let cwd = dir.path().join("workspace");
    std::fs::create_dir_all(cwd.join(".agents").join("rules")).unwrap();
    std::fs::create_dir_all(cwd.join(".agents").join("skills").join("demo-skill")).unwrap();
    std::fs::create_dir_all(root.join("builtin").join("skills").join("core-skill")).unwrap();
    std::fs::write(cwd.join("AGENTS.md"), text(3)).unwrap();
    std::fs::write(cwd.join(".agents").join("rules").join("extra.md"), text(1)).unwrap();
    std::fs::write(
        cwd.join(".agents")
            .join("skills")
            .join("demo-skill")
            .join("SKILL.md"),
        format!(
            "---\nname: demo-skill\ndescription: {}\n---\n{}",
            text(1),
            text(20)
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("builtin")
            .join("skills")
            .join("core-skill")
            .join("SKILL.md"),
        "---\nname: core-skill\ndescription: 简短说明\n---\nbody",
    )
    .unwrap();

    let file = dir.path().join("transcript_full.jsonl");
    write_log(
        &file,
        &[
            json!({
                "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
                "content": text(1)
            }),
            json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "model": "gemini-4-neon-high", "input_tokens": 30_000, "output_tokens": 50
            }),
        ],
    );
    let mut log = CompositionLog::new(Tool::Agy).unwrap();
    log.ensure_local_hints(&root, &cwd);
    let result = log
        .read(&mut File::open(&file).unwrap(), &|| true)
        .unwrap()
        .unwrap();
    assert!(result.partial);
    assert_exact_total(&result, 30_000);
    assert_near(item(&result, Kind::Memory, "AGENTS.md"), 3000);
    assert_near(item(&result, Kind::Memory, ".agents/rules/extra.md"), 1000);
    // Skills 清单只计 frontmatter，绝不把 20k 正文算进来。
    assert_near(item(&result, Kind::Skills, "skillListing"), 1040);
    assert_near(tokens(&result, Kind::Inferred), 23_960);

    // 日志重置（例如切换到 transcript_full.jsonl）后仍保留本地固定线索。
    write_log(
        &file,
        &[
            json!({
                "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
                "content": text(1)
            }),
            json!({
                "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
                "model": "gemini-4-neon-high", "input_tokens": 31_000, "output_tokens": 50
            }),
        ],
    );
    let reloaded = log
        .read(&mut File::open(&file).unwrap(), &|| true)
        .unwrap()
        .unwrap();
    assert_exact_total(&reloaded, 31_000);
    assert_near(item(&reloaded, Kind::Memory, "AGENTS.md"), 3000);
}
