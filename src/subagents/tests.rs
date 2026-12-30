use super::*;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const PARENT: &str = "12345678-abcd-4000-8181-0123456789ab";

fn fixture(root: &Path) -> std::io::Result<Pane> {
    parent(root, PARENT)
}

fn parent(root: &Path, parent: &str) -> std::io::Result<Pane> {
    let header = json!({"type":"session_meta","payload":{"id":parent, "cwd":root}});
    fs::write(
        root.join(format!("rollout-{parent}.jsonl")),
        format!("{header}\n"),
    )?;
    let mut pane = Pane::new(
        Source {
            tool: Tool::Codex,
            root: root.into(),
            cwd: root.into(),
            parent: parent.into(),
            file: PathBuf::new(),
        },
        false,
    );
    pane.after = SystemTime::UNIX_EPOCH;
    Ok(pane)
}

fn child(root: &Path, id: &str) -> std::io::Result<fs::File> {
    child_of(root, PARENT, id)
}

fn child_of(root: &Path, parent: &str, id: &str) -> std::io::Result<fs::File> {
    let mut file = fs::File::create(root.join(format!("rollout-{id}.jsonl")))?;
    writeln!(
        file,
        "{}",
        json!({"type":"session_meta","payload":{"id":id, "cwd":root, "parent_thread_id":parent}})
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
    pane.accept(job.revision, job.run(|| true), Some(PENDING))
}

#[test]
fn four_finished_children_expire_while_the_fifth_is_running() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    for id in ["Lorentz", "Galileo", "Banach", "Curie", "Fermat"] {
        pane.signal(id, false);
        writeln!(child(dir.path(), id)?, "{}", message(id))?;
        scan(&mut pane);
    }
    for id in ["Galileo", "Banach", "Curie", "Fermat"] {
        pane.signal(id, true);
    }
    scan(&mut pane);
    assert_eq!(pane.items.len(), 5);
    assert!(pane.select("Galileo"));
    scan(&mut pane);
    let late = pane.scan(pane.check, true).unwrap();
    assert!(pane.close_if_due(Instant::now() + PENDING));
    assert!(!pane.accept(late.revision, late.run(|| true), None));
    scan(&mut pane);
    assert_eq!(pane.items.len(), 1);
    assert_eq!(pane.selected.as_deref(), Some("Lorentz"));
    assert_eq!(
        pane.snapshot.as_ref().unwrap().1.messages[0].text,
        "Lorentz"
    );
    // Hook 停止后日志本身可能没有结束标记，甚至还有迟到的追加。
    writeln!(child(dir.path(), "Galileo")?, "{}", message("late write"))?;
    pane.signal("new", false);
    writeln!(child(dir.path(), "new")?, "{}", message("new"))?;
    scan(&mut pane);
    assert_eq!(pane.items.len(), 2);
    assert!(
        pane.items
            .iter()
            .all(|c| matches!(c.id.as_str(), "Lorentz" | "new"))
    );
    assert!(pane.saved.is_empty());
    pane.signal("Galileo", false);
    scan(&mut pane);
    assert!(
        pane.items
            .iter()
            .any(|c| c.id == "Galileo" && !pane.ended(c))
    );
    Ok(())
}

#[test]
fn independent_deadlines_survive_read_resize_and_repeated_stop() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    for id in ["first", "second"] {
        writeln!(child(dir.path(), id)?, "{}", message(id))?;
    }
    scan(&mut pane);
    let now = Instant::now();
    pane.signal("first", true);
    pane.schedule_close(now, None);
    pane.signal("first", true);
    pane.signal("second", true);
    pane.schedule_close(now + Duration::from_secs(3), Some(Duration::from_secs(20)));
    let mut agents = Agents::default();
    agents.panes.insert(1, pane);
    agents.read(1);
    agents.resize(1, false, 70.);
    let pane = agents.panes.get_mut(&1).unwrap();
    assert!(pane.select("second"));
    assert!(!pane.close_if_due(now + Duration::from_secs(9)));
    assert!(pane.close_if_due(now + Duration::from_secs(10)));
    assert_eq!(pane.items.len(), 1);
    assert_eq!(pane.selected.as_deref(), Some("second"));
    assert!(!pane.close_if_due(now + Duration::from_secs(22)));
    assert!(pane.close_if_due(now + Duration::from_secs(23)));
    assert!(!pane.open);
    Ok(())
}

#[test]
fn finished_history_is_not_a_live_task_but_concurrent_starts_can_end_before_scan()
-> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    for id in ["old", "rapid", "parallel"] {
        let mut file = child(dir.path(), id)?;
        writeln!(file, "{}", message(id))?;
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_complete"}})
        )?;
    }
    pane.signal("rapid", false);
    pane.signal("parallel", false);
    scan(&mut pane);
    assert_eq!(pane.items.len(), 2);
    assert!(pane.items.iter().all(|c| c.id != "old" && pane.ended(c)));
    let mut history = Pane::new(pane.source.clone(), true);
    scan(&mut history);
    assert_eq!(history.items.len(), 3);
    assert!(history.closing.is_empty());
    assert!(history.select("old"));
    let end = pane.closing["rapid"];
    pane.signal("incoming", false);
    assert!(pane.close_if_due(end));
    assert!(!pane.open && pane.requested.as_deref() == Some("incoming"));
    writeln!(child(dir.path(), "incoming")?, "{}", message("incoming"))?;
    scan(&mut pane);
    assert!(pane.open && pane.items.len() == 1);
    assert_eq!(pane.selected.as_deref(), Some("incoming"));
    assert!(history.open && history.selected.as_deref() == Some("old"));
    Ok(())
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
    let end = pane.closing["review"];
    assert!(end >= before + PENDING && end <= Instant::now() + PENDING);
    pane.schedule_close(end, None);
    assert_eq!(pane.closing["review"], end);
    assert!(pane.select("review"));
    pane.schedule_close(end, Some(PENDING));
    assert!(pane.close_if_due(end));
    assert!(!pane.open && pane.items.is_empty());
    Ok(())
}

#[test]
fn pending_expires_and_late_results_cannot_reopen_hidden_tabs() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    pane.signal("missing", false);
    scan(&mut pane);
    assert!(!pane.wants_scan(pane.until, true, true));
    assert!(pane.scan(pane.until, true).is_none());
    assert!(pane.requested.is_none());
    let mut file = child(dir.path(), "quick")?;
    writeln!(file, "{}", message("finished before polling"))?;
    pane.signal("quick", false);
    pane.signal("quick", true);
    scan(&mut pane);
    assert!(pane.open && pane.closing.contains_key("quick"));
    let job = pane.scan(pane.check, true).unwrap();
    pane.hide();
    assert!(!pane.accept(job.revision, job.run(|| true), None));
    assert!(!pane.open && pane.snapshot.is_none());
    assert!(pane.scan(pane.check, true).is_none());
    assert!(!pane.wants_scan(Instant::now(), true, true));
    pane.signal("another", false);
    assert!(pane.wants_scan(Instant::now(), true, true));
    assert!(!pane.wants_scan(Instant::now(), false, true));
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
    assert!(pane.closing.is_empty());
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
    assert!(pane.closing.contains_key("one"));
    let pending = pane.scan(pane.check, true).unwrap();
    assert!(!pane.select("removed"));
    assert!(pane.select("two"));
    assert!(!pane.accept(pending.revision, pending.run(|| true), None));
    assert!(pane.snapshot.is_none());
    scan(&mut pane);
    assert_eq!(pane.snapshot.as_ref().unwrap().1.messages[0].text, "second");
    Ok(())
}

#[test]
fn two_parents_in_one_directory_open_and_close_independently() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let other = "12345678-abcd-4000-8181-0123456789ac";
    let mut left = fixture(root)?;
    let mut right = parent(root, other)?;
    let mut a = child(root, "left")?;
    let mut b = child_of(root, other, "right")?;
    writeln!(a, "{}", message("first"))?;
    write!(b, "{}", message("second"))?;
    let first = left.scan(left.check, true).unwrap();
    scan(&mut right);
    assert!(!right.open && right.items.is_empty());
    writeln!(b)?;
    scan(&mut right);
    assert!(left.accept(first.revision, first.run(|| true), None));
    assert!(left.open && right.open);
    assert_eq!(left.items.len(), 1);
    assert_eq!(right.items.len(), 1);
    assert_eq!(left.selected.as_deref(), Some("left"));
    assert_eq!(right.selected.as_deref(), Some("right"));
    left.signal("left", true);
    right.signal("right", true);
    scan(&mut left);
    scan(&mut right);

    let mut agents = Agents::default();
    agents.panes.insert(7, left);
    agents.panes.insert(9, right);
    assert!(!agents.reading);
    agents.read(9);
    let left = agents.panes.get_mut(&7).unwrap();
    let end = left.closing["left"];
    assert!(!left.close_if_due(end - Duration::from_millis(1)));
    assert!(left.close_if_due(end));
    assert!(!left.open && left.snapshot.is_none());
    agents.close(7);
    let right = &agents.panes[&9];
    assert!(right.open && right.closing.contains_key("right"));
    assert_eq!(
        right.snapshot.as_ref().unwrap().1.messages[0].text,
        "second"
    );
    assert_eq!(agents.reader, Some(9));
    assert!(agents.reading);
    agents.close(9);
    assert!(agents.reader.is_none() && !agents.reading);
    Ok(())
}

#[test]
fn split_sizes_follow_parent_and_axis_without_switching_readers() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    writeln!(child(dir.path(), "one")?, "{}", message("one"))?;
    scan(&mut pane);
    let mut agents = Agents::default();
    agents.panes.insert(2, Pane::new(pane.source.clone(), true));
    agents
        .panes
        .insert(HISTORY, Pane::new(pane.source.clone(), true));
    agents.panes.insert(1, pane);
    agents.read(2);
    agents.resize(1, false, 65.);
    agents.resize(1, true, 120.);
    agents.resize(2, false, -10.);
    agents.resize(HISTORY, true, 70.);
    assert_eq!(agents.reader, Some(2));
    assert!(!agents.panes[&1].linked_manually && agents.panes[&1].snapshot.is_some());
    assert_eq!(agents.panes[&1].terminal_percent, [65., 80.]);
    assert_eq!(agents.panes[&2].terminal_percent, [20., 50.]);
    assert_eq!(agents.panes[&HISTORY].terminal_percent, [50.; 2]);

    agents.panes.get_mut(&1).unwrap().hide();
    agents.resize(1, false, 30.);
    agents.panes.get_mut(&1).unwrap().open = true;
    agents.resize(1, true, 50.);
    assert_eq!(agents.panes[&1].terminal_percent, [65., 50.]);
    agents.close(1);
    agents.resize(1, true, 30.);
    assert!(!agents.panes.contains_key(&1));
    Ok(())
}

#[test]
fn history_does_not_replace_a_live_reader_or_poll_after_loading() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut live = fixture(dir.path())?;
    writeln!(child(dir.path(), "same")?, "{}", message("live"))?;
    scan(&mut live);
    let mut history = Pane::new(live.source.clone(), true);
    let job = history.scan(history.check, false).unwrap();
    assert!(history.accept(job.revision, job.run(|| true), None));
    assert!(history.scan(history.check, false).is_none());
    assert_eq!(history.selected.as_deref(), Some("same"));
    let mut agents = Agents::default();
    agents.panes.insert(11, live);
    agents.read(11);
    agents.panes.insert(HISTORY, history);
    agents.clear_history();
    assert!(agents.reading && agents.reader == Some(11));
    assert!(agents.panes[&11].snapshot.is_some());
    Ok(())
}

#[test]
fn eligible_parents_wake_and_resume_with_fresh_discovery() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut agents = Agents::default();
    let mut pane = fixture(dir.path())?;
    writeln!(child(dir.path(), "one")?, "{}", message("one"))?;
    scan(&mut pane);
    let mut hidden = Pane::new(pane.source.clone(), false);
    let waiting = hidden.pause();
    let visible = pane.pause();
    agents.panes.insert(1, pane);
    agents.panes.insert(2, hidden);
    agents.wake_scanners(|_| false);
    assert!(visible.is_empty() && waiting.is_empty());
    agents.wake_scanners(|id| id == 1);
    assert_eq!(visible.try_recv(), Ok(()));
    assert!(waiting.is_empty());
    writeln!(child(dir.path(), "two")?, "{}", message("two"))?;
    let pane = agents.panes.get_mut(&1).unwrap();
    let job = pane.scan(Instant::now(), true).unwrap();
    assert!(job.cached.is_none());
    assert!(pane.accept(job.revision, job.run(|| true), None));
    assert_eq!(pane.items.len(), 2);
    assert_eq!(pane.selected.as_deref(), Some("one"));
    agents.close(2);
    assert!(waiting.is_closed());
    Ok(())
}

#[test]
fn hidden_parent_discovers_signaled_children_without_polling_the_body_forever()
-> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    // 未定位主日志时允许后台在有限窗口内完成一次定位，避免隐藏标签丢失会话恢复来源。
    assert!(pane.wants_scan(Instant::now(), true, false));
    assert!(scan(&mut pane));
    assert!(!pane.source.file.as_os_str().is_empty());
    assert!(!pane.wants_scan(Instant::now(), true, false));
    pane.signal("task", false);
    assert!(!pane.wants_scan(Instant::now(), false, false));
    assert!(pane.wants_scan(Instant::now(), true, false));
    assert!(!pane.wants_scan(pane.until, true, false));
    writeln!(
        child(dir.path(), "task")?,
        "{}",
        message("message while hidden")
    )?;
    assert!(scan(&mut pane));
    assert!(pane.open);
    assert!(!pane.wants_scan(Instant::now(), true, false));
    assert!(pane.wants_scan(Instant::now(), true, true));
    Ok(())
}

#[test]
fn live_stats_locate_the_main_log_even_without_auto_split() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    assert!(pane.wants_scan(Instant::now(), false, false));
    assert!(pane.wants_scan(Instant::now(), false, true));
    assert!(scan(&mut pane));
    assert!(!pane.source.file.as_os_str().is_empty());
    assert!(!pane.wants_scan(Instant::now(), false, false));
    assert!(!pane.wants_scan(Instant::now(), false, true));
    Ok(())
}

#[test]
fn pending_live_source_tracks_unlocated_managed_panes_only() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut agents = Agents::default();
    let unlocated = fixture(dir.path())?;
    let mut manual = Pane::new(unlocated.source.clone(), true);
    manual.source.file = PathBuf::new();
    let mut located = fixture(dir.path())?;
    assert!(scan(&mut located));
    agents.panes.insert(1, unlocated);
    agents.panes.insert(2, manual);
    agents.panes.insert(3, located);
    assert!(agents.live_source(1).is_none());
    assert!(agents.pending_live_source(1).is_some());
    assert!(agents.pending_live_source(2).is_none());
    assert!(agents.live_source(3).is_some());
    assert!(agents.pending_live_source(3).is_none());
    Ok(())
}

#[test]
fn a_late_first_prompt_retries_an_expired_lookup() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut pane = fixture(dir.path())?;
    let log = dir.path().join(format!("rollout-{PARENT}.jsonl"));
    let data = fs::read(&log)?;
    fs::remove_file(&log)?;
    scan(&mut pane);
    assert!(pane.source.file.as_os_str().is_empty());
    let expired = Instant::now();
    pane.until = expired;
    assert!(!pane.wants_scan(expired, true, true));
    fs::write(&log, data)?;
    pane.relink();
    assert!(pane.wants_scan(Instant::now(), true, true));
    scan(&mut pane);
    assert_eq!(pane.source.file, log);
    // 已关联后再提问不重置扫描。
    let revision = pane.revision;
    pane.relink();
    assert_eq!(pane.revision, revision);
    Ok(())
}

#[test]
fn agents_relink_reopens_only_unlocated_managed_panes() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut agents = Agents::default();
    let mut unlocated = fixture(dir.path())?;
    unlocated.until = Instant::now();
    unlocated.source.file = PathBuf::new();

    let mut manual = fixture(dir.path())?;
    manual.linked_manually = true;
    manual.source.file = PathBuf::new();

    let mut located = fixture(dir.path())?;
    assert!(scan(&mut located));

    agents.panes.insert(1, unlocated);
    agents.panes.insert(2, manual);
    agents.panes.insert(3, located);

    assert!(agents.relink(1));
    assert!(agents.panes[&1].wants_scan(Instant::now(), false, true));
    assert!(!agents.relink(2));
    assert!(!agents.relink(3));
    assert!(!agents.relink(99));
    Ok(())
}
