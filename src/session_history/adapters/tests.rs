use super::*;
use crate::session_history::reader::ScanMode;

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
        let (entries, stats) = scan(kind, root, vec![], ScanMode::Fast, &|| true);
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
        let (entries, _) = scan(kind, root, entries, ScanMode::Fast, &|| true);
        assert_eq!(entries[0].id, id);
        if kind == Kind::Kimi {
            write(
                root,
                "session_index.jsonl",
                r#"{"sessionId":"x","deleted":true}"#,
            );
            assert!(scan(kind, root, entries, ScanMode::Fast, &|| true).0.is_empty());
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
    let (entries, _) = scan(Kind::Antigravity, root, vec![], ScanMode::Fast, &|| true);
    assert_eq!(entries[0].title, "full answer");
    write(
        &logs,
        "transcript_full.jsonl",
        r#"{"source":"MODEL","type":"PLANNER_RESPONSE","step_index":2,"status":"DONE","content":"wrong step"}"#,
    );
    let (entries, _) = scan(Kind::Antigravity, root, entries, ScanMode::Fast, &|| true);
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
    let (entries, _) = scan(Kind::Copilot, root, vec![], ScanMode::Fast, &|| true);
    write(
        root,
        "x/events.jsonl",
        r#"{"type":"user.message","data":{"content":"second"}}"#,
    );
    assert!(search(&entries[0], "first", &|| true).is_err());
    assert_eq!(
        scan(Kind::Copilot, root, entries, ScanMode::Fast, &|| true).0[0].title,
        "second"
    );
}

#[test]
fn sidecar_stamp_caches_and_invalidates_grok_cline_and_opencode() {
    let grok_tmp = tempfile::tempdir().unwrap();
    let grok_root = grok_tmp.path();
    write(
        grok_root,
        "x/updates.jsonl",
        r#"{"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"text":"u"}}}}
{"update":{"sessionUpdate":"agent_message_chunk","content":"a"}}"#,
    );
    write(
        grok_root,
        "x/summary.json",
        r#"{"info":{"id":"x","title":"initial grok"}}"#,
    );
    let (entries, _) = scan(Kind::Grok, grok_root, vec![], ScanMode::Fast, &|| true);
    assert_eq!(entries[0].title, "initial grok");
    assert!(entries[0].sidecar_stamp.is_some());
    let (reused, _) = scan(Kind::Grok, grok_root, entries, ScanMode::Fast, &|| true);
    assert_eq!(reused[0].title, "initial grok");
    write(
        grok_root,
        "x/summary.json",
        r#"{"info":{"id":"x","title":"updated grok summary"}}"#,
    );
    let (refreshed, _) = scan(Kind::Grok, grok_root, reused, ScanMode::Fast, &|| true);
    assert_eq!(refreshed[0].title, "updated grok summary");

    let cline_tmp = tempfile::tempdir().unwrap();
    let cline_root = cline_tmp.path();
    write(
        cline_root,
        "t1/api_conversation_history.json",
        r#"[{"role":"user","content":"hello"}]"#,
    );
    write(
        cline_root,
        "t1/task_metadata.json",
        r#"{"task":"cline one"}"#,
    );
    let (entries, _) = scan(Kind::Cline, cline_root, vec![], ScanMode::Fast, &|| true);
    assert_eq!(entries[0].title, "cline one");
    assert!(entries[0].sidecar_stamp.is_some());
    write(
        cline_root,
        "t1/task_metadata.json",
        r#"{"task":"cline two updated"}"#,
    );
    let (updated, _) = scan(Kind::Cline, cline_root, entries, ScanMode::Fast, &|| true);
    assert_eq!(updated[0].title, "cline two updated");

    let oc_tmp = tempfile::tempdir().unwrap();
    let db = oc_tmp.path().join("opencode.db");
    crate::sqlite::execute_batch_for_test(
        &db,
        "CREATE TABLE session(id,directory,title,time_updated);
         CREATE TABLE message(id,session_id,time_created,data);
         CREATE TABLE part(id,session_id,message_id,time_created,data);
         INSERT INTO session VALUES ('ses_One','demo','first title',100);
         INSERT INTO message VALUES ('m1','ses_One',100,'{\"role\":\"user\"}');
         INSERT INTO part VALUES ('p1','ses_One','m1',100,'{\"type\":\"text\",\"text\":\"hi\"}');",
    )
    .unwrap();
    let (rows, _) = scan(Kind::OpenCode, &db, vec![], ScanMode::Fast, &|| true);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].sidecar_stamp.is_some());
    let (cached, _) = scan(Kind::OpenCode, &db, rows, ScanMode::Fast, &|| true);
    assert_eq!(cached.len(), 1);
    crate::sqlite::execute_batch_for_test(
        &db,
        "INSERT INTO session VALUES ('ses_Two','demo','second title',200);
         INSERT INTO message VALUES ('m2','ses_Two',200,'{\"role\":\"user\"}');
         INSERT INTO part VALUES ('p2','ses_Two','m2',200,'{\"type\":\"text\",\"text\":\"yo\"}');",
    )
    .unwrap();
    let (reloaded, _) = scan(Kind::OpenCode, &db, cached, ScanMode::Verify, &|| true);
    assert_eq!(reloaded.len(), 2);
}
