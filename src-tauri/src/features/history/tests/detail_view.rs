use super::*;

// 构造一个 diff 候选消息，模拟 apply_patch 输出。
fn diff_message() -> HistoryMessage {
    HistoryMessage {
        role: "tool".to_string(),
        content: "*** Begin Patch\n*** Update File: a.rs\n@@\n-old\n+new\n*** End Patch".to_string(),
        parts: vec![fallback_history_message_part("tool", "patch")],
        timestamp: None,
        model: Some("claude-sonnet".to_string()),
        input_tokens: Some(10),
        output_tokens: Some(5),
        cache_creation_tokens: None,
        cache_read_tokens: None,
        line_index: Some(3),
        editable: false,
        editable_text: Some("patch".to_string()),
    }
}

#[test]
// 后端统计齐全且有 file_changes 时，stats 视图完全丢弃消息，只保留角色分布。
fn stats_view_drops_messages_when_backend_stats_are_complete() {
    let mut detail = sample_detail("claude");
    detail.messages.push(diff_message());
    detail.usage.input_tokens = 100;
    detail.usage.dominant_model = Some("claude-sonnet".to_string());
    detail.usage.last_context_tokens = Some(100);
    detail.usage.token_trend = vec![HistoryTokenTrendPoint {
        input_tokens: 100,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_creation_tokens: 0,
        total_tokens: 100,
        model: None,
    }];
    detail.file_changes = vec![HistoryFileChangeSummary {
        file_path: "a.rs".to_string(),
        status: "M".to_string(),
        additions: 1,
        deletions: 1,
        latest_message_index: None,
        latest_operation_group_index: None,
        latest_timestamp: None,
        operations: Vec::new(),
    }];

    let trimmed = apply_detail_view(detail, DetailView::Stats);

    assert!(trimmed.messages.is_empty());
    let counts = trimmed.message_role_counts.expect("role counts");
    assert_eq!((counts.user, counts.assistant, counts.tool), (1, 1, 1));
}

#[test]
// 需要前端兜底时保留消息骨架：条数与顺序不变，仅 diff 候选保留正文。
fn stats_view_keeps_skeleton_for_frontend_fallbacks() {
    let mut detail = sample_detail("opencode");
    detail.messages.push(diff_message());

    let trimmed = apply_detail_view(detail, DetailView::Stats);

    assert_eq!(trimmed.messages.len(), 3);
    assert_eq!(trimmed.messages[0].content, "");
    assert_eq!(trimmed.messages[1].content, "");
    assert!(trimmed.messages[2].content.contains("*** Begin Patch"));
    assert!(trimmed.messages.iter().all(|message| message.parts.is_empty()));
    assert!(trimmed.messages.iter().all(|message| message.editable_text.is_none()));
    assert_eq!(trimmed.messages[2].input_tokens, Some(10));
    assert_eq!(trimmed.messages[2].model.as_deref(), Some("claude-sonnet"));
}

#[test]
// Full 视图原样返回，不附带角色分布。
fn full_view_returns_detail_untouched() {
    let trimmed = apply_detail_view(sample_detail("claude"), DetailView::Full);
    assert_eq!(trimmed.messages[0].content, "hello");
    assert!(trimmed.message_role_counts.is_none());
}

fn message(role: &str, content: &str) -> HistoryMessage {
    HistoryMessage {
        role: role.to_string(),
        content: content.to_string(),
        parts: vec![fallback_history_message_part(role, content)],
        timestamp: None,
        model: None,
        input_tokens: None,
        output_tokens: None,
        cache_creation_tokens: None,
        cache_read_tokens: None,
        line_index: None,
        editable: role == "user",
        editable_text: Some(content.to_string()),
    }
}

#[test]
// 回放视图：用户提问保留全文，每轮只保留最后一条助手回复正文，其余为骨架且条数不变。
fn replay_view_keeps_prompts_and_last_reply_per_turn() {
    let mut detail = sample_detail("claude");
    detail.messages = vec![
        message("user", "q1"),
        message("assistant", "thinking"),
        message("tool", "tool output"),
        message("assistant", "a1"),
        message("user", "q2"),
        message("assistant", "a2"),
        message("tool", "trailing tool"),
    ];

    let trimmed = apply_detail_view(detail, DetailView::Replay);

    let contents: Vec<&str> = trimmed.messages.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(contents, vec!["q1", "", "", "a1", "q2", "a2", ""]);
    assert_eq!(trimmed.messages[0].parts.len(), 1);
    assert_eq!(trimmed.messages[0].editable_text.as_deref(), Some("q1"));
    assert!(trimmed.messages[3].parts.is_empty());
    assert!(trimmed.messages[3].editable_text.is_none());
    assert!(trimmed.message_role_counts.is_none());
}

#[test]
// 远端 JSON 详情按同一规则裁剪：stats 视图在统计齐全时清空消息并写入 messageRoleCounts。
fn remote_value_stats_view_matches_struct_rules() {
    let value = json!({
        "messages": [
            { "role": "user", "content": "q", "parts": [], "editableText": "q" },
            { "role": "assistant", "content": "a" },
            { "role": "tool", "content": "*** Begin Patch" }
        ],
        "usage": {
            "inputTokens": 10, "outputTokens": 2,
            "dominantModel": "m", "lastContextTokens": 10,
            "tokenTrend": [{ "totalTokens": 12 }]
        },
        "fileChanges": [{ "filePath": "a.rs" }]
    });

    let trimmed = apply_detail_view_to_value(value.clone(), DetailView::Stats);
    assert_eq!(trimmed["messages"], json!([]));
    assert_eq!(trimmed["messageRoleCounts"], json!({ "user": 1, "assistant": 1, "tool": 1 }));

    // 缺 lastContextTokens 且无 fileChanges：保留骨架，仅 diff 候选保留正文。
    let mut needs_fallback = value.clone();
    needs_fallback["usage"]["lastContextTokens"] = Value::Null;
    needs_fallback["fileChanges"] = json!([]);
    let trimmed = apply_detail_view_to_value(needs_fallback, DetailView::Stats);
    assert_eq!(trimmed["messages"][0]["content"], "");
    assert!(trimmed["messages"][0].get("editableText").is_none());
    assert_eq!(trimmed["messages"][2]["content"], "*** Begin Patch");

    let replay = apply_detail_view_to_value(value.clone(), DetailView::Replay);
    assert_eq!(replay["messages"][0]["content"], "q");
    assert_eq!(replay["messages"][1]["content"], "a");
    assert_eq!(replay["messages"][2]["content"], "");

    assert_eq!(apply_detail_view_to_value(value.clone(), DetailView::Full), value);
}

#[test]
// 视图参数大小写与空白不敏感，未知值退回 Full。
fn detail_view_parse_defaults_to_full() {
    assert_eq!(DetailView::parse(Some(" Stats ")), DetailView::Stats);
    assert_eq!(DetailView::parse(Some("replay")), DetailView::Replay);
    assert_eq!(DetailView::parse(Some("other")), DetailView::Full);
    assert_eq!(DetailView::parse(None), DetailView::Full);
}

#[test]
// 合并扫描与分别扫描工具事件/文件变更的结果必须一致。
fn fused_tool_and_file_change_scan_matches_separate_scanners() {
    let temp_dir = TempDir::new().unwrap();
    let path = temp_dir.path().join("session.jsonl");
    let lines = [
        json!({
            "type": "user", "timestamp": "2026-07-11T09:59:00Z",
            "message": { "role": "user", "content": "edit please" }
        }),
        json!({
            "type": "assistant", "timestamp": "2026-07-11T10:00:00Z",
            "message": { "role": "assistant", "content": [{
                "type": "tool_use", "id": "claude-edit-1", "name": "Edit",
                "input": { "file_path": "src/claude.ts", "old_string": "old", "new_string": "new" }
            }]}
        }),
        json!({
            "type": "user", "timestamp": "2026-07-11T10:00:01Z",
            "message": { "role": "user", "content": [{
                "type": "tool_result", "tool_use_id": "claude-edit-1", "content": "ok"
            }]}
        }),
        json!({
            "type": "response_item", "timestamp": "2026-07-11T10:01:00Z",
            "payload": {
                "type": "custom_tool_call", "call_id": "codex-patch-1", "name": "apply_patch",
                "input": "*** Begin Patch
*** Update File: src/codex.ts
@@
-old
+new
*** End Patch"
            }
        }),
        json!({
            "type": "assistant", "timestamp": "2026-07-11T10:02:00Z",
            "message": { "role": "assistant", "content": [{
                "type": "tool_use", "id": "bash-1", "name": "Bash", "input": { "command": "ls" }
            }]}
        }),
    ];
    let body: String = lines
        .iter()
        .map(|line| format!("{}
", serde_json::to_string(line).unwrap()))
        .collect();
    write_text(&path, &body);

    let (events, changes) = scan_tool_events_and_file_changes(&path);
    let separate_events = scan_tool_events(&path);
    let separate_changes = scan_file_changes(&path);
    assert!(!separate_events.is_empty());
    assert!(!separate_changes.is_empty());
    assert_eq!(
        serde_json::to_value(&events).unwrap(),
        serde_json::to_value(&separate_events).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&changes).unwrap(),
        serde_json::to_value(&separate_changes).unwrap()
    );
}
