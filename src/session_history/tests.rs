use super::{
    Sessions,
    parse::parse,
    reader::{self, Sources},
};
use crate::model::Tool;
use serde_json::json;
use std::fs;

#[test]
fn only_consistent_session_metadata_can_supply_a_codex_provider_id() {
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let metadata =
        |provider| json!({"type":"session_meta","payload":{"id":sid,"model_provider":provider}});
    let head = metadata(json!("custom"));
    for second in [json!("other"), json!(true), json!({"name":"custom"})] {
        let bytes = format!("{head}\n{}", metadata(second));
        assert!(
            parse(Tool::Codex, bytes.as_bytes(), || true)
                .identity
                .value()
                .is_none()
        );
    }
    let data = format!("{head}\n{head}");
    let parsed = parse(Tool::Codex, data.as_bytes(), || true);
    assert_eq!(parsed.identity.value(), Some(sid));
    assert_eq!(parsed.model_provider.as_deref(), Some("custom"));

    let data = format!(
        r#"{{"type":"session_meta","payload":{{"id":"{sid}"}}}}
{{"type":"turn_context","payload":{{"model_provider":"other"}}}}
{{"type":"session_meta","payload":{{"model_provider":"other"}}}}"#
    );
    assert!(
        parse(Tool::Codex, data.as_bytes(), || true)
            .model_provider
            .is_none()
    );
}

#[test]
fn codex_only_projects_role_text_and_deduplicates_events() {
    let data = r#"{"type":"session_meta","payload":{"cwd":"C:\\work","instructions":"hidden"}}
{"type":"event_msg","payload":{"type":"user_message","message":"问题"}}
{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"internal"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>not user</environment_context>"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"问题"}]}}
{"type":"response_item","payload":{"type":"function_call_output","output":"tool result"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"答复"},{"type":"tool_use","text":"hidden"}]}}
bad json"#;
    let result = parse(Tool::Codex, data.as_bytes(), || true);
    assert_eq!(result.turns.len(), 2);
    assert!(result.turns[0].user);
    assert_eq!(result.turns[0].text, "问题");
    assert!(!result.turns[1].user);
    assert_eq!(result.turns[1].text, "答复");
    assert_eq!(result.malformed, 1);
    let old = br#"{"type":"event_msg","payload":{"type":"agent_message","message":"fallback"}}"#;
    assert_eq!(parse(Tool::Codex, old, || true).turns[0].text, "fallback");
}

#[test]
fn claude_ignores_tool_results_thinking_and_sidechains() {
    let data=br#"{"type":"user","message":{"role":"user","content":"hello"}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"hidden"}}
{"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":"hidden"}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":[{"type":"text","text":"hidden"}]}]}}
{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"A"},{"type":"text","text":"B"}]}}"#;
    let result = parse(Tool::Claude, data, || true);
    assert_eq!(result.turns.len(), 2);
    assert_eq!(result.turns[0].text, "hello");
    assert_eq!(result.turns[1].text, "A\nB");
    assert!(parse(Tool::Codex, data, || true).turns.is_empty());
    let repeated = br#"{"type":"user","message":{"role":"user","content":"hello"}}
"#
    .repeat(150);
    let bounded = parse(Tool::Claude, &repeated, || true);
    assert_eq!(bounded.turns.len(), 120);
    assert!(bounded.limited);
}

#[test]
fn local_sources_are_opt_in_project_scoped_and_read_only() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("项目 sessions");
    let logs = root.join("2026/12/14");
    fs::create_dir_all(&logs)?;
    let project = tmp.path().join("中文 project");
    let file = logs.join("rollout-demo.jsonl");
    let input = format!(
        "{}\n{}\n",
        json!({"type":"session_meta","payload":{"cwd":project}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"synthetic-only"}})
    );
    fs::write(&file, &input)?;
    fs::write(logs.join("ignored.txt"), &input)?;
    fs::write(logs.join("bad.jsonl"), b"not-json\n")?;
    let mut sources = Sources::default();
    assert!(reader::scan(&sources, None, || true).entries.is_empty());
    sources.set(Tool::Codex, Some(root.clone()));
    assert!(sources.valid());
    assert!(!serde_json::to_string(&sources)?.contains("synthetic-only"));
    assert!(reader::scan(&sources, None, || false).entries.is_empty());
    let index = reader::scan(&sources, None, || true);
    assert_eq!(index.entries.len(), 1);
    assert_eq!(index.stats[0].skipped, 1);
    assert!(
        reader::scan(&sources, Some(tmp.path()), || true)
            .entries
            .is_empty()
    );
    let scoped = reader::scan(&sources, Some(&project), || true);
    assert_eq!(scoped.entries.len(), 1);
    assert_eq!(scoped.entries[0].id, index.entries[0].id);
    let item = &index.entries[0];
    let matches = reader::search(&scoped.entries, "synthetic", || true);
    assert_eq!(matches.hits[&item.id], "synthetic-only");
    sources.set(Tool::Codex, None);
    assert!(sources.empty());
    assert_eq!(fs::read_to_string(&file)?, input);
    fs::write(&file, b"new")?;
    let changed = reader::search(&scoped.entries, "synthetic", || true);
    assert!(changed.partial && changed.hits.is_empty());
    sources.set(Tool::Codex, Some(root.join("missing")));
    assert!(reader::scan(&sources, None, || true).stats[0].unavailable);
    sources.set(Tool::Codex, Some("../outside".into()));
    assert!(!sources.valid());
    Ok(())
}

#[test]
fn price_discovery_and_catalog_include_older_sessions() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(root.to_owned()));
    for i in 0..81 {
        let rows = [
            json!({"type":"event_msg","payload":{"type":"user_message","message":"demo"}}),
            json!({"type":"turn_context","payload":{"model":format!("model-{i}")}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{
                "total_token_usage":{"input_tokens":12,"cached_input_tokens":4,"output_tokens":2}
            }}}),
        ];
        fs::write(
            root.join(format!("rollout-{i}.jsonl")),
            rows.map(|row| row.to_string()).join("\n"),
        )?;
    }
    let catalog = reader::catalog(
        &sources,
        None,
        reader::Index::default(),
        || true,
        |_, _, _| {},
    );
    assert_eq!(catalog.entries.len(), 81);
    assert!(!catalog.stats[0].limited);
    let history = sources.price_history(|| true);
    assert!(!history.partial);
    assert_eq!(history.rows.len(), 81);
    assert!(history.rows.values().all(|row| *row == [8, 2, 4, 0]));

    let calls = std::cell::Cell::new(0);
    let cancelled = sources.price_history(|| {
        calls.set(calls.get() + 1);
        calls.get() < 100
    });
    assert!(cancelled.partial && cancelled.rows.is_empty());
    Ok(())
}

#[test]
fn price_discovery_accepts_usage_without_preview_and_marks_skipped_files() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut sources = Sources::default();
    sources.set(Tool::Claude, Some(root.to_owned()));
    let row = json!({"type":"assistant","sessionId":"12345678-9abc-1234-8abc-112233445566",
        "message":{"role":"assistant","model":"claude-demo","usage":{
            "input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4
        }}
    }).to_string();
    fs::write(root.join("a.jsonl"), &row)?;
    assert!(reader::scan(&sources, None, || true).entries.is_empty());
    let one = sources.price_history(|| true);
    assert!(!one.partial);
    assert_eq!(one.rows["claude-demo"], [1, 2, 3, 4]);
    fs::write(root.join("copy.jsonl"), &row)?;
    let duplicate = sources.price_history(|| true);
    assert!(duplicate.partial);
    assert_eq!(duplicate.rows, one.rows);
    fs::File::create(root.join("copy.jsonl"))?.set_len(25 * 1024 * 1024)?;
    let large = sources.price_history(|| true);
    assert!(large.partial);
    assert_eq!(large.rows, one.rows);
    Ok(())
}

#[test]
fn grouped_codex_descendants_are_read_only_and_still_counted() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(root.to_owned()));
    let main = "12345678-abcd-4000-8181-0123456789ab";
    let child = "12345678-abcd-4000-8181-0123456789ac";
    let nested = "12345678-abcd-4000-8181-0123456789ad";
    let file = |id: &str| root.join(format!("rollout-{id}.jsonl"));
    for (id, parent) in [(main, None), (child, Some(main)), (nested, Some(child))] {
        let mut meta = json!({"id":id,"cwd":root});
        if let Some(parent) = parent {
            meta["source"] = json!({"subagent":{"thread_spawn":{"parent_thread_id":parent}}});
        }
        let body=[
            json!({"type":"session_meta","payload":meta}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"fixture"}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":4,"output_tokens":1}}}})
        ].map(|row|row.to_string()).join("\n")+"\n";
        fs::write(file(id), body)?;
    }
    let mut index = reader::scan(&sources, Some(root), || true);
    let entries: Vec<_> = index
        .entries
        .iter()
        .chain(&index.related)
        .cloned()
        .map(|mut e| {
            e.root_id = None;
            e.agent_count = 0;
            e
        })
        .collect();
    assert!(reader::Index::preview(&entries, Some(Tool::Claude), Some(root)).is_none());
    let preview = reader::Index::preview(&entries, Some(Tool::Codex), Some(root)).unwrap();
    assert_eq!(
        (
            preview.entries.len(),
            preview.related.len(),
            preview.entries[0].agent_count
        ),
        (1, 2, 2)
    );
    assert_eq!(
        (
            index.stats[0].shown,
            index.entries.len(),
            index.related.len()
        ),
        (1, 1, 2)
    );
    assert_eq!(index.entries[0].agent_count, 2);
    let id = |native: &str| {
        entries
            .iter()
            .find(|e| e.native_id.as_deref() == Some(native))
            .unwrap()
            .id
    };
    let s = super::Sessions {
        index: index.clone().into(),
        ..Default::default()
    };
    assert_eq!(
        s.archive_order(&[id(main), id(child)]),
        Some(vec![id(nested), id(child), id(main)])
    );
    assert_eq!(
        s.archive_order(&[id(child)]),
        Some(vec![id(nested), id(child)])
    );
    assert_eq!(s.archive_order(&[id(nested)]), Some(vec![id(nested)]));
    assert_eq!(s.archive_order(&[u64::MAX]), None);
    assert_eq!(index.entries[0].agent_source().unwrap().parent, main);
    for entry in &mut index.related {
        entry.native_source = true;
        assert!(!entry.can_resume() && entry.agent_source().is_none());
    }
    index.entries.extend(index.related);
    let report = super::usage::scan(&index.entries, || true);
    assert_eq!(report.totals(), [12, 3, 0, 0]);
    let duplicate = root.join(format!("rollout-copy-{main}.jsonl"));
    fs::copy(file(main), &duplicate)?;
    let index = reader::scan(&sources, None, || true);
    assert_eq!(index.entries.len(), 4);
    assert!(index.related.is_empty());
    fs::remove_file(duplicate)?;
    fs::remove_file(file(main))?;
    let index = reader::scan(&sources, None, || true);
    assert_eq!(index.entries.len(), 2);
    assert!(index.entries.iter().all(|e| e.agent_source().is_none()));
    Ok(())
}

#[test]
fn unproven_codex_subagent_cannot_become_a_resumable_parent() {
    for meta in [
        json!({"source":{"subagent":{"thread_spawn":{}}}}),
        json!({"parent_thread_id":"not-a-uuid"}),
        json!({"parent_thread_id":"12345678-abcd-4000-8181-0123456789ac",
           "source":{"subagent":{"thread_spawn":{"parent_thread_id":"12345678-abcd-4000-8181-0123456789ad"}}}}),
    ] {
        let mut row = json!({"type":"session_meta","payload":meta});
        row["payload"]["id"] = json!("12345678-abcd-4000-8181-0123456789ab");
        let head = parse(Tool::Codex, row.to_string().as_bytes(), || true);
        assert!(head.identity.value().is_none());
    }
}

#[test]
fn usage_deduplicates_per_tool_and_reuses_large_unchanged_copy() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let mut sources = Sources::default();
    for tool in [Tool::Codex, Tool::Claude] {
        let dir = root.join(tool.command());
        fs::create_dir(&dir)?;
        sources.set(tool, Some(dir.clone()));
        let body = if tool == Tool::Codex {
            [json!({"type":"session_meta","payload":{"cwd":root,"id":sid}}),
             json!({"type":"event_msg","payload":{"type":"user_message","message":"Usage"}}),
             json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"output_tokens":20}}}})]
        } else {
            [json!({"type":"user","sessionId":sid,"cwd":root,"message":{"role":"user","content":"Usage"}}),
             json!({"type":"assistant","sessionId":sid,"message":{"role":"assistant","content":"ok","usage":{"input_tokens":30,"output_tokens":40}}}),
             json!({"type":"end"})]
        }.map(|x| x.to_string()).join("\n") + "\n";
        for name in ["a.jsonl", "b.jsonl"] {
            fs::write(dir.join(name), &body)?;
        }
        let large = dir.join("large.jsonl");
        fs::write(&large, &body)?;
        fs::OpenOptions::new()
            .write(true)
            .open(large)?
            .set_len(25 * 1024 * 1024)?;
    }
    let index = reader::scan(&sources, Some(root), || true);
    assert_eq!(index.entries.len(), 6);
    let report = super::usage::scan(&index.entries, || true);
    assert_eq!((report.counted, report.skipped), (2, 4));
    assert_eq!(report.totals(), [40, 60, 0, 0]);
    for name in ["a.jsonl", "b.jsonl"] {
        fs::write(sources.get(Tool::Codex).unwrap().join(name), b"changed")?;
    }
    // 小副本失效后，仍可从未变化的大副本读取有效记录，不丢失 Codex。
    let report = super::usage::scan(&index.entries, || true);
    assert_eq!((report.counted, report.skipped), (2, 4));
    assert_eq!(report.totals(), [40, 60, 0, 0]);
    fs::write(
        sources.get(Tool::Codex).unwrap().join("large.jsonl"),
        b"changed",
    )?;
    let report = super::usage::scan(&index.entries, || true);
    assert_eq!((report.counted, report.skipped), (1, 5));
    assert_eq!(report.totals(), [30, 40, 0, 0]);
    Ok(())
}

#[test]
fn history_metadata_survives_a_workspace_reload_without_record_text() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut prefs = crate::model::Settings::default();
    prefs
        .session_sources
        .set(Tool::Codex, Some(root.to_owned()));
    let path = root.join("rollout-demo.jsonl");
    let write = |text: &str| {
        fs::write(
            &path,
            json!({"type":"event_msg","payload":{"type":"user_message","message":text}})
                .to_string(),
        )
    };
    write("not workspace data")?;
    let index = reader::scan(&prefs.session_sources, None, || true);
    let id = index.entries[0].id;
    let note = super::Note {
        generated: Default::default(),
        alias: "项目测试".into(),
        tags: vec!["test".into()],
        favorite: true,
    };
    prefs.history_notes.insert(id, note.clone());
    prefs.history_width = 328;
    prefs.history_descending = 5;
    let file = root.join("workspace.json");
    prefs.save(&file)?;
    assert!(!fs::read_to_string(&file)?.contains("not workspace data"));
    write("updated first prompt")?;
    let restored = crate::model::Settings::load(&file)?;
    assert_eq!(
        (restored.history_width, restored.history_descending),
        (328, 5)
    );
    let changed = reader::scan(&restored.session_sources, None, || true);
    assert_eq!(
        restored.history_notes.get(&changed.entries[0].id),
        Some(&note)
    );
    Ok(())
}

#[test]
fn blur_drops_preview_and_rejects_late_results() {
    let mut sessions = Sessions::default();
    let sources = Sources::default();
    sessions.indexed = Some((sources.clone(), std::time::Instant::now()));
    let old = sessions.begin();
    let new = sessions.begin();
    assert!(!sessions.finish(&old));
    assert!(sessions.finish(&new));
    let pending = sessions.begin();
    sessions.selected = Some(123);
    sessions.blur();
    assert!(sessions.selected.is_none() && !sessions.finish(&pending));
    assert!(sessions.recent(&sources));
    sessions.indexed.as_mut().unwrap().1 -= std::time::Duration::from_secs(61);
    assert!(!sessions.recent(&sources));
    sessions.invalidate_index();
    assert!(sessions.indexed.is_none());
}

#[cfg(unix)]
#[test]
fn linked_sources_and_nested_links_are_skipped() -> anyhow::Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("logs");
    let other = tmp.path().join("other");
    fs::create_dir(&root)?;
    fs::create_dir(&other)?;
    let file = other.join("demo.jsonl");
    fs::write(
        &file,
        br#"{"type":"user","message":{"role":"user","content":"hidden"}}"#,
    )?;
    symlink(&other, root.join("linked"))?;
    symlink(&file, root.join("shortcut.jsonl"))?;
    let mut sources = Sources::default();
    sources.set(Tool::Claude, Some(root.clone()));
    assert!(reader::scan(&sources, None, || true).entries.is_empty());
    assert!(!reader::directory(&root.join("linked")));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn mac_history_only_matches_system_aliases_and_rechecks_replaced_paths() -> anyhow::Result<()> {
    use std::{os::unix::fs::symlink, path::Path};
    for (left, right, expected) in [
        ("/var/log/example", "/private/var/log/example", true),
        ("/tmp/A", "/private/tmp/a", false),
        ("/tmp/A", "tmp/A", false),
        ("/tmp/A", "/var/A", false),
        ("/tmp2/A", "/private/tmp2/A", false),
        ("/Users/example", "/private/Users/example", false),
    ] {
        assert_eq!(
            reader::same_directory(Path::new(left), Path::new(right)),
            expected
        );
    }
    let tmp = tempfile::tempdir_in("/tmp")?;
    let root = tmp.path().join(".claude/projects");
    let folder = root.join("中:文 项目");
    fs::create_dir_all(&folder)?;
    let file = folder.join("record.jsonl");
    let cwd = tmp.path().canonicalize()?.join("工作区");
    let row = json!({"type":"user", "cwd":cwd,"message":{"role":"user","content":"sample"}});
    fs::write(&file, row.to_string())?;
    let mut sources = Sources::default();
    sources.set_home(Tool::Claude, Some(tmp.path().canonicalize()?));
    sources.set(Tool::Claude, Some(root));
    let index = reader::scan(&sources, Some(&tmp.path().join("工作区")), || true);
    let entry = &index.entries[0];
    assert!(entry.native_source);
    let moved = tmp.path().join("moved");
    fs::rename(&folder, &moved)?;
    symlink(&moved, &folder)?;
    assert!(entry.file.open().is_err());
    fs::remove_file(&folder)?;
    fs::rename(&moved, &folder)?;
    fs::hard_link(&file, tmp.path().join("other"))?;
    assert!(entry.file.open().is_err());
    Ok(())
}

#[test]
fn large_first_line_screenshot_still_extracts_branch_and_resumes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let root = home.join(".claude/projects");
    let proj_dir = root.join("demo");
    let cwd = home.join("workspace");
    fs::create_dir_all(&proj_dir)?;
    fs::create_dir_all(&cwd)?;
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let file = proj_dir.join(format!("{sid}.jsonl"));
    let big_img = "A".repeat(320 * 1024);
    let line0 = json!({
        "type": "user",
        "sessionId": sid,
        "cwd": cwd,
        "gitBranch": "feat/gpui-test",
        "timestamp": "2026-12-25T09:00:00Z",
        "message": {
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": big_img}},
                {"type": "text", "text": "截图提问"}
            ]
        }
    });
    let line1 = json!({
        "type": "assistant",
        "sessionId": sid,
        "timestamp": "2026-12-25T09:00:05Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": "收到"}]}
    });
    fs::write(&file, format!("{line0}\n{line1}\n"))?;

    let mut sources = Sources::default();
    sources.set_home(Tool::Claude, Some(home.to_owned()));
    sources.set(Tool::Claude, Some(root.clone()));
    let index = reader::scan(&sources, None, || true);
    assert_eq!(index.entries.len(), 1);
    let entry = &index.entries[0];
    assert!(entry.native_source);
    assert_eq!(entry.native_id.as_deref(), Some(sid));
    assert_eq!(entry.branch.as_deref(), Some("feat/gpui-test"));
    assert_eq!(entry.title, "截图提问");

    let args = super::resume::Resume::for_test(entry.clone()).arguments(
        Tool::Claude,
        "",
        Some(home),
        crate::model::Language::Chinese,
        None,
    )?;
    assert_eq!(args, format!("--resume {sid}"));

    let source = entry.agent_source().expect("valid native parent");
    let restart_args = super::resume::Resume::restart(
        &source,
        "",
        Some(home),
        crate::model::Language::Chinese,
        None,
    )?;
    assert_eq!(restart_args, format!("--resume {sid}"));
    Ok(())
}

#[test]
fn claude_subagent_is_grouped_read_only_and_excluded_from_usage() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let root = home.join(".claude/projects");
    let proj_dir = root.join("demo");
    let cwd = home.join("workspace");
    let sid = "abcdef12-3456-4789-8abc-1234567890ef";
    let sub_dir = proj_dir.join(sid).join("subagents");
    fs::create_dir_all(&sub_dir)?;
    fs::create_dir_all(&cwd)?;

    let parent_file = proj_dir.join(format!("{sid}.jsonl"));
    let parent_rows = [
        json!({"type":"user","sessionId":sid,"cwd":cwd,"timestamp":"2026-12-25T10:00:00Z","message":{"role":"user","content":"主任务"}}),
        json!({"type":"assistant","sessionId":sid,"timestamp":"2026-12-25T10:00:05Z","message":{"role":"assistant","model":"claude-sonnet-4","usage":{"input_tokens":10,"output_tokens":2},"content":[{"type":"text","text":"主回答"}]}}),
    ];
    fs::write(&parent_file, parent_rows.map(|r| r.to_string()).join("\n") + "\n")?;

    let sub_file = sub_dir.join("agent-child1.jsonl");
    let sub_rows = [
        json!({"type":"user","isSidechain":true,"sessionId":sid,"cwd":cwd,"timestamp":"2026-12-25T10:05:00Z","message":{"role":"user","content":"子代理问题"}}),
        json!({"type":"assistant","isSidechain":true,"sessionId":sid,"timestamp":"2026-12-25T10:05:05Z","message":{"role":"assistant","model":"claude-sonnet-4","usage":{"input_tokens":999,"output_tokens":999},"content":[{"type":"text","text":"子代理答案"}]}}),
    ];
    fs::write(&sub_file, sub_rows.map(|r| r.to_string()).join("\n") + "\n")?;

    let mut sources = Sources::default();
    sources.set_home(Tool::Claude, Some(home.to_owned()));
    sources.set(Tool::Claude, Some(root));
    let index = reader::scan(&sources, None, || true);
    assert_eq!(index.entries.len(), 1);
    assert_eq!(index.stats[1].shown, 1);
    assert_eq!(index.entries[0].agent_count, 1);
    assert_eq!(index.related.len(), 1);

    let sub = &index.related[0];
    assert_eq!(sub.root_id, Some(index.entries[0].id));
    assert_eq!(sub.parent_id.as_deref(), Some(sid));
    assert!(sub.is_claude_subagent());
    assert!(!sub.deletable());
    assert!(!sub.can_resume());
    assert!(sub.agent_source().is_none());

    let sessions = Sessions {
        index: index.clone().into(),
        ..Default::default()
    };
    assert!(sessions.archive_order(&[sub.id]).is_none());

    let doc = super::transcript::TestDocument::scan(sub.clone(), &|| true)?;
    assert_eq!(doc.messages, 2);
    let ids = doc.indexes(
        super::transcript::View::Conversation,
        super::transcript::TestFilter::All,
        false,
    );
    let page = doc.page(&ids, 0, "", &|| true)?;
    assert_eq!(page.cards.len(), 2);
    assert_eq!(page.cards[0].body, "子代理问题");
    assert!(doc.usage(&|| true)?.is_none());

    let price_history = sources.price_history(|| true);
    assert_eq!(price_history.rows["claude-sonnet-4"], [10, 2, 0, 0]);
    Ok(())
}
