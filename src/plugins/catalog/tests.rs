use super::*;
use crate::plugins::Action;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions};

// Exercise the actual v1 verifier, including old packages without optional metadata.
fn write(path: &Path, id: &str, version: &str, kind: &str, value: &str) -> Result<()> {
    let data = serde_json::to_vec(&json!({"title":value}))?;
    let raw = serde_json::to_vec(&json!({
        "id": id,
        "name": "示例",
        "version": version,
        "apiVersion": 1,
        "type": kind,
        "target": "universal",
        "entry": "panel.json",
        "files": {"panel.json": format!("{:x}", Sha256::digest(&data))}
    }))?;
    let mut archive = ZipWriter::new(fs::File::create(path)?);
    for (name, content) in [("manifest.json", raw), ("panel.json", data)] {
        archive.start_file(name, SimpleFileOptions::default())?;
        archive.write_all(&content)?;
    }
    archive.finish()?;
    Ok(())
}

#[test]
fn scan_is_shallow_verifies_legacy_releases_and_preserves_semver_history() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let store = Store::new(dir, None);
    for version in ["1.9.0", "1.10.0", "1.10.0-rc.1"] {
        write(
            &dir.join(format!("插件 {version}.fdplug")),
            "demo.cards",
            version,
            "declarative",
            "ok",
        )?;
    }
    write(
        &dir.join("A.FDPLUG"),
        "demo.colors",
        "1.0.0",
        "resource",
        "red",
    )?;
    fs::write(dir.join("bad.fdplug"), b"not a ZIP")?;
    fs::write(dir.join("ignored.txt"), b"text")?;
    let nested = dir.join("nested");
    fs::create_dir(&nested)?;
    write(
        &nested.join("ignored.fdplug"),
        "demo.nested",
        "1.0.0",
        "resource",
        "ok",
    )?;
    let catalog = store.scan(dir)?;
    assert_eq!(catalog.directory, dir);
    assert_eq!(catalog.warnings.len(), 1);
    assert!(catalog.warnings[0].contains("bad.fdplug"));
    assert_eq!(
        catalog
            .latest()
            .map(|c| c.manifest.id.as_str())
            .collect::<Vec<_>>(),
        ["demo.cards", "demo.colors"]
    );
    assert_eq!(
        catalog
            .versions("demo.cards")
            .map(|c| c.manifest.version.as_str())
            .collect::<Vec<_>>(),
        ["1.10.0", "1.10.0-rc.1", "1.9.0"]
    );
    assert!(store.load()?.records.is_empty());
    assert!(fs::read_dir(dir.join("plugins/staging"))?.next().is_none());
    let mut host = Host::load(store)?;
    let preview = host.inspect_candidate(&catalog.entries[2])?;
    host.apply(Action::Install, Some(preview), true)?;
    let mut installed = host.items().remove(0);
    assert_eq!(
        catalog.update_for(&installed).unwrap().manifest.version,
        "1.10.0"
    );
    for version in ["1.10.0", "1.10.0+rebuild", "2.0.0"] {
        installed.manifest.version = version.into();
        assert!(catalog.update_for(&installed).is_none());
    }
    Ok(())
}

#[test]
fn update_feedback_requires_matching_source_and_a_complete_current_catalog() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Store::new(root.path(), None);
    write(
        &root.path().join("card.fdplug"),
        "example.card",
        "1.9.0",
        "resource",
        "red",
    )?;
    let mut catalog = store.scan(root.path())?;
    let mut host = Host::load(store)?;
    let preview = host.inspect_candidate(&catalog.entries[0])?;
    host.apply(Action::Install, Some(preview), true)?;
    let item = host.items().remove(0);
    assert_eq!(catalog.no_update_reason(&item), UpdateStatus::Current);
    catalog.entries[0].manifest.version = "1.10.0".into();
    assert_eq!(
        catalog.update_for(&item).unwrap().manifest.version,
        "1.10.0"
    );
    catalog.entries[0].origin = crate::plugins::trust::Origin::Official;
    assert!(catalog.update_for(&item).is_none());
    assert_eq!(
        catalog.no_update_reason(&item),
        UpdateStatus::DifferentSource
    );
    catalog.entries.clear();
    assert_eq!(catalog.no_update_reason(&item), UpdateStatus::Missing);
    catalog
        .incompatible
        .push((item.manifest.id.clone(), "1.11.0".into()));
    assert_eq!(catalog.no_update_reason(&item), UpdateStatus::Incompatible);
    catalog.offline = true;
    assert_eq!(catalog.no_update_reason(&item), UpdateStatus::Incomplete);
    Ok(())
}

#[test]
fn collapse_identical_copies_and_exclude_ambiguous_versions_and_types() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let store = Store::new(dir, None);
    for (name, version, value) in [
        ("a", "1.0.0", "same"),
        ("b", "1.0.0", "same"),
        ("c", "2.0.0", "apple"),
        ("d", "2.0.0", "orange"),
        ("e", "3.0.0+one", "same"),
        ("f", "3.0.0+two", "same"),
    ] {
        write(
            &dir.join(format!("{name}.fdplug")),
            "demo.colors",
            version,
            "resource",
            value,
        )?;
    }
    write(
        &dir.join("r.fdplug"),
        "demo.mixed",
        "1.0.0",
        "resource",
        "ok",
    )?;
    write(
        &dir.join("s.fdplug"),
        "demo.mixed",
        "2.0.0",
        "declarative",
        "ok",
    )?;
    let catalog = store.scan(dir)?;
    assert_eq!(catalog.warnings.len(), 3);
    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.entries[0].path, dir.join("a.fdplug"));
    Ok(())
}

#[test]
fn recheck_the_selected_package_and_installed_version_before_updating() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let old = dir.join("first.fdplug");
    let path = dir.join("latest.fdplug");
    write(&old, "demo.colors", "1.0.0", "resource", "red")?;
    write(&path, "demo.colors", "1.1.0", "resource", "blue")?;
    let store = Store::new(dir, None);
    let mut host = Host::load(Store::new(dir, None))?;
    let preview = host.inspect(&old)?;
    host.apply(Action::Install, Some(preview), true)?;
    let catalog = store.scan(dir)?;
    let mut other = host.items().remove(0);
    other.origin = crate::plugins::trust::Origin::Official;
    assert!(catalog.update_for(&other).is_none());
    let candidate = catalog.update_for(&host.items()[0]).unwrap();
    assert!(host.inspect_candidate(&catalog.entries[1]).is_err());
    write(&path, "demo.colors", "1.1.0", "resource", "changed")?;
    assert!(host.inspect_candidate(candidate).is_err());
    let rescanned = store.scan(dir)?;
    let selected = rescanned.update_for(&host.items()[0]).unwrap();
    let preview = host.inspect_candidate(selected)?;
    host.apply(Action::Install, Some(preview), true)?;
    assert_eq!(host.items()[0].manifest, selected.manifest);
    assert!(host.inspect_candidate(selected).is_err());
    assert!(rescanned.update_for(&host.items()[0]).is_none());
    Ok(())
}

#[test]
fn reject_unsafe_or_oversized_directories_before_staging() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let store = Store::new(dir, None);
    assert!(store.scan(Path::new("relative")).is_err());
    assert!(store.scan(dir)?.entries.is_empty());
    for index in 0..=MAX_PACKAGES {
        fs::write(dir.join(format!("{index}.fdplug")), [])?;
    }
    assert!(store.scan(&dir.join("0.fdplug")).is_err());
    assert!(store.scan(dir).is_err());
    assert!(!dir.join("plugins").exists());
    Ok(())
}
