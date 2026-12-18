//! Read CLI documents and publish only the generated Codex profile. All file
//! operations are relative to an open directory; never follow user symlinks.
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(crate) struct Directory(File);

impl Directory {
    pub(crate) fn open(dir: &Path) -> io::Result<Self> {
        if !dir.is_absolute() || dir.file_name().is_none() {
            return Err(ErrorKind::InvalidInput.into());
        }
        let full = super::paths::physical(dir);
        let mut file = File::open("/")?;
        for component in full.as_deref().unwrap_or(dir).components() {
            match component {
                Component::RootDir => continue,
                Component::Normal(name) => {
                    file = fs::openat(&file, name, READ | OFlags::DIRECTORY, Mode::empty())?.into();
                }
                _ => return Err(ErrorKind::InvalidInput.into()),
            }
        }
        Ok(Self(file))
    }

    pub(crate) fn open_file(&self, name: &OsStr) -> io::Result<Option<File>> {
        if Path::new(name).file_name() != Some(name) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let file = match fs::openat(&self.0, name, READ | OFlags::NONBLOCK, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Some(file))
    }

    pub(crate) fn read(&self, name: &OsStr, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let Some(file) = self.open_file(name)? else {
            return Ok(None);
        };
        if file.metadata()?.len() > limit as u64 {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut data = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut data)?;
        if data.len() > limit {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Some(data))
    }

    pub(crate) fn publish(
        &self,
        dir: &Path,
        name: &OsStr,
        before: Option<&[u8]>,
        data: &[u8],
    ) -> io::Result<()> {
        let limit = crate::extensions::CODEX_PROFILE_LIMIT;
        if data.len() > limit || self.0.metadata()?.mode() & 0o002 != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let staging = format!(".cli-manager-{}.tmp", uuid::Uuid::new_v4());
        let mut file = File::from(fs::openat(
            &self.0,
            staging.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        let result = (|| {
            file.write_all(data)?;
            file.sync_all()?;
            let current = Self::open(dir)?.0.metadata()?;
            let original = self.0.metadata()?;
            if (original.dev(), original.ino()) != (current.dev(), current.ino())
                || self.read(name, limit)?.as_deref() != before
            {
                return Err(ErrorKind::AlreadyExists.into());
            }
            if before.is_none() {
                fs::renameat_with(
                    &self.0,
                    staging.as_str(),
                    &self.0,
                    name,
                    RenameFlags::NOREPLACE,
                )?;
            } else {
                fs::renameat(&self.0, staging.as_str(), &self.0, name)?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::unlinkat(&self.0, staging.as_str(), AtFlags::empty());
        }
        result
    }
}

pub(crate) fn read_native(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let parent = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    match Directory::open(parent) {
        Ok(dir) => dir.read(name, crate::extensions::NATIVE_CONFIG_LIMIT),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[test]
fn profile_conflicts_links_and_swapped_parent_fail_closed() -> io::Result<()> {
    use std::fs;
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("中文 home");
    fs::create_dir(&dir)?;
    let lock = Directory::open(&dir)?;
    let name = OsStr::new("test.config.toml");
    let file = dir.join(name);
    lock.publish(&dir, name, None, b"first")?;
    assert_eq!(fs::metadata(&file)?.mode() & 0o077, 0);
    fs::write(&file, "other")?;
    assert!(lock.publish(&dir, name, Some(b"first"), b"new").is_err());
    assert_eq!(fs::read(&file)?, b"other");
    let link = dir.join("unsafe");
    symlink(&file, &link)?;
    assert!(read_native(&link).is_err());
    assert!(lock.read(name, 3).is_err());
    fs::rename(&dir, tmp.path().join("moved"))?;
    fs::create_dir(&dir)?;
    assert!(lock.publish(&dir, name, Some(b"other"), b"new").is_err());
    assert!(!file.exists());
    assert_eq!(fs::read_dir(tmp.path().join("moved"))?.count(), 2);
    Ok(())
}
