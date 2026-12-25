//! Trust checks for host-mediated provider import only. No lifecycle commands.
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
// This is compile-time policy, NOT a field a package or a remote catalog can set.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::plugins) struct Target {
    plugin: String,
    protocol: String,
    pub(super) instance: String,
    marker: String,
    version: String,
    pub(super) image: String,
    pub(super) sha256: String,
}

pub(in crate::plugins) fn approved(id: &str) -> Option<&'static Target> {
    static POLICY: std::sync::LazyLock<Vec<Target>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../packaging/provider-targets.json"))
            .unwrap_or_default()
    });
    let mut matching = POLICY.iter().filter(|entry| entry.plugin == id);
    let entry = matching.next()?;
    let segment = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    (matching.next().is_none()
        && entry.protocol == "agent-profiles-v1"
        && [&entry.instance, &entry.version, &entry.marker, &entry.image]
            .iter()
            .all(|s| segment(s))
        && entry.sha256.len() == 64
        && entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(entry)
}

fn locked(path: &Path, max: u64) -> Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.len() <= max
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Invalid component file"
    );
    Ok(file)
}

fn directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Invalid component directory"
    );
    Ok(())
}

pub(super) fn verify_profile_root(target: &Target, root: &Path) -> Result<PathBuf> {
    let release_dir = root.join("releases").join(&target.version);
    for dir in [
        root,
        &root.join("data"),
        &root.join("releases"),
        &release_dir,
    ] {
        directory(dir)?;
    }
    let record: serde_json::Value =
        serde_json::from_reader(locked(&root.join(&target.marker), 4096)?)?;
    let mut version = String::new();
    locked(&root.join("current.txt"), 120)?.read_to_string(&mut version)?;
    ensure!(
        record["managedBy"] == target.instance
            && record["instance"] == target.instance
            && record["installDir"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&root.to_string_lossy()))
            && version.trim() == target.version,
        "版本校验失败 / Unverified component version"
    );
    Ok(release_dir.join(&target.image))
}

#[test]
fn approved_targets_are_unique_and_versioned() {
    let rules: Vec<Target> =
        serde_json::from_str(include_str!("../../../packaging/provider-targets.json")).unwrap();
    assert!(!rules.is_empty());
    for target in rules {
        assert_eq!(approved(&target.plugin).unwrap().sha256, target.sha256);
    }
    assert!(approved("arbitrary.plugin").is_none());
}
