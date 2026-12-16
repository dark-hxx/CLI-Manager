use super::*;
use std::{
    fs::{self, FileTimes},
    path::Path,
};

const MESSAGE: &str = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"Do not include this text in manifests"}}"#;

fn synthetic(root: &Path, names: &[&str]) -> (Sources, Vec<Entry>) {
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(root.to_owned()));
    for name in names {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, MESSAGE).unwrap();
    }
    let index = crate::session_history::reader::catalog(
        &sources,
        None,
        Default::default(),
        || true,
        |_, _, _| {},
    );
    assert_eq!(index.entries.len(), names.len());
    (sources, index.entries)
}

#[test]
fn archive_check_restore_only_selected_and_preserve_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let (sources, entries) = synthetic(tmp.path(), &["中文 路径/今天/记录.jsonl", "其他.jsonl"]);
    let entry = entries
        .iter()
        .find(|e| e.path().ends_with("记录.jsonl"))
        .unwrap();
    assert_eq!(archive_batch(&sources, vec![entry.clone()]), (1, None));
    assert!(!entry.path().exists());
    assert_eq!(
        fs::read_to_string(tmp.path().join("其他.jsonl")).unwrap(),
        MESSAGE
    );
    let list = store::list(&sources);
    assert!(!list.partial);
    assert_eq!(list.backups.len(), 1);
    let item = &list.backups[0];
    assert!(
        !fs::read_to_string(item.manifest())
            .unwrap()
            .contains("Do not include")
    );
    store::restore(&sources, item, Action::Check).unwrap();
    assert!(!entry.path().exists());
    assert_eq!(
        store::restore(&Sources::default(), item, Action::Restore),
        Err(Issue::Changed)
    );
    fs::write(entry.path(), "new").unwrap();
    assert_eq!(
        store::restore(&sources, item, Action::Restore),
        Err(Issue::Conflict)
    );
    assert_eq!(fs::read_to_string(entry.path()).unwrap(), "new");
    fs::remove_file(entry.path()).unwrap();
    store::restore(&sources, item, Action::Restore).unwrap();
    assert_eq!(fs::read_to_string(entry.path()).unwrap(), MESSAGE);
    entry.file.open().unwrap();
    assert!(store::list(&sources).backups.is_empty());
    assert!(store::restore(&sources, item, Action::Restore).is_err());
}

#[test]
fn archive_rejects_stale_hardlinked_or_busy_entries_and_preserves_blocked_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let (sources, mut entries) =
        synthetic(tmp.path(), &["a.jsonl", "b.jsonl", "c.jsonl", "d.jsonl"]);
    entries[0].root_id = Some(entries[1].id);
    let busy = fs::File::open(entries[0].path()).unwrap();
    let link = tmp.path().join("copy");
    fs::hard_link(entries[2].path(), &link).unwrap();
    assert_eq!(store::archive(&sources, &entries[2]), Err(Issue::Unsafe));
    fs::write(entries[3].path(), "changed").unwrap();
    assert_eq!(store::archive(&sources, &entries[3]), Err(Issue::Changed));
    assert_eq!(
        archive_batch(&sources, entries.clone()),
        (0, Some(Issue::Occupied))
    );
    assert!(entries.iter().all(|e| e.path().exists()));
    drop(busy);
    assert_eq!(
        archive_batch(&sources, entries.clone()),
        (2, Some(Issue::Unsafe))
    );
    assert!(entries[2].path().exists() && entries[3].path().exists());
    assert_eq!(store::list(&sources).backups.len(), 2);
}

#[test]
fn restore_revalidates_content_manifest_and_target() {
    let tmp = tempfile::tempdir().unwrap();
    let (sources, entries) = synthetic(tmp.path(), &["abc.jsonl"]);
    let entry = &entries[0];
    store::archive(&sources, entry).unwrap();
    let item = store::list(&sources).backups.pop().unwrap();
    store::restore(&sources, &item, Action::Check).unwrap();
    let path = item.dir.join("session.bak");
    fs::write(&path, vec![b'x'; MESSAGE.len()]).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(entry.file.modified))
        .unwrap();
    assert_eq!(
        store::restore(&sources, &item, Action::Restore),
        Err(Issue::Changed)
    );
    let mut edited = item.clone();
    edited.record.relative = "../outside.jsonl".into();
    fs::write(item.manifest(), serde_json::to_vec(&edited.record).unwrap()).unwrap();
    assert_eq!(
        store::restore(&sources, &edited, Action::Restore),
        Err(Issue::Invalid)
    );
    assert!(store::list(&sources).partial);
    assert!(path.exists() && !entry.path().exists());
}

#[test]
fn leaving_settings_invalidates_prechecks_but_not_writes() {
    let mut state = State::default();
    let read = state.begin(false);
    let mut next = state.on_blur();
    assert_eq!(read.strong_count(), 0);
    assert!(!next.busy());
    let write = next.begin(true);
    let next = next.on_blur();
    assert_eq!(write.strong_count(), 1);
    assert!(next.busy() && next.writing);
}
