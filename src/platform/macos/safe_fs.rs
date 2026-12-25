//! macOS does not deny rename while a directory is open. Keep its descriptor,
//! compare identity on confirmation, and create children relative to the handle.
use rustix::fs::{self, Mode, OFlags};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::Path,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_on_relative_creation() -> io::Result<()> {
        let tmp = tempfile::tempdir_in("/tmp")?;
        let root = open(tmp.path(), true, false)?;
        assert!(create_file_at(&root, OsStr::new("../outside")).is_err());
        assert!(create_directory_at(&root, OsStr::new("/")).is_err());
        Ok(())
    }
}
