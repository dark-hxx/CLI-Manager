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
fn handoff_item_completed_dialogue_matches_title_details_and_search() -> anyhow::Result<()> {
    let user = |text| json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":text}]}}});
    let rows = [
        user("<user_instructions>injected"),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"从手机继续"}}),
        user("从手机继续"),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"移动端回应"}]}}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","content":[{"type":"text","text":"hidden"}]}}}),
        user("从手机继续"),
    ];
    let text = rows.map(|row| row.to_string()).join("\n");
    let (_tmp, entry) = fixture(Tool::Codex, &text)?;
    assert_eq!(entry.message_count, 3);
    assert_eq!(entry.title, "从手机继续");
    let doc = Document::scan(entry, &|| true)?;
    assert_eq!(doc.messages, 3);
    assert_eq!(doc.turns, 2);
    let ids = doc.indexes(View::Conversation, Filter::All, false);
    assert_eq!(doc.search(&ids, "移动端", &|| true)?, [1]);
    assert!(doc.search(&ids, "hidden", &|| true)?.is_empty());
    Ok(())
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
    let parts = crate::subagents::markdown_with(
        "# Title\n> **中文** and `code`\n```rs\n  fn code() {}\n```",
        "Consolas",
        crate::style::Theme::new(false),
        13.,
        &|plain, _, _| {
            let hits = document::ranges(&plain, "CODE", 100);
            assert!(hits.iter().all(|hit| &plain[hit.clone()] == "code"));
            seen.borrow_mut().push((plain, hits.len()));
            gpui::Empty.into_any_element()
        },
    );
    assert_eq!(parts.len(), 3);
    assert_eq!(
        seen.into_inner(),
        [
            ("Title".to_owned(), 0),
            ("▎ 中文 and code".to_owned(), 1),
            ("  fn code() {}".to_owned(), 1)
        ]
    );
}
