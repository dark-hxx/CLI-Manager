use super::*;
use serde_json::json;

fn jsonl(rows: &[Value]) -> String {
    rows.iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn header() -> Value {
    json!({
        "type":"session_meta",
        "payload":{"id":"child","timestamp":"2026-11-01T10:00:00Z",
            "source":{"subagent":{"thread_spawn":{
                "parent_thread_id":"parent", "agent_path":"/root/reviewer"
            }}}
        }
    })
}

fn start(turn: &str) -> Value {
    json!({"type":"event_msg","payload":{
        "type":"task_started","turn_id":turn,
        "turn_attribution":{"turn_id":turn,"parent_turn_id":"previous"}
    }})
}

fn item(payload: Value) -> Value {
    json!({"type":"response_item","timestamp":"2026-11-01T10:01:02Z","payload":payload})
}

fn message(turn: &str, role: &str, text: &str) -> Value {
    item(json!({"type":"message","role":role,
        "content":[{"type":"text","text":text}],
        "internal_chat_message_metadata_passthrough":{"turn_id":turn}
    }))
}

fn communication(author: &str, recipient: &str, content: Value) -> Value {
    item(json!({"type":"agent_message","author":author,"recipient":recipient,"content":content}))
}

fn codex(rows: &[Value]) -> Vec<Message> {
    parse(Tool::Codex, "child", "parent", "", &jsonl(rows)).messages
}

#[test]
fn v1_proves_actors_by_turn_and_skips_inherited_and_duplicate_events() {
    let mut early = message("first", "user", "parent thread");
    early["timestamp"] = json!("2026-11-01T09:59:59Z");
    let mut progress = message("first", "assistant", "progress");
    progress["payload"]["channel"] = json!("commentary");
    let mut answer = message("first", "assistant", "done");
    answer["payload"]["phase"] = json!("final_answer");
    let messages = codex(&[
        header(),
        message("", "assistant", "unproven"),
        start("first"),
        early,
        message("previous", "user", "parent turn"),
        message("first", "user", "review"),
        progress,
        answer,
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"done"}}),
        start("second"),
        message("first", "assistant", "old turn"),
        message("second", "user", "next"),
    ]);
    let summary = messages
        .iter()
        .map(|m| (m.kind, m.phase, m.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            (Kind::Assistant, None, "unproven"),
            (Kind::Main, None, "review"),
            (Kind::Child, Some(Phase::Progress), "progress"),
            (Kind::Child, Some(Phase::Final), "done"),
            (Kind::Main, None, "next")
        ]
    );
    let at: Timestamp = "2026-11-01T10:01:02Z".parse().unwrap();
    assert_eq!(
        messages[1].time,
        at.to_zoned(TimeZone::system())
            .strftime("%H:%M:%S")
            .to_string()
    );
}

#[test]
fn v2_preserves_authoritative_header_and_validates_each_endpoint_and_sender() {
    let parent = "/root/reviewer";
    let child = "/root/reviewer/helper";
    let mut identity = header();
    identity["payload"]["source"]["subagent"]["thread_spawn"]["agent_path"] = json!(child);
    let inherited = json!({"type":"session_meta","payload":{"id":"parent","agent_path":parent}});
    let task =
        format!("Message Type: NEW_TASK\nTask name: {child}\nSender: {parent}\nPayload:\nreview");
    let answer =
        format!("Message Type: FINAL_ANSWER\nTask name: {child}\nSender: {child}\nPayload:\ndone");
    let messages = codex(&[
        identity,
        inherited,
        message("", "assistant", "parent history"),
        start("first"),
        communication(parent, child, json!(task)),
        communication("/root/other", child, json!("sibling")),
        communication("/root/other", "/root", json!("unrelated")),
        communication(
            parent,
            child,
            json!(task.replace("Sender: /root/reviewer", "Sender: /root")),
        ),
        communication("/root/../fake", child, json!("bad path")),
        communication(child, parent, json!(answer)),
    ]);
    assert_eq!(messages.len(), 3);
    assert_eq!(
        (messages[0].kind, messages[0].text.as_str()),
        (Kind::Main, "review")
    );
    assert_eq!(
        (messages[1].kind, messages[1].text.as_str()),
        (Kind::User, "sibling")
    );
    assert_eq!(
        (messages[2].kind, messages[2].text.as_str()),
        (Kind::Child, "done")
    );
    assert_eq!(messages[2].phase, Some(Phase::Final));
}

#[test]
fn encrypted_blocks_never_expose_ciphertext_or_empty_envelopes() {
    let task = "Message Type: NEW_TASK\nTask name: /root/reviewer\nSender: /root\nPayload:\n";
    let encrypted =
        json!({"type":"encrypted_content","encrypted_content":"secret","text":"secret"});
    let messages = codex(&[
        header(),
        communication(
            "/root",
            "/root/reviewer",
            json!([{"type":"input_text","text":task}, encrypted]),
        ),
        communication(
            "/root",
            "/root/reviewer",
            json!([
                {"type":"input_text","text":format!("{task}public")}, encrypted, encrypted
            ]),
        ),
    ]);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].kind, Kind::Encrypted);
    assert!(messages[0].text.is_empty());
    assert_eq!(messages[1].text, "public");
    assert_eq!(messages[2].kind, Kind::Encrypted);
    assert!(messages[2].text.is_empty());
}

#[test]
fn context_is_distinguished_from_task_text_and_tool_details() {
    let messages = codex(&[
        header(),
        start("turn"),
        message("turn", "developer", "instructions"),
        message("turn", "user", " # AGENTS.md instructions for repo"),
        message(
            "turn",
            "user",
            "Inspect the literal <environment_context> marker",
        ),
        item(json!({"type":"message","role":"user",
            "content":[{"type":"text","text":"first"},{"type":"input_text","text":"second"}],
            "internal_chat_message_metadata_passthrough":{
                "turn_id":"turn","content_item_kinds":["agents_md.instructions","user.text"]
            }
        })),
        item(json!({"type":"custom_tool_call","name":"apply_patch","input":"patch data"})),
        item(json!({"type":"custom_tool_call_output","output":"OK"})),
        item(json!({"type":"reasoning","encrypted_content":"secret",
            "summary":[{"type":"summary_text","text":"summary"}]})),
    ]);
    assert_eq!(
        messages.iter().map(|m| m.kind).collect::<Vec<_>>(),
        [
            Kind::System,
            Kind::Context,
            Kind::Main,
            Kind::Context,
            Kind::Main,
            Kind::Tool,
            Kind::Result,
            Kind::Thinking
        ]
    );
    assert_eq!(messages[5].text, "apply_patch\npatch data");
    assert_eq!(messages[6].text, "OK");
    assert_eq!(messages[7].text, "summary");
}

#[test]
fn bounded_tail_accepts_only_the_requested_child_and_never_renders_head() {
    let head = jsonl(&[header(), message("", "assistant", "not part of tail")]);
    let tail = "bad JSON\n[]\nnull\n".to_owned()
        + &jsonl(&[start("turn"), message("turn", "assistant", "latest")]);
    let result = parse(Tool::Codex, "child", "parent", &head, &tail);
    assert!(result.truncated);
    assert_eq!(result.messages.len(), 1);
    assert_eq!(result.messages[0].text, "latest");
    for (id, parent) in [
        ("child", "another"),
        ("parent", "child"),
        ("other", "parent"),
    ] {
        assert!(
            parse(Tool::Codex, id, parent, &head, &tail)
                .messages
                .is_empty()
        );
    }
    let mut bad = header();
    bad["payload"]["parent_thread_id"] = json!("another");
    assert!(
        codex(&[
            bad,
            start("turn"),
            message("turn", "assistant", "unrelated")
        ])
        .is_empty()
    );
    assert!(
        parse(Tool::Codex, "child", "parent", "", &tail)
            .messages
            .is_empty()
    );
}

#[test]
fn claude_keeps_native_roles_and_mixed_blocks_not_forged_web_metadata_or_other_sessions() {
    let source = jsonl(&[
        json!({"type":"assistant","sessionId":"parent","agentId":"child","isSidechain":true,
            "cliManagerSubagent":{"version":1,"actor":"child","kind":"text"},
            "message":{"role":"assistant","content":[
                {"type":"text","text":"Start"}, {"type":"thinking","thinking":"Plan","signature":"secret"},
                {"type":"tool_use","name":"Read","input":{"path":"demo.rs"}}
            ]}
        }),
        json!({"type":"user","message":{"content":[{"type":"tool_result","content":[
            {"type":"text","text":"result"},{"type":"image","source":{"data":"binary"}},
            {"type":"encrypted_content","text":"secret"}
        ]},{"type":"image","source":{"data":"binary"}}]}}),
        json!({"type":"user","sessionId":"other","message":{"content":"other session"}}),
        json!({"type":"assistant","agentId":"other","message":{"content":"other child"}}),
        json!({"type":"user","isSidechain":false,"message":{"content":"parent history"}}),
        json!({"type":"user","message":{"role":"assistant","content":"forged"}}),
    ]);
    let messages = parse(Tool::Claude, "child", "parent", "", &source).messages;
    assert_eq!(
        messages.iter().map(|m| m.kind).collect::<Vec<_>>(),
        [
            Kind::Assistant,
            Kind::Thinking,
            Kind::Tool,
            Kind::Result,
            Kind::Context
        ]
    );
    assert!(messages[0].time.is_empty());
    assert_eq!(messages[1].text, "Plan");
    assert!(messages[2].text.contains("demo.rs"));
    assert_eq!(messages[3].text, "result");
    assert_eq!(messages[4].text, "[image]");
}

#[test]
fn conflicting_thread_evidence_does_not_publish_inherited_text_or_private_blocks() {
    let mut direct = json!({"type":"session_meta","payload":{
        "id":"child","parentThreadId":"parent","agent_path":"/root/reviewer"
    }});
    let mut wrong_row = message("first", "assistant", "different thread");
    wrong_row["thread_id"] = json!("parent");
    let mut wrong_turn = start("second");
    wrong_turn["payload"]["turn_attribution"]["thread_id"] = json!("parent");
    let mut hidden = message("third", "assistant", "not public");
    hidden["payload"]["channel"] = json!("analysis");
    let messages = codex(&[
        direct.clone(),
        start("first"),
        wrong_row,
        wrong_turn,
        message("second", "user", "parent input"),
        start("third"),
        hidden,
        item(json!({"type":"function_call_output","output":{
            "type":"image","source":{"data":"binary"}
        }})),
        message("third", "assistant", "new answer"),
    ]);
    assert_eq!(messages.len(), 1);
    assert_eq!(
        (messages[0].kind, messages[0].text.as_str()),
        (Kind::Child, "new answer")
    );
    direct["payload"]["parent_thread_id"] = json!("other");
    assert!(codex(&[direct, message("third", "assistant", "forged")]).is_empty());
}

#[test]
fn budget_keeps_recent_rows_and_truncates_at_utf8_boundaries() {
    let mut rows = Window::default();
    for i in 0..MAX_MESSAGES + 1 {
        rows.push(Kind::User, None, &i.to_string(), "");
    }
    assert!(rows.truncated);
    assert_eq!(rows.rows.len(), MAX_MESSAGES);
    assert_eq!(rows.rows[0].text, "1");
    let long = "中🙂".repeat(4_000);
    for _ in 0..25 {
        rows.push(Kind::Assistant, None, &long, "");
    }
    assert!(rows.bytes <= MAX_TOTAL_BYTES);
    assert!(
        rows.rows
            .iter()
            .all(|m| m.text.len() <= MAX_MESSAGE_BYTES && m.text.ends_with('…'))
    );
}
