use super::*;
use std::{
    fs::{self, FileTimes},
    path::Path,
};

const MESSAGE: &str = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"Do not include this text in manifests"}}"#;

pub(super) fn synthetic(root: &Path, names: &[&str]) -> (Sources, Vec<Entry>) {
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
fn antigravity_archive_is_listed_and_restores_only_to_its_enabled_source() -> anyhow::Result<()> {
    use super::super::adapters::{Kind, scan};
    let temp = tempfile::tempdir()?;
    let repository = tempfile::tempdir()?;
    let root = temp.path().join("antigravity");
    let id = "018f0012-aaaa-4000-8181-0123456789ab";
    let relative = format!("brain/{id}/.system_generated/logs/transcript.jsonl");
    let path = root.join(&relative);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(
        &path,
        r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>hello</USER_REQUEST>"}"#,
    )?;
    let mut sources = Sources::default();
    sources.set_extra(Kind::Antigravity, Some(root.clone()));
    let (entries, stats) = scan(Kind::Antigravity, &root, vec![], &|| true);
    assert_eq!(stats.shown, 1);
    let entry = entries.into_iter().next().unwrap();
    assert_eq!(entry.path(), path);

    assert_eq!(
        archive_batch(repository.path(), &sources, vec![entry]),
        (1, None)
    );
    assert!(!path.exists());
    let listing = store::list(Some(repository.path()), &sources);
    assert!(!listing.partial);
    assert_eq!(listing.backups.len(), 1);
    let backup = &listing.backups[0];
    assert_eq!(
        store::restore(repository.path(), &sources, backup, Action::Check),
        Ok(())
    );
    assert_eq!(
        store::restore(
            repository.path(),
            &Sources::default(),
            backup,
            Action::Restore
        ),
        Err(Issue::Changed)
    );
    fs::write(&path, "existing destination")?;
    assert_eq!(
        store::restore(repository.path(), &sources, backup, Action::Restore),
        Err(Issue::Conflict)
    );
    assert_eq!(fs::read_to_string(&path)?, "existing destination");
    fs::remove_file(&path)?;
    assert_eq!(
        store::restore(repository.path(), &sources, backup, Action::Restore),
        Ok(())
    );
    assert!(path.is_file());
    Ok(())
}

#[test]
fn archive_check_restore_only_selected_and_preserve_contents() {
    let tmp = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    let base = repository.path();
    let (sources, entries) = synthetic(tmp.path(), &["中文 路径/今天/记录.jsonl", "其他.jsonl"]);
    let entry = entries
        .iter()
        .find(|e| e.path().ends_with("记录.jsonl"))
        .unwrap();
    assert_eq!(
        archive_batch(base, &sources, vec![entry.clone()]),
        (1, None)
    );
    assert!(!entry.path().exists());
    assert_eq!(
        fs::read_to_string(tmp.path().join("其他.jsonl")).unwrap(),
        MESSAGE
    );
    let list = store::list(Some(base), &sources);
    assert!(!list.partial);
    assert_eq!(list.backups.len(), 1);
    let item = &list.backups[0];
    assert!(
        !fs::read_to_string(item.manifest())
            .unwrap()
            .contains("Do not include")
    );
    store::restore(base, &sources, item, Action::Check).unwrap();
    assert!(!entry.path().exists());
    assert_eq!(
        store::restore(base, &Sources::default(), item, Action::Restore),
        Err(Issue::Changed)
    );
    fs::write(entry.path(), "new").unwrap();
    assert_eq!(
        store::restore(base, &sources, item, Action::Restore),
        Err(Issue::Conflict)
    );
    assert_eq!(fs::read_to_string(entry.path()).unwrap(), "new");
    fs::remove_file(entry.path()).unwrap();
    store::restore(base, &sources, item, Action::Restore).unwrap();
    assert_eq!(fs::read_to_string(entry.path()).unwrap(), MESSAGE);
    assert_eq!(
        fs::metadata(entry.path()).unwrap().modified().unwrap(),
        entry.file.modified
    );
    assert!(item.dir.starts_with(base));
    assert!(!tmp.path().join(".cli-manager-history-backups").exists());
    assert!(item.dir.join("session.bak").exists());
    let dest = tmp.path().join("manifest.json");
    store::export(base, item, &dest).unwrap();
    assert_eq!(fs::read(item.manifest()).unwrap(), fs::read(&dest).unwrap());
    assert_eq!(store::export(base, item, &dest), Err(Issue::Conflict));
    assert!(store::list(Some(base), &sources).backups.is_empty());
    assert!(store::restore(base, &sources, item, Action::Restore).is_err());
}

#[test]
fn archive_rejects_stale_hardlinked_or_busy_entries_and_preserves_blocked_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    let base = repository.path();
    let (sources, mut entries) =
        synthetic(tmp.path(), &["a.jsonl", "b.jsonl", "c.jsonl", "d.jsonl"]);
    let main = "12345678-abcd-4000-8181-0123456789ab";
    let child = "12345678-abcd-4000-8181-0123456789ac";
    for (i, id) in [child, main].into_iter().enumerate() {
        fs::remove_file(entries[i].path()).unwrap();
        let mut meta = serde_json::json!({"id":id,"cwd":tmp.path()});
        if id == child {
            meta["source"] =
                serde_json::json!({"subagent":{"thread_spawn":{"parent_thread_id":main}}});
        }
        let header = serde_json::json!({"type":"session_meta","payload":meta});
        fs::write(
            tmp.path().join(format!("rollout-{id}.jsonl")),
            format!("{header}\n{MESSAGE}"),
        )
        .unwrap();
    }
    let mut index = crate::session_history::reader::scan(&sources, None, || true);
    entries[0] = index.related.pop().unwrap();
    entries[1] = index
        .entries
        .into_iter()
        .find(|e| e.native_id.as_deref() == Some(main))
        .unwrap();
    let mut spoofed = entries[0].clone();
    spoofed.parent_id = None;
    assert_eq!(
        store::archive(base, &sources, &[spoofed]),
        Err(Issue::Changed)
    );
    let busy = fs::File::open(entries[0].path()).unwrap();
    #[cfg(target_os = "macos")]
    busy.try_lock().unwrap();
    let link = tmp.path().join("copy");
    fs::hard_link(entries[2].path(), &link).unwrap();
    assert_eq!(
        store::archive(base, &sources, &entries[2..3]),
        Err(Issue::Unsafe)
    );
    fs::write(entries[3].path(), "changed").unwrap();
    assert_eq!(
        store::archive(base, &sources, &entries[3..4]),
        Err(Issue::Changed)
    );
    assert_eq!(
        archive_batch(base, &sources, entries.clone()),
        (0, Some(Issue::Occupied))
    );
    assert!(entries.iter().all(|e| e.path().exists()));
    #[cfg(target_os = "macos")]
    busy.unlock().unwrap();
    drop(busy);
    assert_eq!(
        archive_batch(base, &sources, entries.clone()),
        (2, Some(Issue::Unsafe))
    );
    assert!(entries[2].path().exists() && entries[3].path().exists());
    let listing = store::list(Some(base), &sources);
    assert_eq!((listing.backups.len(), listing.partial), (2, false));
}

#[cfg(target_os = "macos")]
#[test]
fn manifest_lock_ends_with_its_owner_even_if_a_descriptor_is_duplicated() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let repository = tempfile::tempdir()?;
    let base = repository.path();
    let (sources, entries) = synthetic(tmp.path(), &["one.jsonl", "two.jsonl"]);
    assert_eq!(archive_batch(base, &sources, entries), (2, None));
    let initial = store::list(Some(base), &sources);
    assert_eq!(initial.backups.len(), 2);
    let manifest = initial.backups[0].manifest();
    let owner = crate::platform::recovery::Handle::open(&manifest, false)?;
    // Model a descriptor inherited between fork and exec without timing a child.
    let duplicate = owner.try_clone()?;
    let busy = store::list(Some(base), &sources);
    assert_eq!((busy.backups.len(), busy.partial), (1, true));
    assert_ne!(busy.backups[0].manifest(), manifest);
    drop(owner);
    let refreshed = store::list(Some(base), &sources);
    assert_eq!((refreshed.backups.len(), refreshed.partial), (2, false));
    drop(duplicate);
    Ok(())
}

#[test]
fn restore_revalidates_content_manifest_and_target() {
    let tmp = tempfile::tempdir().unwrap();
    let repository = tempfile::tempdir().unwrap();
    let base = repository.path();
    let (sources, entries) = synthetic(tmp.path(), &["abc.jsonl"]);
    let entry = &entries[0];
    store::archive(base, &sources, std::slice::from_ref(entry)).unwrap();
    let item = store::list(Some(base), &sources).backups.pop().unwrap();
    store::restore(base, &sources, &item, Action::Check).unwrap();
    let path = item.dir.join("session.bak");
    fs::write(&path, vec![b'x'; MESSAGE.len()]).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(entry.file.modified))
        .unwrap();
    assert_eq!(
        store::restore(base, &sources, &item, Action::Restore),
        Err(Issue::Changed)
    );
    let mut edited = item.clone();
    edited.record.relative = "../outside.jsonl".into();
    fs::write(item.manifest(), serde_json::to_vec(&edited.record).unwrap()).unwrap();
    assert_eq!(
        store::restore(base, &sources, &edited, Action::Restore),
        Err(Issue::Invalid)
    );
    assert!(store::list(Some(base), &sources).partial);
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

#[test]
fn cleanup_protects_unrestored_expired_missing_and_unrelated_files() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let repository = tempfile::tempdir()?;
    let base = repository.path();
    let (sources, entries) = synthetic(tmp.path(), &["one.jsonl", "two.jsonl"]);
    assert_eq!(archive_batch(base, &sources, entries), (2, None));
    let expired = SystemTime::now() + std::time::Duration::from_secs(9 * 86400);
    let listing = store::list(Some(base), &sources);
    assert_eq!(listing.protected, 2);
    let item = &listing.backups[0];
    let active = tmp.path().join(&item.record.relative);
    let unrelated = base.join("unrelated");
    fs::write(&unrelated, "untouched")?;
    assert_eq!(store::cleanup(base, &sources, expired), Ok(0));
    store::restore(base, &sources, item, Action::Restore).unwrap();
    assert_eq!(store::cleanup(base, &sources, SystemTime::now()), Ok(0));
    fs::write(&active, "new")?;
    assert_eq!(store::cleanup(base, &sources, expired), Ok(0));
    fs::remove_file(&active)?;
    assert_eq!(store::cleanup(base, &sources, expired), Ok(0));
    assert_eq!(store::list(Some(base), &sources).backups.len(), 2);
    fs::write(&active, MESSAGE)?;
    assert_eq!(store::cleanup(base, &sources, expired), Ok(1));
    assert_eq!(fs::read_to_string(active)?, MESSAGE);
    assert_eq!(fs::read_to_string(unrelated)?, "untouched");
    assert_eq!(store::list(Some(base), &sources).backups.len(), 1);
    Ok(())
}

#[test]
fn failed_parent_chain_preflight_keeps_all_originals_and_rejects_malformed_base()
-> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let repository = tempfile::tempdir()?;
    let base = repository.path();
    let (sources, mut entries) = synthetic(tmp.path(), &["child.jsonl", "main.jsonl"]);
    entries[0].root_id = Some(entries[1].id);
    fs::write(entries[1].path(), "stale")?;
    assert_eq!(
        archive_batch(base, &sources, entries.clone()),
        (0, Some(Issue::Changed))
    );
    assert!(entries.iter().all(|e| e.path().exists()));
    assert!(store::list(Some(base), &sources).backups.is_empty());
    let bad = base.join("not-dir");
    fs::write(&bad, "")?;
    assert_eq!(
        archive_batch(&bad, &sources, entries.clone()),
        (0, Some(Issue::Unsafe))
    );
    assert!(entries.iter().all(|e| e.path().exists()));
    assert_eq!(fs::read(&bad)?, Vec::<u8>::new());
    Ok(())
}

#[cfg(windows)]
struct WslTemp {
    place: crate::wsl::Place,
    path: String,
}

#[cfg(windows)]
impl WslTemp {
    fn create(distro: &str) -> Option<Self> {
        let place = crate::wsl::Place {
            distro: Some(distro.to_owned()),
            dir: "/tmp".into(),
        };
        let output = place
            .run(
                &["/usr/bin/mktemp", "-d", "/tmp/fardock-history-test.XXXXXX"],
                b"",
                512,
            )
            .ok()?;
        if output.code != Some(0) {
            return None;
        }
        let path = String::from_utf8(output.bytes).ok()?.trim().to_owned();
        (path.starts_with("/tmp/fardock-history-test.") && !path.contains(char::is_control))
            .then_some(Self { place, path })
    }
}

#[cfg(windows)]
impl Drop for WslTemp {
    fn drop(&mut self) {
        let _ = self
            .place
            .run(&["/usr/bin/rm", "-rf", "--", &self.path], b"", 64);
    }
}

#[cfg(all(windows, test))]
#[test]
#[ignore = "requires a registered Linux WSL distribution; run manually on Windows"]
fn wsl_session_history_archives_and_restores_through_the_distribution() -> anyhow::Result<()> {
    let distro = crate::settings::native::wsl::list()
        .into_iter()
        .find(|name| !name.to_ascii_lowercase().starts_with("docker"))
        .ok_or_else(|| anyhow::anyhow!("No Linux WSL distribution is registered"))?;
    let temp = WslTemp::create(&distro)
        .ok_or_else(|| anyhow::anyhow!("Cannot create an isolated WSL temp directory"))?;
    let home = format!("{}/home", temp.path);
    let root = format!("{home}/.codex/sessions");
    let path = format!("{root}/session.jsonl");
    let created = temp.place.run(&["/usr/bin/mkdir", "-p", &root], b"", 64)?;
    anyhow::ensure!(
        created.code == Some(0),
        "Could not create isolated WSL sessions directory"
    );
    temp.place.replace(&path, None, MESSAGE.as_bytes())?;
    let root_unc = crate::wsl::to_unc(&distro, &root).expect("valid WSL session root");
    let home_unc = crate::wsl::to_unc(&distro, &home).expect("valid WSL CLI Home");
    let mut sources = Sources::default();
    anyhow::ensure!(
        sources.add_wsl(home_unc),
        "Could not register temporary WSL source"
    );
    let index = crate::session_history::reader::catalog(
        &sources,
        None,
        Default::default(),
        || true,
        |_, _, _| {},
    );
    let session_unc = crate::wsl::to_unc(&distro, &path).expect("valid WSL session path");
    let entry = index
        .entries
        .iter()
        .find(|entry| entry.path() == session_unc && entry.root == root_unc)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Temporary WSL history was not indexed"))?;
    let repository = tempfile::tempdir()?;

    store::archive(repository.path(), &sources, std::slice::from_ref(&entry))
        .map_err(|issue| anyhow::anyhow!("WSL history archive failed: {issue:?}"))?;
    anyhow::ensure!(
        temp.place.fingerprint(&path)?.is_none(),
        "WSL session remained after archive"
    );
    let listing = store::list(Some(repository.path()), &sources);
    anyhow::ensure!(
        !listing.partial && listing.backups.len() == 1,
        "WSL backup was not listed"
    );
    let backup = listing.backups[0].clone();
    store::restore(repository.path(), &sources, &backup, Action::Check)
        .map_err(|issue| anyhow::anyhow!("WSL history restore check failed: {issue:?}"))?;

    temp.place.replace(&path, None, b"replacement must win")?;
    anyhow::ensure!(
        store::restore(repository.path(), &sources, &backup, Action::Restore)
            == Err(Issue::Conflict),
        "Restore overwrote an existing WSL session"
    );
    anyhow::ensure!(
        temp.place.read(&path, 1024)?.as_deref() == Some(b"replacement must win".as_slice()),
        "Existing WSL session changed during conflict handling"
    );
    temp.place.remove_file_if_unchanged(
        &path,
        &temp
            .place
            .fingerprint(&path)?
            .expect("replacement fingerprint"),
    )?;
    store::restore(repository.path(), &sources, &backup, Action::Restore)
        .map_err(|issue| anyhow::anyhow!("WSL history restore failed: {issue:?}"))?;
    anyhow::ensure!(
        temp.place.read(&path, 1024)?.as_deref() == Some(MESSAGE.as_bytes()),
        "WSL session contents were not restored"
    );
    let listing = store::list(Some(repository.path()), &sources);
    anyhow::ensure!(
        !listing.partial && listing.backups.is_empty(),
        "Restored WSL history should be classified as restored, not recoverable"
    );
    Ok(())
}
