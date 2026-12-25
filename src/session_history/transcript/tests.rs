use super::*;
use crate::model::Tool;
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
};

fn fixture(tool: Tool, content: &str) -> anyhow::Result<(tempfile::TempDir, reader::Entry)> {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("test.jsonl"), content)?;
    let mut sources = reader::Sources::default();
    sources.set(tool, Some(temp.path().to_path_buf()));
    let item = reader::scan(&sources, None, || true).entries.pop().unwrap();
    Ok((temp, item))
}

#[test]
fn page_search_and_jump_across_1906_messages_reject_late_or_changed_files() -> anyhow::Result<()> {
    let mut text = String::new();
    let message = "问🦀".repeat(485);
    for i in 1..=1906 {
        let role = if i % 2 == 1 { "user" } else { "assistant" };
        let needle = if matches!(i, 72 | 1709 | 1906) {
            "éVE资料"
        } else {
            ""
        };
        text.push_str(&format!(
            "{}\n",
            json!({"type":role,"message":{"role":role,"content":format!("{i}. {message}{needle}")}})
        ));
    }
    assert!(text.len() > 4 * 1024 * 1024);
    let (_tmp, entry) = fixture(Tool::Claude, &text)?;
    assert_eq!(entry.message_count, 1906);
    assert_eq!(
        Document::scan(entry.clone(), &|| false)
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::Interrupted
    );
    let doc = Document::scan(entry, &|| true)?;
    assert_eq!(doc.messages, 1906);
    let ids = doc.indexes(View::Conversation, Filter::All, false);
    let first = doc.page(&ids, 0, "", &|| true)?;
    assert_eq!(first.cards.len(), PAGE);
    assert!(first.cards[0].body.starts_with("1. "));
    let hits = doc.search(&ids, "Éve资料", &|| true)?;
    assert_eq!(hits, [71, 1708, 1905]);
    let last = doc.page(&ids, hits[2], "Éve资料", &|| true)?;
    assert_eq!(last.start, 1760);
    assert_eq!(last.cards.len(), 146);
    let scroll = ListState::new(PAGE, ListAlignment::Top, px(200.));
    let mut state = Transcript {
        page: first,
        scroll: Some(scroll.clone()),
        ..Default::default()
    };
    for start in (PAGE..ids.len()).step_by(PAGE) {
        state.extend_page(doc.page(&ids, start, "", &|| true)?);
        assert!(state.page.cards.len() <= 3 * PAGE);
        assert_eq!(state.page.cards[0].index, state.page.start);
    }
    assert_eq!(state.page.cards.last().unwrap().index, 1905);
    scroll.scroll_to(ListOffset {
        item_ix: 4,
        offset_in_item: px(10.),
    });
    let before = state.page.start;
    state.extend_page(doc.page(&ids, before - PAGE, "", &|| true)?);
    assert_eq!(state.page.start, before - PAGE);
    assert_eq!(state.page.cards.len(), 3 * PAGE);
    assert_eq!(scroll.logical_scroll_top().item_ix, PAGE + 4);
    let desc = doc.indexes(View::Conversation, Filter::All, true);
    assert!(
        doc.page(&desc, 0, "", &|| true)?.cards[0]
            .body
            .starts_with("1906. ")
    );
    assert_eq!(doc.indexes(View::Prompts, Filter::All, false).len(), 953);
    assert!(doc.search(&ids, "Éve资料", &|| false).is_err());
    fs::write(doc.item.path(), "changed")?;
    assert!(doc.full(0).is_err());
    assert!(doc.page(&ids, 0, "", &|| true).is_err());
    Ok(())
}

#[test]
fn codex_deduplicates_events_and_projects_tool_patch_and_context() -> anyhow::Result<()> {
    let id = "11111111-1111-4111-8111-111111111111";
    let rows = [
        json!({"type":"session_meta","payload":{"id":id}}),
        json!({"type":"turn_context","payload":{"model":"gpt-5"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"twice"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hello"}]}}),
        json!({"type":"response_item","payload":{"type":"reasoning","encrypted_content":"do not display"}}),
        json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","input":"*** Begin Patch\n*** Update File: path.txt\n-removed\n+new\n*** End Patch"}}),
        json!({"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","arguments":"{\"message\":\"任务\"}"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"Process exited with code 1"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"ok"}]}}),
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":300,"cached_input_tokens":20,"output_tokens":40},"last_token_usage":{"input_tokens":200},"model_context_window":1024}}}),
    ];
    let content = rows
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<String>();
    let (_dir, item) = fixture(Tool::Codex, &content)?;
    let doc = Document::scan(item, &|| true)?;
    assert_eq!(
        (doc.turns, doc.messages, doc.calls, doc.changes, doc.errors),
        (1, 2, 2, 1, 1)
    );
    let all = doc.indexes(View::Raw, Filter::All, false);
    assert!(doc.search(&all, "twice", &|| true)?.is_empty());
    assert!(doc.search(&all, "do not display", &|| true)?.is_empty());
    assert_eq!(doc.indexes(View::Subtasks, Filter::All, false).len(), 1);
    let changed = doc.indexes(View::Changes, Filter::All, false);
    assert_eq!(doc.indexes(View::Process, Filter::Files, false), changed);
    assert!(doc.full(changed[0])?.contains("+new"));
    let report = doc.usage(&|| true)?.unwrap();
    assert_eq!(report.totals(), [280, 40, 20, 0]);
    assert_eq!(report.context, Some((200, Some(1024))));
    Ok(())
}

#[test]
fn claude_blocks_project_edits_and_drop_embedded_images() -> anyhow::Result<()> {
    let long = format!("{}end", "长".repeat(12000));
    let row = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"text","text":long},
        {"type":"tool_use","name":"Edit","input":{"file_path":"src/main.rs","old_string":"abc","new_string":"new"}},
        {"type":"tool_use","name":"Agent","input":{"description":"audit"}},
        {"type":"image","source":{"data":"ignored"}}
    ]}});
    let (_dir, item) = fixture(Tool::Claude, &row.to_string())?;
    let doc = Document::scan(item, &|| true)?;
    let tool_ids = doc.indexes(View::Tools, Filter::All, false);
    assert_eq!(tool_ids.len(), 2);
    let ids = doc.indexes(View::Changes, Filter::All, false);
    assert_eq!(doc.full(ids[0])?, "-abc\n+new\n");
    let page = doc.page(&[0], 0, "end", &|| true)?;
    assert!(page.cards[0].clipped && page.cards[0].body.ends_with("end"));
    assert_eq!(doc.full(0)?, long);
    assert_eq!(doc.indexes(View::Canvas, Filter::Tools, false), tool_ids);
    Ok(())
}

#[test]
fn oversized_record_skips_until_next_newline_and_offsets_match() -> io::Result<()> {
    use std::io::Seek;
    let mut file = tempfile::tempfile()?;
    file.write_all(b"\xef\xbb\xbfabc\r\n")?;
    file.write_all(&vec![b'A'; LINE_LIMIT + 1])?;
    file.write_all(b"\nlast")?;
    file.rewind()?;
    let mut seen = vec![];
    assert!(read_lines(&mut file, &|| true, |at, line| {
        seen.push((at, line.to_vec()));
        true
    })?);
    assert_eq!(
        seen,
        [
            (0, b"\xef\xbb\xbfabc\r".to_vec()),
            (LINE_LIMIT as u64 + 10, b"last".to_vec())
        ]
    );
    Ok(())
}

#[test]
fn unicode_case_mapping_preserves_highlight_boundaries() {
    let words = "İAn 样例 😎 Éve / éve!";
    let marks = document::ranges(words, "ÉVE", 5);
    assert_eq!(
        marks.iter().map(|m| &words[m.clone()]).collect::<Vec<_>>(),
        ["Éve", "éve"]
    );
    assert_eq!(document::ranges(words, "i", 1).first(), Some(&(0..2)));
    let mut state = Transcript::default();
    let old = state.begin();
    let next = state.begin();
    assert_eq!(old.strong_count(), 0);
    assert_eq!(next.strong_count(), 1);
}

#[test]
fn markdown_search_sees_the_visible_text_not_original_markup_offsets() {
    use std::cell::RefCell;
    let seen = RefCell::new(Vec::new());
    let parts = crate::subagents::markdown_with_search(
        "# Title\n> **中文** and `code`\n```rs\n  fn code() {}\n```",
        "Consolas",
        crate::style::Theme::new(false),
        13.,
        &|plain| {
            seen.borrow_mut().push(plain.to_owned());
            document::ranges(plain, "CODE", 100)
                .into_iter()
                .map(|range| (range, gpui::HighlightStyle::default()))
                .collect()
        },
    );
    assert_eq!(parts.len(), 3);
    assert_eq!(
        seen.into_inner(),
        ["Title", "▎ 中文 and code", "  fn code() {}"]
    );
}

#[test]
fn turn_token_usage_dedupes_claude_and_deltas_codex() -> anyhow::Result<()> {
    let claude_rows = [
        json!({"timestamp":"2026-12-25T10:00:00Z","type":"user","message":{"role":"user","content":"hi"}}),
        json!({
            "timestamp":"2026-12-25T10:00:01Z",
            "type":"assistant",
            "requestId":"req_1",
            "message":{
                "id":"msg_1",
                "role":"assistant",
                "model":"claude-sonnet-4",
                "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100},
                "content":[{"type":"text","text":"answer"}]
            }
        }),
        json!({
            "timestamp":"2026-12-25T10:00:02Z",
            "type":"assistant",
            "requestId":"req_1",
            "message":{
                "id":"msg_1",
                "role":"assistant",
                "model":"claude-sonnet-4",
                "usage":{"input_tokens":10,"output_tokens":45,"cache_read_input_tokens":100,"cache_creation_input_tokens":20},
                "content":[{"type":"tool_use","name":"Read","input":{"file_path":"a"}}]
            }
        }),
    ];
    let (_tmp1, entry1) = fixture(Tool::Claude, &(claude_rows.map(|r| r.to_string()).join("\n") + "\n"))?;
    let doc1 = Document::scan(entry1, &|| true)?;
    let a1 = doc1.events.iter().find(|e| e.kind == Kind::Assistant).unwrap();
    assert_eq!(a1.usage, Some([10, 45, 120]));
    assert_eq!(a1.model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(a1.time.len(), 11);

    let codex_rows = [
        json!({"timestamp":"2026-12-25T10:00:00Z","type":"turn_context","payload":{"model":"gpt-5.4"}}),
        json!({"timestamp":"2026-12-25T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":"q1"}}),
        json!({"timestamp":"2026-12-25T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"a1"}}),
        json!({"timestamp":"2026-12-25T10:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":150,"cached_input_tokens":50,"output_tokens":30,"total_tokens":180}}}}),
        json!({"timestamp":"2026-12-25T10:00:04Z","type":"response_item","payload":{"type":"message","role":"user","content":"q2"}}),
        json!({"timestamp":"2026-12-25T10:00:05Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"a2"}}),
        json!({"timestamp":"2026-12-25T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":350,"cached_input_tokens":150,"output_tokens":70,"total_tokens":420}}}}),
    ];
    let (_tmp2, entry2) = fixture(Tool::Codex, &(codex_rows.map(|r| r.to_string()).join("\n") + "\n"))?;
    let doc2 = Document::scan(entry2, &|| true)?;
    let assistants: Vec<_> = doc2
        .events
        .iter()
        .filter(|e| e.kind == Kind::Assistant)
        .collect();
    assert_eq!(assistants.len(), 2);
    assert_eq!(assistants[0].usage, Some([100, 30, 50]));
    assert_eq!(assistants[1].usage, Some([100, 40, 100]));
    assert!(assistants.iter().all(|a| a.model.as_deref() == Some("gpt-5.4")));
    Ok(())
}

#[test]
fn inspect_line_matches_value_decoder_across_claude_codex_and_corrupt() {
    let big_b64 = "A".repeat(300 * 1024);
    let claude_cases = [
        json!({"timestamp":"2026-12-25T10:00:00Z","type":"user","message":{"role":"user","content":[{"type":"image","source":{"data":big_b64}},{"type":"text","text":"  问问 \r"}]}}).to_string(),
        json!({"timestamp":1766656800i64,"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"secret"},{"type":"tool_use","name":"Read","input":{"file_path":"a"}}]}}).to_string(),
        json!({"type":"user","isSidechain":true,"message":{"role":"user","content":"sub"}}).to_string(),
        json!({"type":"user","isMeta":true,"message":{"role":"user","content":"meta"}}).to_string(),
        json!({"type":"user","timestamp":{},"message":{"role":"user","content":123}}).to_string(),
        "123".to_owned(),
    ];
    for allow in [false, true] {
        for raw in &claude_cases {
            let fast = super::decode::inspect_line(Tool::Claude, raw.as_bytes(), allow)
                .unwrap()
                .unwrap();
            let val: serde_json::Value = serde_json::from_str(raw).unwrap();
            assert_eq!(fast.timestamp_ms, super::decode::record_timestamp(&val));
            assert_eq!(
                fast.dialogue,
                super::decode::dialogue_ex(Tool::Claude, &val, allow)
            );
            assert_eq!(
                fast.counts_as_record,
                super::decode::counts_as_record(Tool::Claude, &val, allow)
            );
        }
    }
    let codex_cases = [
        json!({"timestamp":"2026-12-25T10:01:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}).to_string(),
        json!({"type":"response_item","payload":{"type":"function_call","name":"Read","arguments":"{}"}}).to_string(),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"legacy"}}).to_string(),
        json!({"type":"event_msg","payload":{"type":"patch_apply_end","changes":{}}}).to_string(),
    ];
    for raw in &codex_cases {
        let fast = super::decode::inspect_line(Tool::Codex, raw.as_bytes(), false)
            .unwrap()
            .unwrap();
        let val: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(fast.timestamp_ms, super::decode::record_timestamp(&val));
        assert_eq!(
            fast.dialogue,
            super::decode::dialogue_ex(Tool::Codex, &val, false)
        );
        assert_eq!(
            fast.counts_as_record,
            super::decode::counts_as_record(Tool::Codex, &val, false)
        );
    }
    assert!(super::decode::inspect_line(Tool::Claude, b"{bad json", false).is_err());
    assert!(
        super::decode::inspect_line(Tool::Claude, b"   \r", false)
            .unwrap()
            .is_none()
    );
}

#[test]
fn markdown_and_tool_formatting_handle_tables_lists_code_and_windows_paths() {
    use super::markdown::{MdBlock, format_tool_body, parse};
    let theme = crate::style::Theme::new(false);
    let doc = "# 标题\n\n> 引用 **加粗**\n\n- [x] 已完成\n  1. 子项\n\n| 列A | 列B |\n| --- | --- |\n| 值1 | `code` |\n\n```rust\nfn main() {}\n```\n";
    let blocks = parse(doc, theme);
    assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
    assert!(matches!(
        &blocks[1],
        MdBlock::Paragraph { content, quote: true, .. }
            if content.text == "引用 加粗"
            && content.spans.iter().any(|s| s.bold)
    ));
    assert!(matches!(
        &blocks[2],
        MdBlock::Paragraph { content, .. } if content.text.starts_with("☑")
    ));
    assert!(matches!(
        &blocks[3],
        MdBlock::Paragraph { content, indent: 1, .. } if content.text.starts_with("1.")
    ));
    assert!(matches!(&blocks[4], MdBlock::TableRow { header: true, cells } if cells.len() == 2));
    assert!(matches!(&blocks[5], MdBlock::TableRow { header: false, cells } if cells.len() == 2));
    assert!(matches!(
        &blocks[6],
        MdBlock::Code { language, content }
            if language == "rust" && !content.spans.is_empty()
    ));

    let many = "# H\n\npara\n\n".repeat(30);
    assert_eq!(parse(&many, theme).len(), 60);

    assert_eq!(
        format_tool_body(r#"{"file_path":"F:\\github\\cli-m\\.trellis\\index.md"}"#),
        "file_path: F:\\github\\cli-m\\.trellis\\index.md"
    );
    assert!(
        format_tool_body(r#"{"nested":{"a":1}}"#).contains('\n'),
        "nested JSON should pretty-print"
    );
    assert_eq!(format_tool_body("plain arg"), "plain arg");
}

#[test]
fn text_selection_range_and_word_bounds_handle_forward_reverse_and_cjk() {
    let mut sel = TextSelection::default();
    sel.anchor = Some(SelectionPos {
        pos: 2,
        block: 0,
        byte: 3,
    });
    sel.head = Some(SelectionPos {
        pos: 1,
        block: 1,
        byte: 2,
    });
    assert_eq!(sel.range_for(1, 0, 10), None);
    assert_eq!(sel.range_for(1, 1, 10), Some(2..10));
    assert_eq!(sel.range_for(1, 2, 10), Some(0..10));
    assert_eq!(sel.range_for(2, 0, 10), Some(0..3));
    assert_eq!(sel.range_for(2, 1, 10), None);

    assert_eq!(
        TextSelection::word_bounds("hello_world 世界!", 2),
        (0, 11)
    );
    assert_eq!(
        TextSelection::word_bounds("hello_world 世界!", 13),
        (12, 18)
    );
    sel.clear();
    assert!(!sel.has_selection());
    assert_eq!(sel.range_for(1, 1, 10), None);
}
