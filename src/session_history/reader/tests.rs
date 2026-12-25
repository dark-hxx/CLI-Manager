use super::*;
use serde_json::json;
use std::{
    cell::Cell,
    fs::{self, FileTimes},
    io::{BufWriter, Write},
    sync::Arc,
};

fn message(body: &str) -> String {
    json!({"type":"response_item","payload":{"type":"message","role":"user","content":body}})
        .to_string()
}

#[test]
fn refresh_reuses_unchanged_offsets_and_invalidates_size_changes() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    let path = tmp.path().join("source.jsonl");
    fs::write(&path, message("原始记录"))?;
    let first = catalog(&sources, None, Index::default(), || true, |_, _, _| {});
    let original = first.entries[0].clone();
    let second = tmp.path().join("second.jsonl");
    fs::write(&second, message("其他记录"))?;
    let progress = Cell::new((0, 0));
    let next = catalog(
        &sources,
        None,
        first,
        || true,
        |n, total, _| progress.set((n, total)),
    );
    assert_eq!(progress.get(), (2, 2));
    let reused = next.entries.iter().find(|e| e.id == original.id).unwrap();
    assert!(Arc::ptr_eq(&original.spans, &reused.spans));
    let mut out = fs::OpenOptions::new().append(true).open(&path)?;
    writeln!(out, "\n{}", message("新问题"))?;
    out.set_times(FileTimes::new().set_modified(original.file.modified))?;
    drop(out);
    fs::remove_file(second)?;
    let stale = search(&next.entries, "原始", || true);
    assert!(stale.hits.is_empty() && stale.partial);
    let fresh = catalog(&sources, None, next, || true, |_, _, _| {});
    assert_eq!(fresh.entries.len(), 1);
    let item = &fresh.entries[0];
    assert_eq!(item.id, original.id);
    assert_eq!(item.message_count, 2);
    assert!(!Arc::ptr_eq(&original.spans, &item.spans));
    assert_eq!(
        search(&fresh.entries, "新问题", || true).hits[&item.id],
        "新问题"
    );
    // 再次使用同一路径时，若记录所属原生会话改变，不能沿用旧的别名和收藏。
    let meta =
        json!({"type":"session_meta","payload":{"id":"12345678-1234-1234-1234-123456789abc"}});
    fs::write(&path, format!("{meta}\n{}", message("已换会话")))?;
    let latest = catalog(&sources, None, fresh, || true, |_, _, _| {});
    assert_ne!(latest.entries[0].id, original.id);
    Ok(())
}

#[test]
fn searches_across_long_logs_without_tool_payload_or_event_duplicates() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    let path = tmp.path().join("long.jsonl");
    let mut file = BufWriter::new(fs::File::create(&path)?);
    let fallback =
        json!({"type":"event_msg","payload":{"type":"user_message","message":"event-only"}});
    writeln!(file, "\u{feff}{}", message("最初消息"))?;
    writeln!(file, "{fallback}")?;
    writeln!(
        file,
        "{}",
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"tool-private"}})
    )?;
    let line = message(&"s".repeat(2400));
    for _ in 0..1904 {
        writeln!(file, "{line}")?;
    }
    writeln!(file, "{}", message("末尾 MiXeD 文字"))?;
    drop(file);
    let mut index = catalog(&sources, None, Index::default(), || true, |_, _, _| {});
    assert_eq!(index.entries.len(), 1);
    let item = &index.entries[0];
    assert!(item.file.size > 4 * 1024 * 1024);
    assert_eq!(item.title, "最初消息");
    assert_eq!(item.message_count, 1906);
    assert!(!item.partial);
    let id = item.id;
    for pass in 0..=1 {
        if pass == 1 {
            index.entries[0].spans = Default::default();
        }
        for keyword in ["最初", "mixed"] {
            let found = search(&index.entries, keyword, || true);
            assert!(found.hits.contains_key(&id) && !found.partial);
        }
        for keyword in ["tool-private", "event-only"] {
            assert!(search(&index.entries, keyword, || true).hits.is_empty());
        }
    }
    Ok(())
}

#[test]
fn rejects_a_replaced_file_with_same_name_size_and_timestamp() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    let path = tmp.path().join("record.jsonl");
    fs::write(&path, message("original"))?;
    let first = catalog(&sources, None, Index::default(), || true, |_, _, _| {});
    let old = &first.entries[0];
    fs::rename(&path, tmp.path().join("old.bak"))?;
    fs::write(&path, message("replaced"))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_times(FileTimes::new().set_modified(old.file.modified))?;
    assert!(old.file.open().is_err());
    let second = catalog(&sources, None, first, || true, |_, _, _| {});
    assert_eq!(second.entries[0].title, "replaced");
    Ok(())
}

#[test]
fn cancellation_discards_partial_catalog_and_hits() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Claude, Some(tmp.path().to_owned()));
    let row = json!({"type":"user","message":{"role":"user","content":"fixture"}});
    for i in 0..5 {
        fs::write(tmp.path().join(format!("{i}.jsonl")), row.to_string())?;
    }
    let n = Cell::new(0);
    let partial = catalog(
        &sources,
        None,
        Index::default(),
        || n.get() < 3,
        |i, _, _| n.set(i),
    );
    assert_eq!(n.get(), 3);
    assert!(partial.entries.is_empty());
    let full = catalog(&sources, None, Index::default(), || true, |_, _, _| {});
    assert_eq!(full.entries.len(), 5);
    n.set(0);
    let hit = search(&full.entries, "fixture", || {
        n.set(n.get() + 1);
        n.get() < 5
    });
    assert!(hit.hits.is_empty());
    Ok(())
}

#[test]
fn record_count_and_updated_ms_override_disk_mtime() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    let older_mtime_file = tmp.path().join("a.jsonl");
    let newer_mtime_file = tmp.path().join("b.jsonl");
    let rows_a = [
        json!({"timestamp":"2026-12-25T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":"新内部时间"}}),
        json!({"timestamp":"2026-12-25T10:01:00Z","type":"response_item","payload":{"type":"function_call","name":"Read","arguments":"{}"}}),
        json!({"timestamp":"2026-12-25T10:02:00Z","type":"response_item","payload":{"type":"function_call_output","output":"ok"}}),
        json!({"timestamp":"2026-12-25T10:03:00Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"完成"}}),
    ];
    fs::write(&older_mtime_file, rows_a.map(|r| r.to_string()).join("\n") + "\n")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&older_mtime_file)?
        .set_times(FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000)))?;

    let rows_b = [
        json!({"timestamp":"2026-12-24T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":"旧内部时间"}}),
        json!({"timestamp":"2026-12-24T10:01:00Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"旧回复"}}),
    ];
    fs::write(&newer_mtime_file, rows_b.map(|r| r.to_string()).join("\n") + "\n")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&newer_mtime_file)?
        .set_times(FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000)))?;

    let idx = catalog_with_mode(
        &sources,
        None,
        Index::default(),
        ScanMode::Fast,
        || true,
        |_, _, _| {},
    );
    assert_eq!(idx.entries.len(), 2);
    assert_eq!(idx.entries[0].path(), older_mtime_file);
    assert_eq!(idx.entries[0].message_count, 2);
    assert_eq!(idx.entries[0].record_count, 4);
    assert_eq!(idx.entries[0].display_count(), 4);
    assert!(idx.entries[0].when.starts_with("2026-12-25"));
    assert_eq!(idx.entries[1].path(), newer_mtime_file);
    Ok(())
}

#[test]
fn tail_append_updates_counts_without_codex_event_duplicates() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    let path = tmp.path().join("rollout.jsonl");
    let initial = [
        json!({"timestamp":"2026-12-25T08:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":"首问"}}),
        json!({"timestamp":"2026-12-25T08:00:10Z","type":"event_msg","payload":{"type":"user_message","message":"首问"}}),
        json!({"timestamp":"2026-12-25T08:00:20Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"首答"}}),
    ];
    fs::write(&path, initial.map(|r| r.to_string()).join("\n") + "\n")?;
    let first = catalog_with_mode(
        &sources,
        None,
        Index::default(),
        ScanMode::Fast,
        || true,
        |_, _, _| {},
    );
    let e0 = first.entries[0].clone();
    assert_eq!((e0.message_count, e0.record_count), (2, 2));
    assert!(!e0.fallback_events);
    assert!(e0.inspected_offset > 0 && e0.tail_stamp.is_some());

    {
        let mut out = fs::OpenOptions::new().append(true).open(&path)?;
        writeln!(out, "{}", json!({"timestamp":"2026-12-25T09:00:00Z","type":"response_item","payload":{"type":"function_call","name":"Edit","arguments":"{}"}}))?;
        writeln!(out, "{}", json!({"timestamp":"2026-12-25T09:00:10Z","type":"event_msg","payload":{"type":"agent_message","message":"追加回复"}}))?;
        writeln!(out, "{}", json!({"timestamp":"2026-12-25T09:00:20Z","type":"response_item","payload":{"type":"message","role":"assistant","content":"追加回复"}}))?;
    }
    let next = catalog_with_mode(
        &sources,
        None,
        first,
        ScanMode::Fast,
        || true,
        |_, _, _| {},
    );
    let e1 = &next.entries[0];
    assert_eq!(e1.message_count, 3);
    assert_eq!(e1.record_count, 4);
    assert!(e1.updated_ms > e0.updated_ms);
    assert_eq!(search(&next.entries, "追加回复", || true).hits[&e1.id], "追加回复");

    let verify = catalog_with_mode(
        &sources,
        None,
        next,
        ScanMode::Verify,
        || true,
        |_, _, _| {},
    );
    assert_eq!(verify.entries[0].record_count, 4);
    Ok(())
}

#[test]
fn parallel_chunk_scan_matches_deterministic_order_above_threshold() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(tmp.path().to_owned()));
    for i in 0..25u32 {
        let ts = format!("2026-12-25T10:00:{i:02}Z");
        let rows = [
            json!({"timestamp":ts,"type":"response_item","payload":{"type":"message","role":"user","content":format!("p{i}")}}),
            json!({"timestamp":ts,"type":"response_item","payload":{"type":"message","role":"assistant","content":format!("r{i}")}}),
        ];
        fs::write(
            tmp.path().join(format!("f{i:02}.jsonl")),
            rows.map(|r| r.to_string()).join("\n") + "\n",
        )?;
    }
    let idx = catalog_with_mode(
        &sources,
        None,
        Index::default(),
        ScanMode::Fast,
        || true,
        |_, _, _| {},
    );
    assert_eq!(idx.entries.len(), 25);
    assert_eq!(idx.entries[0].title, "p24");
    assert_eq!(idx.entries[24].title, "p0");
    assert!(idx.entries.iter().all(|e| e.record_count == 2 && !e.partial));

    let cached_ptrs: Vec<_> = idx.entries.iter().map(|e| e.spans.clone()).collect();
    let again = catalog_with_mode(&sources, None, idx, ScanMode::Fast, || true, |_, _, _| {});
    assert_eq!(again.entries.len(), 25);
    for (i, entry) in again.entries.iter().enumerate() {
        assert!(Arc::ptr_eq(&cached_ptrs[i], &entry.spans));
    }
    Ok(())
}
