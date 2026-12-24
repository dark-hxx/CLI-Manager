use super::super::context_composition::{load_context_composition, HistoryContextComposition};
use super::*;
use serde_json::{json, Value};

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
    attachment(uuid, parent, json!({
        "type": "prompt_snapshot", "systemPrompt": ["s".repeat(3600)],
        "tools": [
            { "name": "Read", "description": "r".repeat(3600), "schema": {} },
            { "name": "mcp__docs__find", "description": "m".repeat(3600), "schema": {} },
            { "name": "mcp__docs__open", "description": "m".repeat(3600), "schema": {} }
        ]
    }))
}

pub(super) fn write_log(path: &Path, records: &[Value]) {
    write_text(path, &records.iter().map(|record| format!("{record}\n")).collect::<String>());
}

pub(super) fn tokens(result: &HistoryContextComposition, kind: &str) -> u64 {
    result.segments.iter().find(|segment| segment.kind == kind).map_or(0, |segment| segment.tokens)
}

pub(super) fn assert_exact_total(result: &HistoryContextComposition, total: u64) {
    assert_eq!(result.total_tokens, total);
    assert_eq!(result.segments.iter().map(|segment| segment.tokens).sum::<u64>(), total);
}

// 首个请求约 4000 估算 Token，真实 8000，即固定系数约为 2。
fn opening() -> Vec<Value> {
    vec![
        user("u1", Value::Null, json!("hi")),
        assistant("a1", "u1", "m1", 8000, json!([{ "type": "tool_use", "id": "t1", "name": "Read", "input": { "file_path": "src/a.rs" } }])),
        snapshot("p1", "a1"),
    ]
}

#[test]
// 固定部分按首个请求校准，会话变长后不随之膨胀；分类之和等于真实总量。
fn keeps_fixed_parts_stable_while_the_conversation_grows() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    write_log(&file, &records);
    let first = load_context_composition("claude", &file).unwrap();
    assert_eq!((first.status, first.coverage), ("ready", "full"));
    assert_exact_total(&first, 8000);
    let mcp = tokens(&first, "mcp");
    assert!((3900..=4100).contains(&mcp), "mcp={mcp}");

    records.push(user("r1", json!("a1"), json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(36_000) }])));
    records.push(assistant("a2", "r1", "m2", 48_000, json!([{ "type": "text", "text": "ok" }])));
    write_log(&file, &records);
    let grown = load_context_composition("claude", &file).unwrap();
    assert_exact_total(&grown, 48_000);
    assert!(tokens(&grown, "mcp").abs_diff(mcp) <= 1);
    let files = grown.segments.iter().find(|segment| segment.kind == "files").unwrap();
    assert!(files.tokens > 39_000);
    assert_eq!(files.items[0].label, "src/a.rs");
    let docs = grown.segments.iter().find(|segment| segment.kind == "mcp").unwrap();
    assert_eq!((docs.items.len(), docs.items[0].label.as_str(), docs.items[0].count), (1, "docs", 2));
}

#[test]
// 回退后的废弃分支、子代理记录和无 uuid 的 API 影子记录都不计入。
fn ignores_abandoned_branches_sidechains_and_shadow_records() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    let mut sidechain = assistant("side", "a1", "side", 999_999, json!([{ "type": "text", "text": "x" }]));
    sidechain["isSidechain"] = json!(true);
    records.push(user("old", json!("a1"), json!([{ "type": "image" }])));
    records.push(user("new", json!("a1"), json!("go")));
    records.push(assistant("a2", "new", "m2", 9000, json!([])));
    records.push(sidechain);
    records.push(json!({ "type": "api-request-blob", "message": { "content": "x".repeat(9000) } }));
    write_log(&file, &records);
    let result = load_context_composition("claude", &file).unwrap();
    assert_exact_total(&result, 9000);
    let conversation = result.segments.iter().find(|segment| segment.kind == "conversation").unwrap();
    assert!(conversation.items.iter().all(|item| item.key != Some("images")));
}

#[test]
// 并行工具调用拆成多行时，父链未经过的兄弟行及其结果也要计入。
fn includes_parallel_tool_results_outside_the_parent_chain() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    records.push(assistant("a1b", "a1", "m1", 8000, json!([{ "type": "tool_use", "id": "t2", "name": "Bash", "input": {} }])));
    records.push(user("r1", json!("a1"), json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(3600) }])));
    records.push(user("r2", json!("a1b"), json!([{ "type": "tool_result", "tool_use_id": "t2", "content": "y".repeat(3600) }])));
    records.push(assistant("a2", "r2", "m2", 12_000, json!([])));
    write_log(&file, &records);
    let result = load_context_composition("claude", &file).unwrap();
    assert_exact_total(&result, 12_000);
    assert!(tokens(&result, "files").abs_diff(tokens(&result, "toolResults")) <= 1);
    assert!(tokens(&result, "toolResults") > 1500);
}

#[test]
// 压缩后只保留摘要与保留段，被丢弃的历史不再计入。
fn counts_only_retained_content_after_compaction() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    let mut records = opening();
    records.push(user("dropped", json!("a1"), json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "x".repeat(90_000) }])));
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
        let result = load_context_composition("claude", &file).unwrap();
        assert_exact_total(&result, 12_000);
        assert_eq!(tokens(&result, "files"), 0, "parent={parent}");
        let conversation = result.segments.iter().find(|segment| segment.kind == "conversation").unwrap();
        for key in ["images", "summary"] {
            assert_eq!(conversation.items.iter().filter(|item| item.key == Some(key)).count(), 1, "parent={parent}");
        }
    }
}

#[test]
// 没有工具快照的日志把差额标为推算，不冒充完整数据。
fn marks_missing_tool_snapshot_as_inferred() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    write_log(&file, &[
        user("u1", Value::Null, json!("h".repeat(360))),
        assistant("a1", "u1", "m1", 8000, json!([])),
    ]);
    let result = load_context_composition("claude", &file).unwrap();
    assert_eq!(result.coverage, "partial");
    assert_exact_total(&result, 8000);
    assert_eq!(tokens(&result, "inferred"), 7900);
}

#[test]
// 续读只消费完整行；日志被截断或改写后重新解析。
fn resumes_from_complete_lines_and_resets_after_rewrite() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("s1.jsonl");
    write_log(&file, &[user("u1", Value::Null, json!("hi"))]);
    assert_eq!(load_context_composition("claude", &file).unwrap().status, "noRequest");

    let line = format!("{}\n", assistant("a1", "u1", "m1", 5000, json!([])));
    let (head, tail) = line.split_at(40);
    let mut writer = OpenOptions::new().append(true).open(&file).unwrap();
    writer.write_all(head.as_bytes()).unwrap();
    assert_eq!(load_context_composition("claude", &file).unwrap().status, "noRequest");
    writer.write_all(tail.as_bytes()).unwrap();
    assert_exact_total(&load_context_composition("claude", &file).unwrap(), 5000);

    write_log(&file, &[user("u9", Value::Null, json!("reset"))]);
    assert_eq!(load_context_composition("claude", &file).unwrap().status, "noRequest");
}
