//! macOS does not deny rename while a directory is open. Keep its descriptor,
//! compare identity on confirmation, and create children relative to the handle.
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const SAFE: OFlags = OFlags::CLOEXEC
    .union(OFlags::NOFOLLOW_ANY)
    .union(OFlags::NONBLOCK);
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);

fn local(file: &File) -> io::Result<()> {
    if fs::fstatfs(file)?.f_flags & libc::MNT_LOCAL as u32 == 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn same(left: &File, right: &File) -> io::Result<bool> {
    let a = left.metadata()?;
    let b = right.metadata()?;
    Ok(a.dev() == b.dev() && a.ino() == b.ino())
}

fn child(name: &OsStr) -> io::Result<&OsStr> {
    if Path::new(name).file_name() != Some(name) {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(name)
}

pub(crate) fn open(path: &Path, directory: bool, writable: bool) -> io::Result<File> {
    let physical = super::paths::physical(path);
    let flags = if directory {
        OFlags::DIRECTORY | OFlags::RDONLY
    } else if writable {
        OFlags::RDWR
    } else {
        OFlags::RDONLY
    };
    let file = File::from(fs::open(
        physical.as_deref().unwrap_or(path),
        SAFE | flags,
        Mode::empty(),
    )?);
    local(&file)?;
    if !directory {
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(ErrorKind::InvalidData.into());
        }
        if writable {
            fs::flock(&file, fs::FlockOperation::NonBlockingLockExclusive)?;
        }
    }
    Ok(file)
}

pub(crate) fn directory_at(parent: &File, name: &OsStr) -> io::Result<File> {
    let fd = fs::openat(
        parent,
        child(name)?,
        SAFE | OFlags::DIRECTORY,
        Mode::empty(),
    )?;
    let dir = File::from(fd);
    local(&dir)?;
    Ok(dir)
}

pub(crate) fn create_directory_at(parent: &File, name: &OsStr) -> io::Result<File> {
    fs::mkdirat(parent, child(name)?, PRIVATE | Mode::XUSR)?;
    directory_at(parent, name)
}

pub(crate) fn create_file_at(parent: &File, name: &OsStr) -> io::Result<File> {
    let fd = fs::openat(
        parent,
        child(name)?,
        SAFE | OFlags::CREATE | OFlags::EXCL | OFlags::RDWR,
        PRIVATE,
    )?;
    Ok(File::from(fd))
}

pub(crate) fn create_file(path: &Path) -> io::Result<File> {
    let dir = open(path.parent().ok_or(ErrorKind::InvalidInput)?, true, false)?;
    create_file_at(&dir, path.file_name().ok_or(ErrorKind::InvalidInput)?)
}

// Both project Skills and the GitHub library publish on the destination volume.
// Never clean up a directory by its untrusted absolute path after it moved.
pub(crate) fn publish_tree(
    parent: &File,
    name: &OsStr,
    tree: &BTreeMap<PathBuf, Option<Vec<u8>>>,
    verified: impl FnOnce(&OsStr) -> bool,
) -> io::Result<()> {
    let name = child(name)?;
    let temp = format!(".fardock-skill-{}", uuid::Uuid::new_v4());
    let temp = OsStr::new(&temp);
    let stage = create_directory_at(parent, temp)?;
    let mut dirs = BTreeMap::new();
    dirs.insert(Path::new(""), stage);
    let mut created = Vec::new();
    let result = (|| -> io::Result<()> {
        for (path, data) in tree {
            let ancestor = path.parent().ok_or(ErrorKind::InvalidInput)?;
            let dir = dirs.get(ancestor).ok_or(ErrorKind::InvalidInput)?;
            let part = path.file_name().ok_or(ErrorKind::InvalidInput)?;
            if let Some(bytes) = data {
                let mut file = create_file_at(dir, part)?;
                created.push((ancestor, part, AtFlags::empty()));
                file.write_all(bytes)?;
                file.sync_all()?;
            } else {
                let folder = create_directory_at(dir, part)?;
                created.push((ancestor, part, AtFlags::REMOVEDIR));
                dirs.insert(path.as_path(), folder);
            }
        }
        if !verified(temp) || !same(&dirs[Path::new("")], &directory_at(parent, temp)?)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::renameat_with(parent, temp, parent, name, RenameFlags::NOREPLACE)?;
        Ok(())
    })();
    if result.is_err() {
        for (ancestor, part, flags) in created.into_iter().rev() {
            let _ = fs::unlinkat(&dirs[ancestor], part, flags);
        }
        if directory_at(parent, temp)
            .is_ok_and(|fd| same(&fd, &dirs[Path::new("")]).unwrap_or(false))
        {
            let _ = fs::unlinkat(parent, temp, AtFlags::REMOVEDIR);
        }
    }
    result
}

#[test]
fn staging_is_relative_and_cannot_replace_an_empty_directory() -> io::Result<()> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let root = open(tmp.path(), true, false)?;
    let dest = OsStr::new("existing");
    let before = create_directory_at(&root, dest)?;
    let files = BTreeMap::from([
        (PathBuf::from("docs"), None),
        (PathBuf::from("docs/text.md"), Some(b"reviewed".to_vec())),
        (PathBuf::from("SKILL.md"), Some(b"demo".to_vec())),
    ]);
    assert!(publish_tree(&root, dest, &files, |_| true).is_err());
    assert!(publish_tree(&root, OsStr::new("stale"), &files, |_| false).is_err());
    assert!(same(&before, &directory_at(&root, dest)?)?);
    assert_eq!(tmp.path().read_dir()?.count(), 1);
    assert!(create_file_at(&root, OsStr::new("../outside")).is_err());
    assert!(create_directory_at(&root, OsStr::new("/")).is_err());
    Ok(())
}
