//! 改动文件：都不覆盖已有的同名项，编辑则要求内容仍是主控端看到的版本。
use super::*;
use std::io::Write as _;

#[derive(Deserialize)]
pub(super) struct SaveArgs {
    path: String,
    revision: String,
}

#[derive(Deserialize)]
pub(super) struct CreateArgs {
    /// 上级目录。
    path: String,
    name: String,
    folder: bool,
}

#[derive(Deserialize)]
pub(super) struct RenameArgs {
    path: String,
    name: String,
}

fn failed(err: io::Error) -> Fault {
    match err.kind() {
        io::ErrorKind::AlreadyExists => Fault::Conflict,
        _ => Fault::WriteFailed,
    }
}

/// 写入期间占住各级目录，不让它们被改名或换成链接。
#[cfg(windows)]
pub(super) fn pin(root: &Root, folder: &str) -> Result<Vec<fs::File>, Fault> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let mut path = root.dir.clone();
    let mut pins = Vec::new();
    let names = folder.split('/').filter(|_| !folder.is_empty()).map(Some);
    for name in std::iter::once(None).chain(names) {
        if let Some(name) = name {
            if !allowed_name(name) {
                return Err(Fault::Outside);
            }
            path.push(name);
        }
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        let meta = handle.metadata()?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(Fault::Outside);
        }
        pins.push(handle);
    }
    Ok(pins)
}

#[cfg(not(windows))]
pub(super) fn pin(_: &Root, _: &str) -> Result<(), Fault> {
    Ok(())
}

pub(super) fn save(root: &Root, ask: &SaveArgs, bytes: &[u8]) -> Result<Reply, Fault> {
    if bytes.len() > MAX_WRITE {
        return Err(Fault::Large);
    }
    let (folder, _) = split(&ask.path);
    let _pins = pin(root, folder)?;
    let path = root.resolve(&ask.path)?;
    let folder = root.resolve(folder)?;
    if path.parent() != Some(folder.as_path()) {
        return Err(Fault::Outside);
    }
    let unchanged = || {
        let (now, linked) = read_file(&path, MAX_READ)?;
        if linked {
            // 换掉文件会断开硬链接，另一处就不再同步。
            return Err(Fault::Outside);
        }
        if revision(&now) != ask.revision {
            return Err(Fault::Changed);
        }
        Ok(())
    };
    unchanged()?;
    let permissions = path.symlink_metadata()?.permissions();
    if permissions.readonly() {
        return Err(Fault::WriteFailed);
    }
    let staged = Staged(folder.join(format!(".fardock-{}.tmp", uuid::Uuid::new_v4().simple())));
    let mut file = fs::File::create_new(&staged.0).map_err(failed)?;
    file.write_all(bytes)
        .and_then(|()| file.set_permissions(permissions))
        .and_then(|()| file.sync_all())
        .map_err(failed)?;
    drop(file);
    // 写临时文件期间，对方可能正在改同一个文件。
    if root.resolve(&ask.path)? != path {
        return Err(Fault::Changed);
    }
    unchanged()?;
    fs::rename(&staged.0, &path).map_err(|_| Fault::WriteFailed)?;
    Ok(json!({ "revision": revision(bytes) }).into())
}

/// 未能换上的临时文件随它清除。
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// 新名字对应的位置，已被占用时拒绝。
fn vacant(folder: &Path, name: &str) -> Result<PathBuf, Fault> {
    if !allowed_name(name) {
        return Err(Fault::InvalidName);
    }
    let target = folder.join(name);
    match target.symlink_metadata() {
        Ok(_) => Err(Fault::Conflict),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(target),
        Err(err) => Err(failed(err)),
    }
}

pub(super) fn create(root: &Root, ask: &CreateArgs) -> Result<Reply, Fault> {
    let _pins = pin(root, &ask.path)?;
    let folder = root.resolve(&ask.path)?;
    if !folder.is_dir() {
        return Err(Fault::Outside);
    }
    let target = vacant(&folder, &ask.name)?;
    if ask.folder {
        fs::create_dir(&target).map_err(failed)?;
    } else {
        fs::File::create_new(&target).map_err(failed)?;
    }
    Ok(json!({ "path": join(&ask.path, &ask.name) }).into())
}

pub(super) fn rename(root: &Root, ask: &RenameArgs) -> Result<Reply, Fault> {
    if ask.path.is_empty() {
        return Err(Fault::Outside);
    }
    let (parent, _) = split(&ask.path);
    let _pins = pin(root, parent)?;
    let folder = root.resolve(parent)?;
    let source = root.resolve(&ask.path)?;
    if source.parent() != Some(folder.as_path()) {
        return Err(Fault::Outside);
    }
    let target = vacant(&folder, &ask.name)?;
    rename_exclusive(&source, &target).map_err(failed)?;
    Ok(json!({ "path": join(parent, &ask.name) }).into())
}

/// 目标已存在时失败，不像 `fs::rename` 那样直接替换。
#[cfg(windows)]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: 两个缓冲都以 NUL 结尾，在同步调用返回前有效。
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: 两个字符串在调用期间有效。
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let code = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            1, // RENAME_NOREPLACE
        )
    };
    // SAFETY: 同上。
    #[cfg(target_os = "macos")]
    let code = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    let code = {
        let _ = (&from, &to);
        return Err(io::ErrorKind::Unsupported.into());
    };
    if code != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
