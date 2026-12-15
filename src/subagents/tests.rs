use super::*;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const PARENT: &str = "12345678-abcd-4000-8181-0123456789ab";

fn fixture(root: &Path) -> std::io::Result<Pane> {
    let header = json!({"type":"session_meta","payload":{"id":PARENT, "cwd":root}});
    fs::write(
        root.join(format!("rollout-{PARENT}.jsonl")),
        format!("{header}\n"),
    )?;
    let mut pane = Pane::new(
        Source {
            tool: Tool::Codex,
            root: root.into(),
            cwd: root.into(),
            parent: PARENT.into(),
            file: PathBuf::new(),
        },
        false,
    );
    pane.after = SystemTime::UNIX_EPOCH;
    Ok(pane)
}

fn child(root: &Path, id: &str) -> std::io::Result<fs::File> {
    let mut file = fs::File::create(root.join(format!("rollout-{id}.jsonl")))?;
    writeln!(
        file,
        "{}",
        json!({"type":"session_meta","payload":{"id":id, "cwd":root, "parent_thread_id":PARENT}})
    )?;
    Ok(file)
}

fn message(body: &str) -> String {
    json!({"type":"response_item","payload":{"type":"message", "role":"assistant",
        "content":[{"type":"output_text","text":body}]}})
    .to_string()
}

fn scan(pane: &mut Pane) -> bool {
    let job = pane.scan(pane.check, true).unwrap();
    pane.accept(job.revision, job.run(|| true), &mut Conversation::default())
}

#[test]
fn only_complete_messages_open_and_stopping_does_not_extend_the_deadline() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    pane.signal("review", false);
    scan(&mut pane);
    assert!(!pane.open);
    let mut file = child(dir.path(), "review")?;
    write!(file, "{}", message("first"))?;
    scan(&mut pane);
    assert!(!pane.open);
    writeln!(file)?;
    assert!(scan(&mut pane));
    assert!(pane.open);
    assert!(pane.requested.is_none());
    assert!(!scan(&mut pane));
    writeln!(file, "{}", message("second"))?;
    assert!(scan(&mut pane));
    assert_eq!(pane.snapshot.as_ref().unwrap().1.messages.len(), 2);
    pane.signal("review", true);
    let before = Instant::now();
    scan(&mut pane);
    let end = pane.closing.unwrap();
    assert!(end >= before + CLOSE_AFTER && end <= Instant::now() + CLOSE_AFTER);
    pane.schedule_close(end);
    assert_eq!(pane.closing, Some(end));
    pane.select("review".to_owned());
    pane.schedule_close(end);
    assert!(pane.closing.is_none());
    Ok(())
}

#[test]
fn pending_expires_and_late_results_cannot_reopen_hidden_tabs() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    pane.signal("missing", false);
    scan(&mut pane);
    assert!(pane.scan(pane.until, true).is_none());
    assert!(pane.requested.is_none());
    let mut file = child(dir.path(), "quick")?;
    writeln!(file, "{}", message("finished before polling"))?;
    pane.signal("quick", false);
    pane.signal("quick", true);
    scan(&mut pane);
    assert!(pane.open && pane.closing.is_some());
    let job = pane.scan(pane.check, true).unwrap();
    pane.hide();
    assert!(!pane.accept(job.revision, job.run(|| true), &mut Conversation::default()));
    assert!(!pane.open && pane.snapshot.is_none());
    assert!(pane.scan(pane.check, true).is_none());
    Ok(())
}

#[test]
fn inherited_only_candidate_does_not_hide_a_real_reply() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    let mut old = child(dir.path(), "inherited")?;
    writeln!(
        old,
        "{}",
        json!({"type":"session_meta", "payload":{"id":"ancestor"}})
    )?;
    writeln!(old, "{}", message("do not show"))?;
    pane.signal("inherited", false);
    scan(&mut pane);
    assert!(!pane.open && pane.items.is_empty());
    let mut active = child(dir.path(), "real")?;
    writeln!(
        active,
        "{}",
        json!({"type":"response_item","payload":{"type":"message","phase":"final_answer","role":"assistant","content":"ready"}})
    )?;
    scan(&mut pane);
    assert!(pane.open);
    assert_eq!(pane.selected.as_deref(), Some("real"));
    assert!(pane.closing.is_none());
    Ok(())
}

#[test]
fn discovery_does_not_reorder_tabs_or_hijack_selected_agent() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    let mut file = child(dir.path(), "one")?;
    writeln!(file, "{}", message("first"))?;
    scan(&mut pane);
    pane.signal("two", false);
    let mut second = child(dir.path(), "two")?;
    writeln!(second, "{}", message("second"))?;
    scan(&mut pane);
    assert!(pane.requested.is_none());
    assert_eq!(pane.items[0].id, "one");
    assert_eq!(pane.selected.as_deref(), Some("one"));
    pane.signal("one", true);
    scan(&mut pane);
    assert!(pane.closing.is_none());
    pane.select("two".to_owned());
    scan(&mut pane);
    assert_eq!(pane.snapshot.as_ref().unwrap().1.messages[0].text, "second");
    Ok(())
}
