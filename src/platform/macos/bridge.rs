//! Finder, an interactive shell and the CLI need not share TMPDIR. Resolve the
//! account's system temporary directory independently in the app and callback.
use super::paths;
use rustix::fs::{self, Mode, OFlags};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

pub(crate) fn root() -> io::Result<PathBuf> {
    let mut bytes = [0u8; libc::PATH_MAX as usize];
    // SAFETY: confstr writes at most the supplied buffer length, including NUL.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
        )
    };
    if len <= 1 || len > bytes.len() || bytes[len - 1] != 0 {
        return Err(ErrorKind::InvalidData.into());
    }
    let path = Path::new(OsStr::from_bytes(&bytes[..len - 1]));
    let root = paths::physical(path).unwrap_or_else(|| path.to_owned());
    // The system directory can be searchable by others, but must not be
    // writable by them. Individual channels are always owner-only.
    if !root.is_absolute() || !checked_dir(&root, 0o022) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(root)
}

pub(crate) fn private_dir(path: &Path) -> bool {
    checked_dir(path, 0o077)
}

fn checked_dir(path: &Path, forbidden: u32) -> bool {
    let flags = OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW_ANY;
    let Ok(fd) = fs::open(path, flags, Mode::empty()) else {
        return false;
    };
    // SAFETY: geteuid has no arguments and no memory requirements.
    let uid = unsafe { libc::geteuid() };
    File::from(fd)
        .metadata()
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & forbidden == 0)
}
