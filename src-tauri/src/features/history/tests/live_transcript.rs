use super::super::live_transcript_projection::{project, text_only};
use super::super::live_transcript_reader::Reader;
use super::*;
use std::time::Instant;

const ID: &str = "12345678-1234-4234-8234-123456789012";
const CWD: &str = "C:/synthetic-tap-project";

fn record(role: &str, text: &str) -> Value {
    json!({"type":role,"sessionId":ID,"cwd":CWD,"timestamp":"2026-10-26T00:00:00Z",
        "message":{"role":role,"content":[{"type":"text","text":text}]}})
}

fn write_lines(path: &Path, values: &[Value]) {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for value in values {
        writeln!(file, "{value}").unwrap();
    }
}

#[test]
fn live_transcript_canonical_differential_and_wire_fixture() {
    let temp = TempDir::new().unwrap();
    let mut fixtures = Vec::new();
    for source in ["claude", "codex"] {
        let path = temp.path().join(format!("{source}.jsonl"));
        let records = if source == "claude" {
            vec![
                record("user", "Inspect 🚀"),
                json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"thinking","thinking":"public thought","signature":"NEVER_EXPORT"},
                {"type":"tool_use","id":"c1","name":"Bash","input":{"command":"git status"}},
                {"type":"text","text":"Interim"}]}}),
                json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c1","content":"clean"}]}}),
                record("assistant", &("a".repeat(3999) + "🚀tail")),
            ]
        } else {
            vec![
                json!({"type":"session_meta","payload":{"id":ID,"cwd":CWD}}),
                json!({"type":"turn_context","payload":{"model":"gpt-5","effort":"high"}}),
                json!({"type":"response_item","timestamp":"2026-10-26T00:00:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Question"}]}}),
                json!({"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"public thought"}],"encrypted_content":"NEVER_EXPORT"}}),
                json!({"type":"response_item","payload":{"type":"function_call","name":"shell_command","call_id":"c1","arguments":"{\"command\":\"git status\"}"}}),
                json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"clean"}}),
                json!({"type":"event_msg","payload":{"type":"agent_message","message":"NOT_CANONICAL"}}),
                json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}}),
            ]
        };
        write_lines(&path, &records);
        let (_, _, canonical) = scan_session_detail(&path);
        let mut reader = Reader::new(ID, CWD);
        reader.update(&path, None).unwrap();
        for detailed in [false, true] {
            let page = reader.page(None, detailed, None);
            assert!(page.available);
            let expected: Vec<_> = canonical
                .iter()
                .enumerate()
                .filter_map(|(i, m)| project(ID, i, m))
                .filter_map(|m| if detailed { Some(m) } else { text_only(m) })
                .collect();
            assert_eq!(
                page.messages, expected,
                "source={source} detailed={detailed}"
            );
            if source == "claude" {
                let long_msg = page.messages.last().unwrap();
                assert!(!long_msg.truncated);
                assert_eq!(long_msg.text, "a".repeat(3999) + "🚀tail");
                if detailed {
                    let text_marker = long_msg
                        .parts
                        .as_ref()
                        .unwrap()
                        .iter()
                        .find(|p| p.kind == "text")
                        .unwrap();
                    assert_eq!(text_marker.text, "");
                    assert!(!text_marker.truncated);
                }
            }
            assert!(!serde_json::to_string(&page)
                .unwrap()
                .contains("NEVER_EXPORT"));
            fixtures.push(json!({"canonical":canonical,"page":page,"detailed":detailed}));
        }
    }
    // Optional isolated cross-language check: Node compares these pages with the original TS projection.
    if let Ok(path) = std::env::var("TAP_TRANSCRIPT_FIXTURE") {
        fs::write(path, serde_json::to_vec(&fixtures).unwrap()).unwrap();
    }
}

#[test]
fn live_transcript_zero_idle_io_incremental_append_and_pagination_benchmark() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("long.jsonl");
    let values: Vec<_> = (0..20_000)
        .map(|i| {
            record(
                if i % 2 == 0 { "user" } else { "assistant" },
                &format!("line {i}: {}", "x".repeat(200)),
            )
        })
        .collect();
    write_lines(&path, &values);
    let start = Instant::now();
    let (_, _, canonical) = scan_session_detail(&path);
    let full_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let cold_ms = start.elapsed().as_millis();
    let bytes = reader.read_bytes;
    let probes = reader.probe_bytes;
    let page = reader.page(None, true, None);
    assert_eq!(page.start, 19_960);
    assert_eq!(page.total, canonical.len());
    assert_eq!(page.messages.len(), 40);
    let start = Instant::now();
    for _ in 0..20 {
        assert!(!reader.update(&path, None).unwrap());
        assert!(reader.page(None, true, Some(&page.revision)).unchanged);
    }
    let idle_us = start.elapsed().as_micros();
    assert_eq!(
        reader.read_bytes, bytes,
        "unchanged file performs no body reads"
    );
    let append = record("assistant", "final delayed answer 🚀");
    assert_eq!(
        reader.probe_bytes, probes,
        "unchanged file performs no fingerprint reads"
    );
    write_lines(&path, &[append.clone()]);
    let start = Instant::now();
    reader.update(&path, None).unwrap();
    let append_us = start.elapsed().as_micros();
    let append_bytes = reader.read_bytes - bytes;
    let append_probe_bytes = reader.probe_bytes - probes;
    assert_eq!(
        append_bytes,
        serde_json::to_vec(&append).unwrap().len() as u64 + 1
    );
    assert_eq!(
        reader.page(None, true, None).messages.last().unwrap().text,
        "final delayed answer 🚀"
    );
    let older = reader.older(&path, 19_960, true).unwrap();
    assert_eq!(older.start, 19_920);
    assert_eq!(older.total, 20_001);
    assert_eq!(older.messages.last().unwrap().id, format!("{ID}:19959"));
    assert!(append_probe_bytes <= 320);
    println!("TAP_BENCH full_detail_ms={full_ms} cold_incremental_ms={cold_ms} file_bytes={bytes} idle_20_us={idle_us} append_us={append_us} append_body_bytes={append_bytes} append_fingerprint_bytes={append_probe_bytes}");
}

#[test]
fn live_transcript_half_utf8_tail_no_newline_and_reset_do_not_duplicate() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("partial.jsonl");
    write_lines(&path, &[record("user", "Question")]);
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let raw = serde_json::to_vec(&record("assistant", "🚀Answer")).unwrap();
    let split = raw.windows(4).position(|v| v == "🚀".as_bytes()).unwrap() + 2;
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&raw[..split]).unwrap();
    file.flush().unwrap();
    reader.update(&path, None).unwrap();
    assert_eq!(reader.page(None, true, None).total, 1);
    file.write_all(&raw[split..]).unwrap();
    file.flush().unwrap();
    reader.update(&path, None).unwrap();
    let page = reader.page(None, true, None);
    assert_eq!(page.total, 2);
    assert_eq!(page.messages.last().unwrap().text, "🚀Answer");
    file.write_all(b"\n").unwrap();
    file.flush().unwrap();
    reader.update(&path, None).unwrap();
    assert_eq!(
        reader.page(None, true, None).total,
        2,
        "completing a newline does not duplicate the provisional row"
    );
    drop(file);
    fs::write(&path, format!("{}\n", record("user", "Replacement"))).unwrap();
    reader.update(&path, None).unwrap();
    let reset = reader.page(None, true, Some(&page.revision));
    assert_ne!(page.epoch, reset.epoch);
    assert_eq!(reset.total, 1);
    assert_eq!(reset.messages[0].text, "Replacement");
    let mut foreign = Reader::new("different-id", CWD);
    foreign.update(&path, None).unwrap();
    assert!(!foreign.page(None, true, None).available);
    let mut foreign = Reader::new(ID, "C:/another-project");
    foreign.update(&path, None).unwrap();
    assert!(!foreign.page(None, true, None).available);
}

#[test]
fn live_transcript_wire_budget_preserves_source_cursor_and_omission() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("large.jsonl");
    let blocks: Vec<_> = (0..30).map(|i| json!({"type":"tool_use","name":"Bash","id":format!("c{i}"),"input":{"command":"\"".repeat(500)}})).collect();
    let value = json!({"type":"assistant","sessionId":ID,"cwd":CWD,"message":{"role":"assistant","content":blocks}});
    write_lines(&path, &vec![value; 80]);
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let page = reader.page(None, true, None);
    assert_eq!(page.total, 80);
    assert!(serde_json::to_vec(&page).unwrap().len() < 512 * 1024);
    assert!(page.start >= 40 && page.start < 80);
    assert!(page
        .messages
        .iter()
        .all(|m| m.parts_truncated == Some(true)));
    let older = reader.older(&path, page.start, true).unwrap();
    assert!(older.start < page.start);
    assert_eq!(
        older.messages.last().unwrap().id,
        format!("{ID}:{}", page.start - 1)
    );
}

fn user_message(content: &str) -> HistoryMessage {
    HistoryMessage {
        role: "user".into(),
        content: content.into(),
        parts: vec![HistoryMessagePart {
            kind: "text".into(),
            content: content.into(),
            tool_name: None,
            call_id: None,
            is_error: false,
        }],
        timestamp: Some("2026-10-26T00:00:01Z".into()),
        model: None,
        input_tokens: None,
        output_tokens: None,
        cache_creation_tokens: None,
        cache_read_tokens: None,
        line_index: None,
        editable: false,
        editable_text: None,
    }
}

#[test]
fn live_transcript_projects_task_notification_as_agent_tool_result() {
    let raw = concat!(
        "<task-notification>\n",
        "<task-id>a8f3b21</task-id>\n",
        "<tool-use-id>toolu_01ABC</tool-use-id>\n",
        "<output-file>C:/tmp/a8f3b21.output</output-file>\n",
        "<status>completed</status>\n",
        "<summary>Explore codebase</summary>\n",
        "<result>Found `a < b` in <environment_context> handler.</result>\n",
        "</task-notification>"
    );

    let msg = user_message(raw);
    let projected = project(ID, 3, &msg).expect("task notification should project");
    assert_eq!(projected.role, "tool");
    assert_eq!(projected.text, "");
    assert!(!projected.truncated);
    assert_eq!(projected.at.as_deref(), Some("2026-10-26T00:00:01Z"));
    assert!(text_only(projected.clone()).is_none());

    let parts = projected.parts.expect("tool_result part");
    assert_eq!(parts.len(), 1);
    let part = &parts[0];
    assert_eq!(part.kind, "tool_result");
    assert_eq!(part.tool_name.as_deref(), Some("Agent"));
    assert_eq!(part.call_id.as_deref(), Some("toolu_01ABC"));
    assert!(!part.truncated);
    assert!(part.text.contains("Explore codebase (completed)"));
    assert!(part
        .text
        .contains("Found `a < b` in <environment_context> handler."));
    for xml_tag in [
        "<task-notification>",
        "<tool-use-id>",
        "<summary>",
        "<status>",
        "<result>",
        "<task-id>",
        "<output-file>",
    ] {
        assert!(!part.text.contains(xml_tag), "unexpected xml tag {xml_tag}");
    }

    // End-to-end JSONL reader + parse_message parity (even when result mentions <environment_context>).
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("claude-task-notification.jsonl");
    write_lines(
        &path,
        &[
            record("user", "Run background check"),
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-10-26T00:00:02Z",
                "message": { "role": "user", "content": raw }
            }),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let detailed_page = reader.page(None, true, None);
    assert_eq!(detailed_page.messages.len(), 2);
    assert_eq!(detailed_page.messages[1].role, "tool");
    assert_eq!(
        detailed_page.messages[1].parts.as_ref().unwrap()[0]
            .call_id
            .as_deref(),
        Some("toolu_01ABC")
    );
    let plain_page = reader.page(None, false, None);
    assert_eq!(plain_page.messages.len(), 1);
    assert_eq!(plain_page.messages[0].text, "Run background check");

    // Long <result> is safely clipped to existing 4000-unit limit.
    let long_raw = format!(
        "<task-notification><status>completed</status><summary>Agent \"Long\" completed</summary><result>{}</result></task-notification>",
        "x".repeat(4_500)
    );
    let long_projected = project(ID, 4, &user_message(&long_raw)).unwrap();
    let long_part = &long_projected.parts.unwrap()[0];
    assert!(long_part.truncated);
    assert!(long_part.text.encode_utf16().count() <= 4_000);
    assert!(long_part.text.starts_with("Agent \"Long\" completed"));
}

#[test]
fn live_transcript_suppresses_local_command_xml_and_preserves_normal_prompts() {
    let suppressed = [
        "<local-command-caveat>Caveat: The messages below were generated by the user while running local commands.</local-command-caveat>",
        "<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>",
        "<local-command-stdout>Set model to opus</local-command-stdout>",
        "<local-command-stderr>Unknown command</local-command-stderr>",
        "  \n<command-name>/effort</command-name>\n<command-args>high</command-args>\n  ",
    ];
    for raw in suppressed {
        assert!(
            project(ID, 0, &user_message(raw)).is_none(),
            "expected local command XML to be suppressed: {raw:?}"
        );
    }

    let preserved = [
        "Explain how React JSX works",
        "if a < b && c > d { return \"<tag>\"; }",
        "<div>hello</div>",
        "Why did Claude log <command-name>/model</command-name>?",
        "<command-name>/model</command-name> why did this appear?",
        "<task-notification>what is this tag?</task-notification>",
        "<task-notification><summary>a</summary></task-notification> and extra prose",
        "<local-command-caveat>hi</local-command-caveat><unknown>keep</unknown>",
    ];
    for raw in preserved {
        let projected = project(ID, 1, &user_message(raw))
            .unwrap_or_else(|| panic!("expected normal prompt to survive: {raw:?}"));
        assert_eq!(projected.role, "user");
        assert_eq!(projected.text, raw);
    }

    // End-to-end Reader check: local command XML lines never project as user bubbles.
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("claude-local-cmd.jsonl");
    write_lines(
        &path,
        &[
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-10-26T00:00:00Z",
                "message": { "role": "user", "content": suppressed[0] }
            }),
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-10-26T00:00:01Z",
                "message": { "role": "user", "content": suppressed[1] }
            }),
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-10-26T00:00:02Z",
                "message": { "role": "user", "content": suppressed[2] }
            }),
            record("user", "Check a < b comparison"),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let page = reader.page(None, true, None);
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].role, "user");
    assert_eq!(page.messages[0].text, "Check a < b comparison");
}

#[test]
fn live_transcript_matches_wsl_windows_and_unc_cwds() {
    let temp = TempDir::new().unwrap();
    let mnt_path = temp.path().join("wsl-mnt.jsonl");
    write_lines(
        &mnt_path,
        &[
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/mnt/f/Work/Repo"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"WSL mnt reply"}]}}),
        ],
    );
    let mut reader = Reader::new(ID, r"F:\Work\Repo");
    reader.update(&mnt_path, None).unwrap();
    let page = reader.page(None, true, None);
    assert!(page.available, "F:\\Work\\Repo must match /mnt/f/Work/Repo");
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].text, "WSL mnt reply");

    // Foreign / subpath must still be rejected.
    let mut subpath_reader = Reader::new(ID, r"F:\Work\Repo\sub");
    subpath_reader.update(&mnt_path, None).unwrap();
    assert!(!subpath_reader.page(None, true, None).available);

    let unc_path = temp.path().join("wsl-unc.jsonl");
    write_lines(
        &unc_path,
        &[
            json!({"type":"user","sessionId":ID,"cwd":"/home/me/project","message":{"role":"user","content":"Hi from WSL"}}),
        ],
    );
    let mut unc_reader = Reader::new(ID, r"\\wsl.localhost\Ubuntu\home\me\project");
    unc_reader.update(&unc_path, None).unwrap();
    let unc_page = unc_reader.page(None, true, None);
    assert!(unc_page.available, "WSL UNC path must match guest Linux cwd");
    assert_eq!(unc_page.messages.len(), 1);
    assert_eq!(unc_page.messages[0].text, "Hi from WSL");
}

#[test]
fn live_transcript_tracks_codex_reasoning_effort_for_non_gpt_xy_and_effort_only_turns() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("codex-effort.jsonl");
    write_lines(
        &path,
        &[
            json!({"type":"session_meta","payload":{"id":ID,"cwd":CWD}}),
            json!({"type":"turn_context","payload":{"model":"gpt-5.3-codex","effort":"xhigh"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"First"}]}}),
            json!({"type":"turn_context","payload":{"effort":"medium"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Second"}]}}),
            json!({"type":"turn_context","payload":{"model":"qwen-max"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Third"}]}}),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let page = reader.page(None, true, None);
    assert!(page.available);
    assert_eq!(page.messages.len(), 3);
    assert_eq!(page.messages[0].model.as_deref(), Some("gpt-5.3-codex(xhigh)"));
    assert_eq!(page.messages[1].model.as_deref(), Some("gpt-5.3-codex(medium)"));
    assert_eq!(page.messages[2].model.as_deref(), Some("qwen-max"));
}

#[test]
fn live_transcript_propagates_claude_tool_result_is_error_and_dedupes_codex_turn_aborted() {
    let temp = TempDir::new().unwrap();
    let claude_path = temp.path().join("claude-is-error.jsonl");
    write_lines(
        &claude_path,
        &[
            json!({"type":"user","sessionId":ID,"cwd":CWD,"message":{"role":"user","content":"Edit file"}}),
            json!({"type":"assistant","sessionId":ID,"cwd":CWD,"message":{"role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"Edit","input":{"file_path":"a.ts","old_string":"a","new_string":"b"}}]}}),
            json!({"type":"user","sessionId":ID,"cwd":CWD,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1","is_error":true,"content":"String to replace not found in file."}]}}),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&claude_path, None).unwrap();
    let page = reader.page(None, true, None);
    assert_eq!(page.messages.len(), 3);
    let result_part = &page.messages[2].parts.as_ref().unwrap()[0];
    assert_eq!(result_part.kind, "tool_result");
    assert_eq!(result_part.is_error, Some(true));

    // Codex event_msg turn_aborted projects cleanly and deduplicates adjacent response_item <turn_aborted>.
    let codex_path = temp.path().join("codex-aborted.jsonl");
    write_lines(
        &codex_path,
        &[
            json!({"type":"session_meta","payload":{"id":ID,"cwd":CWD}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Do long task"}]}}),
            json!({"type":"event_msg","payload":{"type":"turn_aborted","reason":"interrupted"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<turn_aborted>interrupted</turn_aborted>"}]}}),
        ],
    );
    let mut codex_reader = Reader::new(ID, CWD);
    codex_reader.update(&codex_path, None).unwrap();
    let codex_page = codex_reader.page(None, true, None);
    assert_eq!(codex_page.messages.len(), 2);
    assert_eq!(codex_page.messages[1].role, "user");
    assert_eq!(codex_page.messages[1].text, "<turn_aborted>interrupted</turn_aborted>");
}

#[test]
fn live_transcript_preserves_user_prompt_mentioning_injected_tags() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("injected-vs-user.jsonl");
    write_lines(
        &path,
        &[
            json!({"type":"user","sessionId":ID,"cwd":CWD,"message":{"role":"user","content":"<environment_context>\n<cwd>/repo</cwd>\n</environment_context>"}}),
            json!({"type":"user","sessionId":ID,"cwd":CWD,"message":{"role":"user","content":"Why does Codex inject <environment_context> and ### Available Skills into prompts?"}}),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();
    let page = reader.page(None, true, None);
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].role, "user");
    assert!(page.messages[0].text.contains("<environment_context>"));
}

#[test]
fn live_transcript_projects_batched_attributed_and_nested_task_notifications() {
    let raw = concat!(
        "<task-notification id=\"n1\">\n",
        "<tool-use-id>call_a</tool-use-id>\n",
        "<status>completed</status>\n",
        "<summary>Agent A</summary>\n",
        "<result>Output mentioning literal </result> tag inside code</result>\n",
        "</task-notification>\n",
        "<task-notification id=\"n2\">\n",
        "<tool-use-id>call_b</tool-use-id>\n",
        "<status>failed</status>\n",
        "<summary>Agent B</summary>\n",
        "<result>Timed out</result>\n",
        "</task-notification>"
    );
    let projected = project(ID, 7, &user_message(raw)).expect("batched notifications should project");
    assert_eq!(projected.role, "tool");
    let parts = projected.parts.expect("two tool_result parts");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].call_id.as_deref(), Some("call_a"));
    assert!(parts[0].text.contains("literal </result> tag"));
    assert_eq!(parts[0].is_error, None);
    assert_eq!(parts[1].call_id.as_deref(), Some("call_b"));
    assert!(parts[1].text.contains("Timed out"));
    assert_eq!(parts[1].is_error, Some(true));
}

#[test]
fn live_transcript_preserves_untruncated_long_answers_and_oversized_single_page() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("long-answer.jsonl");
    let long_markdown = format!(
        "## 长回复验证\n\n{}🚀\n\n**结尾说明。**后续内容",
        "中文段落内容，用于验证不会被四千字符截断。".repeat(600)
    );
    let oversized_answer = "字".repeat(220_000); // > 660 KiB UTF-8 JSON (> PAGE_BYTES 512 KiB)
    write_lines(
        &path,
        &[
            record("user", "First question"),
            record("assistant", &long_markdown),
            record("user", "Second question"),
            record("assistant", &oversized_answer),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&path, None).unwrap();

    // Latest oversized message (> 512 KiB) must stay in the ring and be returned on page().
    let tail = reader.page(None, true, None);
    assert!(tail.available);
    assert_eq!(tail.messages.len(), 1);
    assert_eq!(tail.start, 3);
    assert!(!tail.messages[0].truncated);
    assert_eq!(tail.messages[0].text, oversized_answer);

    // Stepping back must still make progress and deliver the 15,000+ char answer untruncated.
    let older = reader.older(&path, tail.start, true).unwrap();
    assert_eq!(older.start, 0);
    assert_eq!(older.messages.len(), 3);
    assert!(!older.messages[1].truncated);
    assert_eq!(older.messages[1].text, long_markdown);
}

#[test]
fn live_transcript_tracks_qualified_model_switch_and_recap_turn_state() {
    let temp = TempDir::new().unwrap();
    let claude_path = temp.path().join("claude-recap-model.jsonl");
    write_lines(
        &claude_path,
        &[
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-12-03T08:58:25.749Z",
                "message": {
                    "role": "user",
                    "content": "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>cc-ds/deepseek/deepseek-v4.1-flash[1m]</command-args>"
                }
            }),
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-12-03T08:58:25.750Z",
                "message": {
                    "role": "user",
                    "content": "<local-command-stdout>Set model to `deepseek/deepseek-v4.1-flash · 站CC-DS` and saved as your default for new sessions</local-command-stdout>"
                }
            }),
            json!({
                "type": "user",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-12-03T08:59:00.000Z",
                "message": {
                    "role": "user",
                    "content": "<local-command-stdout>Set effort level to high</local-command-stdout>"
                }
            }),
        ],
    );
    let mut reader = Reader::new(ID, CWD);
    reader.update(&claude_path, None).unwrap();
    let after_cmd = reader.page(None, true, None);
    assert!(after_cmd.available);
    assert_eq!(
        after_cmd.runtime_model.as_deref(),
        Some("cc-ds/deepseek/deepseek-v4.1-flash(high)")
    );
    assert_eq!(after_cmd.turn_state, None);
    assert_eq!(after_cmd.messages.len(), 0);

    // User prompt moves turn_state to running and invalidates previous revision.
    write_lines(
        &claude_path,
        &[json!({
            "type": "user",
            "sessionId": ID,
            "cwd": CWD,
            "timestamp": "2026-12-03T09:00:00.000Z",
            "message": { "role": "user", "content": "介绍当前目录结构" }
        })],
    );
    reader.update(&claude_path, None).unwrap();
    let running_page = reader.page(None, true, Some(&after_cmd.revision));
    assert!(!running_page.unchanged);
    assert_eq!(running_page.turn_state.as_deref(), Some("running"));
    assert_eq!(running_page.turn_settled_seq, None);

    // preventedContinuation=true keeps turn_state at running.
    write_lines(
        &claude_path,
        &[json!({
            "type": "system",
            "subtype": "stop_hook_summary",
            "preventedContinuation": true,
            "timestamp": "2026-12-03T09:00:10.000Z"
        })],
    );
    reader.update(&claude_path, None).unwrap();
    let blocked_stop = reader.page(None, true, Some(&running_page.revision));
    assert_eq!(blocked_stop.turn_state.as_deref(), Some("running"));

    // Assistant end_turn + stop_hook_summary + turn_duration settle turn_state -> idle.
    write_lines(
        &claude_path,
        &[
            json!({
                "type": "assistant",
                "sessionId": ID,
                "cwd": CWD,
                "timestamp": "2026-12-03T09:01:26.660Z",
                "message": {
                    "role": "assistant",
                    "model": "cc-ds/deepseek/deepseek-v4.1-flash",
                    "stop_reason": "end_turn",
                    "content": [{ "type": "text", "text": "已完成目录梳理。" }]
                }
            }),
            json!({
                "type": "system",
                "subtype": "stop_hook_summary",
                "preventedContinuation": false,
                "timestamp": "2026-12-03T09:01:27.164Z"
            }),
            json!({
                "type": "system",
                "subtype": "turn_duration",
                "durationMs": 87164,
                "timestamp": "2026-12-03T09:01:27.171Z"
            }),
        ],
    );
    reader.update(&claude_path, None).unwrap();
    let settled_page = reader.page(None, true, Some(&blocked_stop.revision));
    assert!(!settled_page.unchanged);
    assert_eq!(settled_page.turn_state.as_deref(), Some("idle"));
    assert_eq!(settled_page.turn_settled_seq, Some(1));

    // away_summary (※ recap:) projects as role="system" with trailing config hint stripped.
    write_lines(
        &claude_path,
        &[json!({
            "type": "system",
            "subtype": "away_summary",
            "content": "你要求我梳理当前工作区目录结构。我已列出全部子仓库与用途。 (turn off recaps in /config)",
            "timestamp": "2026-12-03T09:04:38.693Z",
            "sessionId": ID,
            "cwd": CWD
        })],
    );
    reader.update(&claude_path, None).unwrap();
    let recap_page = reader.page(None, true, Some(&settled_page.revision));
    assert!(!recap_page.unchanged);
    assert_eq!(recap_page.turn_state.as_deref(), Some("idle"));
    assert_eq!(recap_page.turn_settled_seq, Some(1));
    let recap = recap_page.messages.last().unwrap();
    assert_eq!(recap.role, "system");
    assert_eq!(
        recap.text,
        "你要求我梳理当前工作区目录结构。我已列出全部子仓库与用途。"
    );
    assert_eq!(recap.at.as_deref(), Some("2026-12-03T09:04:38.693Z"));
    assert_eq!(recap.parts.as_ref().unwrap()[0].kind, "recap");

    let text_only_recap = reader.page(None, false, None);
    assert_eq!(text_only_recap.messages.last().unwrap().role, "system");
    assert!(text_only_recap.messages.last().unwrap().parts.is_none());

    // Codex event_msg task_started -> running, task_complete -> idle and invalidates revision.
    let codex_path = temp.path().join("codex-lifecycle.jsonl");
    write_lines(
        &codex_path,
        &[
            json!({"type":"session_meta","payload":{"id":ID,"cwd":CWD}}),
            json!({"type":"event_msg","payload":{"type":"task_started"}}),
        ],
    );
    let mut codex_reader = Reader::new(ID, CWD);
    codex_reader.update(&codex_path, None).unwrap();
    let codex_running = codex_reader.page(None, true, None);
    assert_eq!(codex_running.turn_state.as_deref(), Some("running"));
    assert_eq!(codex_running.turn_settled_seq, None);

    write_lines(
        &codex_path,
        &[json!({"type":"event_msg","payload":{"type":"task_complete"}})],
    );
    codex_reader.update(&codex_path, None).unwrap();
    let codex_idle = codex_reader.page(None, true, Some(&codex_running.revision));
    assert!(!codex_idle.unchanged);
    assert_eq!(codex_idle.turn_state.as_deref(), Some("idle"));
    assert_eq!(codex_idle.turn_settled_seq, Some(1));
}
