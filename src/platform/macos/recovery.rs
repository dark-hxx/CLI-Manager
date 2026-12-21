//! macOS advisory locks do not prevent renames. Pin both directories, use
//! exclusive renames and verify the inode again after each transfer.
use super::extensions;
use rustix::fs::{self, AtFlags, FlockOperation, RenameFlags};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind},
    ops::{Deref, DerefMut},
    path::{Component, Path, PathBuf},
};

pub(crate) fn directory(path: &Path) -> io::Result<File> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ErrorKind::InvalidInput.into());
    }
    extensions::open(path, true, false)
}

fn parent(path: &Path) -> io::Result<File> {
    directory(path.parent().ok_or(ErrorKind::InvalidInput)?)
}

fn name(path: &Path) -> io::Result<&OsStr> {
    path.file_name()
        .ok_or_else(|| ErrorKind::InvalidInput.into())
}

fn same(a: &File, b: &File) -> io::Result<()> {
    if !extensions::same(a, b)? {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(crate) fn create_directory(path: &Path) -> io::Result<()> {
    extensions::create_directory_at(&parent(path)?, name(path)?)?;
    Ok(())
}

pub(crate) fn remove_empty(path: &Path) -> io::Result<()> {
    Ok(fs::unlinkat(
        parent(path)?,
        name(path)?,
        AtFlags::REMOVEDIR,
    )?)
}

pub(crate) struct Handle {
    file: File,
    dir: File,
    path: PathBuf,
}

impl Drop for Handle {
    fn drop(&mut self) {
        // flock follows the open file description. A concurrent fork can hold
        // a duplicate until exec, even with CLOEXEC. End our lock before the
        // next manifest scan rather than waiting for the last descriptor.
        let _ = fs::flock(&self.file, FlockOperation::Unlock);
    }
}

impl Deref for Handle {
    type Target = File;

    fn deref(&self) -> &File {
        &self.file
    }
}

impl DerefMut for Handle {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.file
    }
}

impl Handle {
    pub(crate) fn open(path: &Path, create: bool) -> io::Result<Self> {
        let dir = parent(path)?;
        let file = if create {
            extensions::create_file_at(&dir, name(path)?)?
        } else {
            extensions::open(path, false, false)?
        };
        fs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        let handle = Self {
            file,
            dir,
            path: path.into(),
        };
        handle.verify()?;
        Ok(handle)
    }

    pub(crate) fn verify(&self) -> io::Result<()> {
        same(&self.dir, &parent(&self.path)?)?;
        same(&self.file, &extensions::open(&self.path, false, false)?)
    }

    pub(crate) fn move_to(&mut self, target: &Path, destination: &File) -> io::Result<()> {
        let to = parent(target)?;
        same(&to, destination)?;
        self.verify()?;
        let from = name(&self.path)?;
        let next = name(target)?;
        fs::renameat_with(&self.dir, from, &to, next, RenameFlags::NOREPLACE)?;
        let previous = std::mem::replace(&mut self.dir, to);
        let old = std::mem::replace(&mut self.path, target.to_owned());
        if let Err(e) = self.verify() {
            // A swapped entry must never be unlinked or replace a new original.
            let _ = fs::renameat_with(
                &self.dir,
                next,
                &previous,
                name(&old)?,
                RenameFlags::NOREPLACE,
            );
            return Err(e);
        }
        Ok(())
    }

    // Only verified obsolete backups, metadata and staging files reach here.
    // Move to an unpredictable private name before removing a known filename.
    pub(crate) fn remove(&self) -> io::Result<()> {
        self.verify()?;
        let stage = self
            .path
            .with_file_name(format!(".fardock-retired-{}", uuid::Uuid::new_v4()));
        let from = name(&self.path)?;
        let to = name(&stage)?;
        fs::renameat_with(&self.dir, from, &self.dir, to, RenameFlags::NOREPLACE)?;
        let result = (|| {
            same(&self.file, &extensions::open(&stage, false, false)?)?;
            Ok(fs::unlinkat(&self.dir, to, AtFlags::empty())?)
        })();
        if result.is_err() {
            let _ = fs::renameat_with(&self.dir, to, &self.dir, from, RenameFlags::NOREPLACE);
        }
        result
    }
}

#[test]
fn no_replace_restore_and_stale_cleanup_never_unlink_replacements() -> io::Result<()> {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir_in("/tmp")?;
    let root = temp.path();
    let original = root.join("source.jsonl");
    let backup = root.join("session.bak");
    let moved = root.join("old.bak");
    fs::write(&backup, b"history")?;
    let mut file = Handle::open(&backup, false)?;
    fs::write(&original, b"new")?;
    assert_eq!(
        file.move_to(&original, &directory(root)?)
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    fs::rename(&backup, &moved)?;
    symlink(&original, &backup)?;
    assert!(file.remove().is_err());
    assert!(Handle::open(&backup, false).is_err());
    assert_eq!(fs::read(&original)?, b"new");
    assert_eq!(fs::read(&moved)?, b"history");
    Ok(())
}
