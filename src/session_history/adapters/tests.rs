use super::*;

fn write(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

#[test]
fn history_locations_follow_application_support_and_cli_layouts() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("用户 Home");
    let app = home.join("Library/Application Support");
    let detect = |kind: Kind| kind.detect_in(&home, Some(&app));
    let db = home.join(".local/share/opencode/opencode.db");
    let cline = app.join("Code/User/globalStorage/saoudrizwan.claude-dev");
    let kiro = home.join(".kiro/workspace-sessions");
    let cursor = home.join(".cursor/projects");
    assert!(detect(Kind::OpenCode).is_none());
    fs::create_dir_all(db.parent().unwrap())?;
    fs::write(&db, [])?;
    for path in [&cline, &kiro, &cursor] {
        fs::create_dir_all(path)?;
    }
    assert_eq!(detect(Kind::OpenCode), Some(db));
    assert_eq!(detect(Kind::Cline), Some(cline));
    assert_eq!(detect(Kind::Kiro), Some(kiro));
    assert_eq!(detect(Kind::Cursor), Some(cursor));
    Ok(())
}

#[test]
fn read_only_sources_index_and_search_conversation_text() {
    for (kind, relative, content) in [
        (
            Kind::Gemini,
            "tmp/hash/chats/session-x.json",
            r#"{"sessionId":"x","messages":[{"type":"user","content":[{"text":"你好"}]},{"type":"gemini","content":"answer"}]}"#,
        ),
        (
            Kind::Copilot,
            "x/events.jsonl",
            r#"{"type":"session.start","data":{"sessionId":"x"}}
{"type":"user.message","data":{"content":"你好"}}
{"type":"assistant.message","data":{"content":"answer"}}"#,
        ),
        (
            Kind::Antigravity,
            "brain/x/.system_generated/logs/transcript.jsonl",
            r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>你好</USER_REQUEST>"}
{"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"answer"}"#,
        ),
        (
            Kind::Grok,
            "x/updates.jsonl",
            r#"{"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"text":"你好"}}}}
{"update":{"sessionUpdate":"agent_message_chunk","content":"ans"}}
{"sessionUpdate":"agent_message_chunk","content":"wer"}"#,
        ),
        (
            Kind::Kimi,
            "sessions/work/x/agents/main/wire.jsonl",
            r#"{"type":"turn.prompt","input":"你好"}
{"type":"context.append_message","message":{"role":"user","content":"你好"}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"answer"}}}
{"type":"context.append_message","message":{"role":"assistant","content":"answer"}}"#,
        ),
        (
            Kind::Pi,
            "work/x.jsonl",
            r#"{"type":"session","id":"x"}
{"type":"message","message":{"role":"user","content":"你好"}}
{"type":"message","message":{"role":"assistant","content":[{"type":"thinking","text":"secret"},{"type":"text","text":"answer"}]}}"#,
        ),
        (
            Kind::Omp,
            "work/x.jsonl",
            r#"{"type":"session","id":"x"}
{"type":"message","message":{"role":"user","content":"你好"}}
{"type":"message","message":{"role":"assistant","content":[{"type":"thinking","text":"secret"},{"type":"text","text":"answer"}]}}"#,
        ),
        (
            Kind::Kiro,
            "work/x.json",
            r#"{"sessionId":"x","history":[{"message":{"role":"user","content":"你好"}},{"message":{"role":"assistant","content":"answer"}}]}"#,
        ),
        (
            Kind::Cursor,
            "project/agent-transcripts/x/x.jsonl",
            r#"{"role":"user","message":{"content":[{"type":"text","text":"你好"}]}}
{"role":"assistant","message":{"content":[{"type":"text","text":"answer"}]}}"#,
        ),
        (
            Kind::Cline,
            "tasks/x/api_conversation_history.json",
            r#"[{"role":"user","content":"你好"},{"role":"assistant","content":"answer"}]"#,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, relative, content);
        if kind == Kind::Grok {
            write(root, "x/summary.json", r#"{"info":{"id":"x"}}"#);
        }
        let (entries, stats) = scan(kind, root, vec![], &|| true);
        assert_eq!(stats.shown, 1, "{kind:?}");
        let entry = &entries[0];
        assert_eq!(entry.title, "你好", "{kind:?}");
        assert_eq!(entry.message_count, 2);
        assert_eq!(entry.adapter, Some(kind));
        assert!(!entry.native_source);
        assert_eq!(
            search(entry, "ANSWER", &|| true).unwrap().as_deref(),
            Some("answer")
        );
        assert!(search(entry, "secret", &|| true).unwrap().is_none());
        assert_eq!(fs::read_to_string(entry.path()).unwrap(), content);
        let id = entry.id;
        let (entries, _) = scan(kind, root, entries, &|| true);
        assert_eq!(entries[0].id, id);
        if kind == Kind::Kimi {
            write(
                root,
                "session_index.jsonl",
                r#"{"sessionId":"x","deleted":true}"#,
            );
            assert!(scan(kind, root, entries, &|| true).0.is_empty());
        }
    }
}

#[test]
fn truncated_antigravity_requires_matching_record_in_full_log() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let logs = root.join("brain/conv/.system_generated/logs");
    write(
        &logs,
        "transcript.jsonl",
        r#"{"source":"MODEL","type":"PLANNER_RESPONSE","step_index":1,"status":"DONE","content":"<truncated 50 bytes>"}"#,
    );
    write(
        &logs,
        "transcript_full.jsonl",
        r#"{"source":"MODEL","type":"PLANNER_RESPONSE","step_index":1,"status":"DONE","content":"full answer"}"#,
    );
    let (entries, _) = scan(Kind::Antigravity, root, vec![], &|| true);
    assert_eq!(entries[0].title, "full answer");
    write(
        &logs,
        "transcript_full.jsonl",
        r#"{"source":"MODEL","type":"PLANNER_RESPONSE","step_index":2,"status":"DONE","content":"wrong step"}"#,
    );
    let (entries, _) = scan(Kind::Antigravity, root, entries, &|| true);
    assert_eq!(entries[0].title, "<truncated 50 bytes>");
    assert!(entries[0].partial);
}

#[test]
fn changed_source_invalidates_detail_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "x/events.jsonl",
        r#"{"type":"user.message","data":{"content":"first"}}"#,
    );
    let (entries, _) = scan(Kind::Copilot, root, vec![], &|| true);
    write(
        root,
        "x/events.jsonl",
        r#"{"type":"user.message","data":{"content":"second"}}"#,
    );
    assert!(search(&entries[0], "first", &|| true).is_err());
    assert_eq!(
        scan(Kind::Copilot, root, entries, &|| true).0[0].title,
        "second"
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn antigravity_loads_workspace_cwd_from_wal_summaries_db() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("antigravity-cli");
    let conv_a = "11111111-2222-4333-8444-555555555555";
    let conv_b = "66666666-7777-4888-8999-aaaaaaaaaaaa";
    let transcript = r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>hello</USER_REQUEST>"}
{"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"world"}"#;
    write(
        &root,
        &format!("brain/{conv_a}/.system_generated/logs/transcript.jsonl"),
        transcript,
    );
    write(
        &root,
        &format!("brain/{conv_b}/.system_generated/logs/transcript.jsonl"),
        transcript,
    );
    #[cfg(windows)]
    let (uri_a, uri_b, expected) = (
        r#"["file:///F:/work/code/rust/CLI-Manager"]"#,
        r#"["file:///f%3A/work/code/rust/CLI-Manager"]"#,
        Path::new(r"F:\work\code\rust\CLI-Manager"),
    );
    #[cfg(not(windows))]
    let (uri_a, uri_b, expected) = (
        r#"["file:///tmp/cli-manager"]"#,
        r#"["file:///tmp/cli-manager"]"#,
        Path::new("/tmp/cli-manager"),
    );
    crate::sqlite::execute_batch_for_test(
        &root.join("conversation_summaries.db"),
        &format!(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, workspace_uris TEXT NOT NULL);
             INSERT INTO conversation_summaries VALUES ('{conv_a}', '{uri_a}'), ('{conv_b}', '{uri_b}');"
        ),
    )?;
    let (entries, stats) = scan(Kind::Antigravity, &root, vec![], &|| true);
    assert!(!stats.unavailable);
    assert_eq!(entries.len(), 2);
    for entry in entries {
        let cwd = entry.cwd.as_deref().expect("resolved antigravity cwd");
        assert!(
            super::super::reader::same_directory(cwd, expected),
            "unexpected cwd: {}",
            cwd.display()
        );
    }
    Ok(())
}
