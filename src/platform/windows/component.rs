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
const TRUSTED_SERVICE: &str = "pre-0.0.4";
pub(crate) const IMAGE: &str = "c1a83a933f39f16b0438f51d18123911983a1de12efa00cdb15a534403bfcc01";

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

pub(crate) fn verify_profile_root(root: &Path) -> Result<PathBuf> {
    let release_dir = root.join("releases").join(TRUSTED_SERVICE);
    for dir in [
        root,
        &root.join("data"),
        &root.join("releases"),
        &release_dir,
    ] {
        directory(dir)?;
    }
    let record: serde_json::Value =
        serde_json::from_reader(locked(&root.join(".tap-code-managed"), 4096)?)?;
    let mut version = String::new();
    locked(&root.join("current.txt"), 120)?.read_to_string(&mut version)?;
    ensure!(
        record["managedBy"] == "tap-code"
            && record["instance"] == "tap-code"
            && record["installDir"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&root.to_string_lossy()))
            && version.trim() == TRUSTED_SERVICE,
        "版本校验失败 / Unverified component version"
    );
    Ok(release_dir.join("tap-code-server.exe"))
}
