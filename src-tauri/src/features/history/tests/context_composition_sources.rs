use super::super::context_composition::{load_context_composition, load_opencode_composition, HistoryContextComposition};
use super::context_composition::{assert_exact_total, tokens, write_log};
use super::*;
use serde_json::{json, Value};

// 约 count 千估算 Token 的文本。
fn text(count: usize) -> String {
    "x".repeat(count * 3600)
}

// 返回分类下某个固定键或名称的 Token；不存在时为 0。
fn item(result: &HistoryContextComposition, kind: &str, name: &str) -> u64 {
    let segment = result.segments.iter().find(|segment| segment.kind == kind);
    let entry = segment.and_then(|segment| segment.items.iter().find(|item| item.key == Some(name) || item.label == name));
    entry.map_or(0, |item| item.tokens)
}

fn assert_near(actual: u64, expected: u64) {
    assert!(actual.abs_diff(expected) <= expected / 20 + 30, "actual={actual} expected={expected}");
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
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("rollout.jsonl");
    let mut records = codex_opening();
    records.extend([
        codex_item(json!({ "type": "reasoning", "encrypted_content": "e".repeat(9000) })),
        codex_item(json!({ "type": "function_call", "call_id": "k1", "name": "shell", "arguments": "{}" })),
        codex_item(json!({ "type": "function_call_output", "call_id": "k1", "output": text(4) })),
        codex_usage(6600, 1000, 1000),
        codex_usage(6600, 1000, 1000),
    ]);
    write_log(&file, &records);
    let first = load_context_composition("codex", &file).unwrap();
    assert_eq!((first.coverage, first.model.as_deref()), ("partial", Some("gpt-test")));
    assert_exact_total(&first, 7600);
    assert_eq!(tokens(&first, "toolResults"), 0);
    assert_near(item(&first, "conversation", "thinking"), 1000);
    assert_near(item(&first, "memory", "AGENTS.md"), 800);
    assert_near(tokens(&first, "inferred"), 4000);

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
    let grown = load_context_composition("codex", &file).unwrap();
    assert_exact_total(&grown, 13_610);
    assert_near(item(&grown, "files", "src/a.rs"), 4000);
    assert_near(item(&grown, "toolResults", "mcp__docs__find"), 2000);
    assert_near(tokens(&grown, "inferred"), 4000);
}

#[test]
// Codex 压缩只替换历史，工具定义继续计入；回退丢弃对应轮次。
fn codex_keeps_definitions_across_compaction_and_applies_rollback() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("rollout.jsonl");
    let answer = || codex_item(json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "ok" }] }));
    let mut records = codex_opening();
    records.insert(2, codex_item(json!({ "type": "additional_tools", "tools": [
        { "type": "namespace", "name": "functions", "tools": [{ "name": "shell", "description": text(1) }] },
        { "type": "namespace", "name": "mcp__docs", "tools": [{ "name": "find", "description": text(1) }] }
    ] })));
    records.extend([answer(), codex_usage(4600, 0, 0), codex_message("user", "user.text", text(20)), answer(), codex_usage(24_600, 0, 0)]);
    records.push(json!({ "type": "compacted", "payload": { "message": "", "replacement_history": [
        codex_message("user", "agents_md.instructions", text(1))["payload"],
        codex_message("user", "compaction.summary", text(1))["payload"]
    ] } }));
    write_log(&file, &records);
    assert_exact_total(&load_context_composition("codex", &file).unwrap(), 24_600);

    records.extend([
        codex_usage(0, 0, 0),
        codex_message("user", "user.text", text(30)),
        json!({ "type": "event_msg", "payload": { "type": "thread_rolled_back", "num_turns": 1 } }),
        codex_message("user", "user.text", text(2)),
        answer(),
        codex_usage(6600, 0, 0),
    ]);
    write_log(&file, &records);
    let result = load_context_composition("codex", &file).unwrap();
    assert_eq!(result.coverage, "full");
    assert_exact_total(&result, 6600);
    assert_near(item(&result, "tools", "shell"), 1000);
    assert_near(item(&result, "mcp", "docs"), 1000);
    assert_near(item(&result, "conversation", "summary"), 1000);
    assert_near(item(&result, "conversation", "user"), 2000);
}

fn pi_entry(id: &str, parent: Value, message: Value) -> Value {
    json!({ "type": "message", "id": id, "parentId": parent, "timestamp": "2026-12-23T01:00:00Z", "message": message })
}

fn pi_assistant(id: &str, parent: &str, input: u64, content: Value) -> Value {
    pi_entry(id, json!(parent), json!({
        "role": "assistant", "model": "pi-test", "content": content,
        "usage": { "input": input, "cacheRead": 0, "cacheWrite": 0, "output": 500, "totalTokens": input + 500 }
    }))
}

#[test]
// Pi 按父链取内容：废弃分支、已移除条目和压缩前历史不计入，系统记录不受压缩影响。
fn pi_follows_branch_compaction_and_edits() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("pi.jsonl");
    let call = json!([{ "type": "toolCall", "id": "t1", "name": "read", "arguments": { "path": "src/a.rs" } }]);
    let result = |id: &str, parent: &str, count| pi_entry(id, json!(parent), json!({
        "role": "toolResult", "toolCallId": "t1", "toolName": "read", "content": [{ "type": "text", "text": text(count) }]
    }));
    let mut records = vec![
        json!({ "type": "session", "id": "p1" }),
        pi_entry("s", Value::Null, json!({
            "role": "system", "content": "", "sections": { "preamble": text(1), "project_context": text(1), "skills": text(1) },
            "toolsAdded": [{ "name": "read", "description": text(1), "parameters": {} }]
        })),
        pi_entry("u1", json!("s"), json!({ "role": "user", "content": [{ "type": "text", "text": "hi" }] })),
        pi_assistant("a1", "u1", 4000, call),
        result("r1", "a1", 5),
        pi_entry("old", json!("r1"), json!({ "role": "user", "content": text(50) })),
        pi_entry("u2", json!("r1"), json!({ "role": "user", "content": text(1) })),
        pi_assistant("a2", "u2", 10_000, json!([{ "type": "text", "text": "ok" }])),
        pi_assistant("failed", "a2", 0, json!([])),
    ];
    write_log(&file, &records);
    let before = load_context_composition("pi", &file).unwrap();
    assert_eq!(before.coverage, "full");
    assert_exact_total(&before, 10_000);
    assert_near(item(&before, "files", "src/a.rs"), 5000);
    assert_near(tokens(&before, "conversation"), 1000);

    records.extend([
        pi_entry("noise", json!("a2"), json!({ "role": "user", "content": text(40) })),
        json!({ "type": "context_edit", "id": "e1", "parentId": "noise", "targetId": "noise", "replacement": null }),
        json!({ "type": "compaction", "id": "k1", "parentId": "e1", "summary": text(2), "firstKeptEntryId": "u2" }),
        pi_entry("u3", json!("k1"), json!({ "role": "user", "content": text(1) })),
        pi_assistant("a3", "u3", 8000, json!([])),
    ]);
    write_log(&file, &records);
    let after = load_context_composition("pi", &file).unwrap();
    assert_exact_total(&after, 8000);
    assert_eq!(tokens(&after, "files"), 0);
    assert_near(item(&after, "conversation", "summary"), 2000);
    assert_near(item(&after, "conversation", "user"), 2000);
    assert_near(item(&after, "tools", "read"), 1000);
}

#[test]
// Pi 旧日志没有系统记录时标为推算；零用量会话视为没有请求。
fn pi_without_system_record_is_partial() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("pi.jsonl");
    let user = pi_entry("u1", Value::Null, json!({ "role": "user", "content": text(1) }));
    write_log(&file, &[user.clone(), pi_assistant("a1", "u1", 0, json!([]))]);
    assert_eq!(load_context_composition("pi", &file).unwrap().status, "noRequest");
    write_log(&file, &[user, pi_assistant("a1", "u1", 6000, json!([]))]);
    let result = load_context_composition("pi", &file).unwrap();
    assert_eq!((result.coverage, tokens(&result, "inferred")), ("partial", 5000));
}

#[test]
// Antigravity 优先读完整日志；压缩摘要要等用量骤降才替换历史。
fn antigravity_applies_checkpoint_only_after_usage_drops() {
    let dir = TempDir::new().unwrap();
    let logs = dir.path().join("brain/a1/.system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let file = logs.join("transcript.jsonl");
    write_log(&file, &[]);
    let full = logs.join("transcript_full.jsonl");
    let response = |input: u64, calls: Value| json!({
        "source": "MODEL", "type": "PLANNER_RESPONSE", "model": "gemini-test", "created_at": "2026-12-23T01:00:00Z",
        "input_tokens": input, "cache_read_tokens": 1000, "output_tokens": 5, "tool_calls": calls
    });
    let mut records = vec![
        json!({ "source": "USER_EXPLICIT", "type": "USER_INPUT", "content": text(1) }),
        response(10_000, json!([
            { "name": "run_command", "args": { "CommandLine": "ls" } },
            { "name": "read_file", "args": { "Path": "src/a.rs" } }
        ])),
        json!({ "source": "MODEL", "type": "GENERIC", "content": text(3) }),
        json!({ "source": "MODEL", "type": "GENERIC", "content": text(30) }),
        json!({ "source": "SYSTEM", "type": "CHECKPOINT", "content": text(2) }),
        response(43_000, json!([])),
    ];
    write_log(&full, &records);
    let before = load_context_composition("antigravity", &file).unwrap();
    assert_eq!((before.coverage, before.session_id.as_deref()), ("partial", Some("a1")));
    assert_exact_total(&before, 44_000);
    assert_near(item(&before, "toolResults", "run_command"), 3000);
    assert_near(item(&before, "files", "src/a.rs"), 30_000);
    assert_near(tokens(&before, "inferred"), 10_000);
    assert_eq!(item(&before, "conversation", "summary"), 0);

    records.push(json!({ "source": "USER_EXPLICIT", "type": "USER_INPUT", "content": text(1) }));
    records.push(response(12_000, json!([])));
    write_log(&full, &records);
    let after = load_context_composition("antigravity", &file).unwrap();
    assert_exact_total(&after, 13_000);
    assert_eq!(tokens(&after, "files"), 0);
    assert_near(item(&after, "conversation", "summary"), 2000);
    assert_near(item(&after, "conversation", "user"), 1000);
}

#[test]
// Grok 总量来自 signals.json；缺少该文件时视为没有请求。
fn grok_reads_chat_history_with_signal_totals() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("updates.jsonl");
    write_log(&file, &[]);
    assert_eq!(load_context_composition("grok", &file).unwrap().status, "noRequest");
    write_log(&dir.path().join("chat_history.jsonl"), &[
        json!({ "type": "system", "content": text(1) }),
        json!({ "type": "user", "content": [{ "type": "text", "text": text(2) }], "synthetic_reason": "project_instructions" }),
        json!({ "type": "user", "content": [{ "type": "text", "text": text(1) }], "prompt_index": 0 }),
        json!({ "type": "assistant", "content": "ok", "tool_calls": [{ "id": "t1", "name": "read_file", "arguments": "{\"target_file\":\"src/a.rs\"}" }] }),
        json!({ "type": "tool_result", "tool_call_id": "t1", "content": text(3) }),
        json!({ "type": "future_record", "content": text(9) }),
    ]);
    assert_eq!(load_context_composition("grok", &file).unwrap().status, "noRequest");
    write_text(&dir.path().join("signals.json"), r#"{"contextTokensUsed":12000,"primaryModelId":"grok-test"}"#);
    let result = load_context_composition("grok", &file).unwrap();
    assert_eq!((result.coverage, result.model.as_deref()), ("partial", Some("grok-test")));
    assert_exact_total(&result, 12_000);
    assert_near(tokens(&result, "memory"), 2000);
    assert_near(item(&result, "files", "src/a.rs"), 3000);
    assert_near(tokens(&result, "inferred"), 5000);
}

#[tokio::test]
// OpenCode 从数据库还原；已裁剪的工具输出只计提示语，压缩摘要替换之前的历史。
async fn opencode_reads_database_and_replaces_history_after_summary() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("opencode.db");
    let mut conn = open_opencode_test_database(&db_path).await;
    let usage = |input: u64| json!({ "input": input, "output": 9, "reasoning": 0, "cache": { "read": 1000, "write": 0 } });
    let assistant = |input: u64| json!({ "role": "assistant", "modelID": "m", "providerID": "p", "finish": "stop", "time": { "created": 1_790_000_000_000u64 }, "tokens": usage(input) });
    let read = |path: &str, compacted: Value| json!({ "type": "tool", "tool": "read", "callID": path, "state": {
        "status": "completed", "input": { "filePath": path }, "output": text(5), "time": { "compacted": compacted }
    } });
    let mut summary = assistant(19_000);
    summary["summary"] = json!(true);
    let messages = [
        (json!({ "role": "user" }), vec![json!({ "type": "text", "text": text(1) })]),
        (assistant(9000), vec![read("src/a.rs", Value::Null), read("src/b.rs", json!(1))]),
        (assistant(14_000), vec![json!({ "type": "text", "text": "ok" })]),
        (summary, vec![json!({ "type": "text", "text": text(2) })]),
        (json!({ "role": "user" }), vec![json!({ "type": "text", "text": text(1) })]),
        (assistant(11_000), vec![]),
    ];
    let mut results = Vec::new();
    for (position, (message, parts)) in messages.iter().enumerate() {
        let id = format!("m{position}");
        sqlx::query("INSERT INTO message(id, session_id, time_created, data) VALUES(?1, 'ses_a', ?2, ?3)")
            .bind(&id).bind(position as f64).bind(message.to_string()).execute(&mut conn).await.unwrap();
        for (order, part) in parts.iter().enumerate() {
            sqlx::query("INSERT INTO part(id, message_id, session_id, time_created, data) VALUES(?1, ?2, 'ses_a', ?3, ?4)")
                .bind(format!("{id}-{order}")).bind(&id).bind(order as f64).bind(part.to_string()).execute(&mut conn).await.unwrap();
        }
        results.push(load_opencode_composition(&db_path, "ses_a").await.unwrap());
    }
    assert_eq!(results[0].status, "noRequest");
    let grown = &results[2];
    assert_eq!((grown.coverage, grown.model.as_deref()), ("partial", Some("p/m")));
    assert_exact_total(grown, 15_000);
    assert_near(item(grown, "files", "src/a.rs"), 5000);
    assert!(item(grown, "files", "src/b.rs") < 50);
    let after = &results[5];
    assert_exact_total(after, 12_000);
    assert_eq!(tokens(after, "files"), 0);
    assert_near(item(after, "conversation", "summary"), 2000);
    assert_near(tokens(after, "inferred"), 9000);
}
