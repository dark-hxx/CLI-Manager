//! The file tree passes canonical, project-checked paths. Keep parent handles
//! for mutations and let the filesystem enforce exclusivity (including APFS
//! case and normalization aliases), not just the earlier UI preflight.
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSFileManager, NSString, NSURL};
use rustix::fs::{self, Mode, OFlags, RenameFlags};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind},
    path::Path,
};

const SAFE: OFlags = OFlags::NOFOLLOW_ANY.union(OFlags::CLOEXEC);

fn parent(path: &Path) -> io::Result<(File, &OsStr)> {
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    let handle = fs::open(dir, SAFE | OFlags::DIRECTORY, Mode::empty())?;
    Ok((handle.into(), name))
}

pub(crate) fn open_read(path: &Path) -> io::Result<File> {
    // A FIFO substituted after enumeration must not block a background worker.
    let physical = super::paths::physical(path);
    let path = physical.as_deref().unwrap_or(path);
    Ok(fs::open(
        path,
        SAFE | OFlags::RDONLY | OFlags::NONBLOCK,
        Mode::empty(),
    )?
    .into())
}

/// For history, Hook channels and alert sounds, also reject hard links:
/// an entry in the selected directory must not alias another document.
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    super::cli_config::Directory::open(parent)?
        .open_file(name)?
        .ok_or_else(|| ErrorKind::NotFound.into())
}

pub(crate) fn create_file(path: &Path) -> io::Result<File> {
    Ok(fs::open(
        path,
        SAFE | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
        Mode::from_raw_mode(0o666),
    )?
    .into())
}

pub(crate) fn create_dir(path: &Path) -> io::Result<()> {
    let (dir, name) = parent(path)?;
    Ok(fs::mkdirat(dir, name, Mode::from_raw_mode(0o777))?)
}

pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let (source, old) = parent(from)?;
    let (dest, new) = parent(to)?;
    fs::renameat_with(source, old, dest, new, RenameFlags::NOREPLACE)?;
    Ok(())
}

// No shell, Finder automation, or fallback to permanent removal. The caller
// has inspected the entire batch; check again before each path-based API call.
pub(crate) fn trash(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let opened = open_read(path)?;
    let meta = opened.metadata()?;
    if !meta.is_dir() && !meta.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let path = path.to_str().ok_or(ErrorKind::InvalidInput)?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), meta.is_dir());
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|_| io::Error::other("Could not move item to Trash"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn rejects_replaced_parent_for_read_create_move_and_trash() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().canonicalize()?;
        let folder = root.join("real");
        create_dir(&folder)?;
        let source = folder.join("file");
        create_file(&source)?;
        let alias = root.join("link");
        symlink(&folder, &alias)?;
        assert!(open_read(&alias.join("file")).is_err());
        assert!(create_file(&alias.join("new")).is_err());
        assert!(create_dir(&alias.join("dir")).is_err());
        assert!(rename_exclusive(&source, &alias.join("new")).is_err());
        assert!(trash(&alias.join("missing")).is_err());
        assert!(source.is_file());
        Ok(())
    }
}
