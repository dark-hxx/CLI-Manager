//! 本机安全路径检查、目录链固定与 CLI 配置文件受保护读写。
use crate::files::is_link;
#[cfg(target_os = "macos")]
use crate::platform::safe_fs as mac;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 256 * 1024;
pub(crate) const CODEX_PROFILE_LIMIT: usize = 4 * 1024 * 1024;
#[cfg(target_os = "macos")]
pub(crate) const NATIVE_CONFIG_LIMIT: usize = MAX_BYTES;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConfigIssue {
    Unsafe,
    Format,
    Limit,
    Changed,
    Busy,
    Permission,
    Io,
    Incomplete,
}

impl From<io::Error> for ConfigIssue {
    fn from(value: io::Error) -> Self {
        #[cfg(target_os = "macos")]
        if value.raw_os_error() == Some(libc::ELOOP) || value.kind() == io::ErrorKind::InvalidData {
            return Self::Unsafe;
        }
        #[cfg(windows)]
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        #[cfg(windows)]
        if matches!(
            value.raw_os_error().map(|n| n as u32),
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        ) {
            return Self::Busy;
        }
        match value.kind() {
            io::ErrorKind::WouldBlock => Self::Busy,
            io::ErrorKind::AlreadyExists => Self::Changed,
            io::ErrorKind::PermissionDenied => Self::Permission,
            _ => Self::Io,
        }
    }
}

#[cfg(target_os = "macos")]
use crate::platform::paths::same_path;

#[cfg(not(target_os = "macos"))]
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

pub(crate) fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|s| s.len() <= 4096)
        && path.components().all(|part| match part {
            Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
            Component::RootDir => true,
            Component::Normal(name) => name.to_str().is_some_and(|s| {
                (cfg!(target_os = "macos") || (!s.contains(':') && !s.ends_with(['.', ' '])))
                    && !s.chars().any(char::is_control)
            }),
            _ => false,
        })
}

/// Only a missing component on a reachable local drive proves absence.
#[cfg(windows)]
pub(crate) fn missing_local_program(path: &Path) -> bool {
    if !local_path(path) || !local_drive(path) {
        return false;
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Normal(_)) {
            match fs::symlink_metadata(&current) {
                Ok(meta) if !is_link(&meta) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
                _ => return false,
            }
        }
    }
    false
}

// 从卷根逐层检查，包含用户所选目录及其父目录，不能经由符号链接或 Junction 扩大检查范围。
fn plain_path(path: &Path) -> Result<fs::Metadata, ConfigIssue> {
    if !local_path(path) {
        return Err(ConfigIssue::Unsafe);
    }
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Normal(_))
            && current != path
            && is_link(&fs::symlink_metadata(&current)?)
        {
            return Err(ConfigIssue::Unsafe);
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if is_link(&meta) {
        return Err(ConfigIssue::Unsafe);
    }
    Ok(meta)
}

pub(crate) fn local_metadata(path: &Path) -> Option<fs::Metadata> {
    plain_path(path).ok()
}

/// 在读取路径前排除 UNC、映射网络盘和非普通目录链。
pub(crate) fn local_drive_metadata(path: &Path) -> Option<fs::Metadata> {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return None;
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            return None;
        };
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // SAFETY: 以 NUL 结尾的卷根。仅允许可移动、本地及 RAM 盘。
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
            return None;
        }
    }
    local_metadata(path)
}

#[cfg(not(target_os = "macos"))]
fn allowed(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '<', '>', '"', '*', '?', '|', '~'])
        && !name.chars().any(char::is_control)
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().count() == 1
            && stem.ends_with([
                '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
            ]))
}

fn normalized(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn safe_root(path: &Path) -> bool {
    if !local_path(path) || path.file_name().is_none() || path.components().count() > 48 {
        return false;
    }
    if dirs::home_dir().is_none_or(|home| normalized(&home) == normalized(path)) {
        return false;
    }
    path.components().all(|component| match component {
        Component::Normal(name) => name.to_str().is_some_and(|s| {
            #[cfg(target_os = "macos")]
            let valid = crate::files::allowed_name(name)
                && !s.contains(['\u{feff}', '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}'])
                && !s
                    .chars()
                    .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}'));
            #[cfg(not(target_os = "macos"))]
            let valid = allowed(s);
            valid && !s.eq_ignore_ascii_case(".git")
        }),
        _ => true,
    })
}

/// Check leaf existence/type without rejecting directory junctions on `%TEMP%` ancestors.
#[cfg(not(target_os = "macos"))]
pub(crate) fn local_temp_leaf_metadata(path: &Path) -> Option<fs::Metadata> {
    if !local_path(path) {
        return None;
    }
    #[cfg(windows)]
    if !local_drive(path) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    (!is_link(&meta)).then_some(meta)
}

#[cfg(windows)]
pub(crate) fn local_drive(path: &Path) -> bool {
    use std::path::Prefix;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: 以 NUL 结尾的卷根。先排除映射的网络驱动器，再打开路径。
    matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn local_drive(_: &Path) -> bool {
    false
}

enum Access {
    Read,
    Exclusive,
    #[cfg(not(target_os = "macos"))]
    PublishParent,
}

fn guarded(path: &Path, directory: bool) -> Result<File, ConfigIssue> {
    open_checked(path, directory, Access::Read)
}

fn exclusive(path: &Path) -> Result<File, ConfigIssue> {
    open_checked(path, false, Access::Exclusive)
}

// Windows 在重命名子目录时需要写入目标父目录。只在发布瞬间共享写，不共享删除。
#[cfg(not(target_os = "macos"))]
fn publish_parent(path: &Path) -> Result<File, ConfigIssue> {
    open_checked(path, true, Access::PublishParent)
}

#[cfg(windows)]
fn open_checked(path: &Path, directory: bool, access: Access) -> Result<File, ConfigIssue> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
    };
    let file = File::options()
        .read(true)
        .write(matches!(access, Access::Exclusive))
        .share_mode(match access {
            Access::Read => FILE_SHARE_READ,
            Access::Exclusive => 0,
            Access::PublishParent => FILE_SHARE_READ | FILE_SHARE_WRITE,
        })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    let expected_type = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if is_link(&meta) || !expected_type {
        return Err(ConfigIssue::Unsafe);
    }
    if !directory {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: 文件句柄在调用期间保持有效，输出指针指向本地结构。
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            return Err(ConfigIssue::Unsafe);
        }
    }
    Ok(file)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_checked(_: &Path, _: bool, _: Access) -> Result<File, ConfigIssue> {
    Err(ConfigIssue::Unsafe)
}

#[cfg(target_os = "macos")]
fn open_checked(path: &Path, directory: bool, access: Access) -> Result<File, ConfigIssue> {
    Ok(mac::open(
        path,
        directory,
        matches!(access, Access::Exclusive),
    )?)
}

#[cfg(target_os = "macos")]
fn lock_root(path: &Path) -> Result<Vec<File>, ConfigIssue> {
    use std::os::unix::fs::MetadataExt;
    if !safe_root(path) {
        return Err(ConfigIssue::Unsafe);
    }
    let mut held = Vec::new();
    for part in path.components() {
        if let Component::Normal(name) = part {
            let file = match held.last() {
                Some(parent) => mac::directory_at(parent, name)?,
                None => guarded(&Path::new("/").join(name), true)?,
            };
            held.push(file);
        }
    }
    let target = held.last().ok_or(ConfigIssue::Unsafe)?.metadata()?;
    let home = dirs::home_dir().ok_or(ConfigIssue::Unsafe)?.metadata()?;
    if (target.dev(), target.ino()) == (home.dev(), home.ino()) {
        return Err(ConfigIssue::Unsafe);
    }
    Ok(held)
}

#[cfg(not(target_os = "macos"))]
fn lock_root(path: &Path) -> Result<Vec<File>, ConfigIssue> {
    if !safe_root(path) || !local_drive(path) {
        return Err(ConfigIssue::Unsafe);
    }
    let mut parent = PathBuf::new();
    let mut held = Vec::new();
    for component in path.components() {
        parent.push(component);
        if matches!(component, Component::Normal(_)) {
            held.push(guarded(&parent, true)?);
        }
    }
    #[cfg(windows)]
    {
        // 已固定各级目录。拒绝替代盘符或短名指向另一实际目录（尤其是用户主目录）。
        let resolved = path.canonicalize()?;
        let actual = resolved.to_str().ok_or(ConfigIssue::Unsafe)?;
        if normalized(Path::new(actual.strip_prefix(r"\\?\").unwrap_or(actual))) != normalized(path)
        {
            return Err(ConfigIssue::Unsafe);
        }
    }
    Ok(held)
}

fn exists(path: &Path) -> Result<bool, ConfigIssue> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_link(&meta) => Err(ConfigIssue::Unsafe),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn read_file(path: &Path, remaining: usize) -> Result<Vec<u8>, ConfigIssue> {
    let file = guarded(path, false)?;
    if file.metadata()?.len() > remaining as u64 {
        return Err(ConfigIssue::Limit);
    }
    let mut data = Vec::new();
    file.take(remaining as u64 + 1).read_to_end(&mut data)?;
    if data.len() > remaining {
        return Err(ConfigIssue::Limit);
    }
    Ok(data)
}

#[cfg(not(target_os = "macos"))]
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), ConfigIssue> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut file = options.write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn write_new_at(parent: &File, name: &std::ffi::OsStr, bytes: &[u8]) -> Result<(), ConfigIssue> {
    let mut file = mac::create_file_at(parent, name)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn same_bytes(file: &mut File, expected: &[u8]) -> Result<bool, ConfigIssue> {
    file.rewind()?;
    let mut actual = Zeroizing::new(Vec::new());
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut actual)?;
    Ok(actual.as_slice() == expected)
}

fn write_verify(file: &mut File, bytes: &[u8]) -> Result<(), ConfigIssue> {
    file.rewind()?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_all()?;
    if !same_bytes(file, bytes)? {
        return Err(ConfigIssue::Io);
    }
    Ok(())
}

fn replace_with_backup(
    path: &Path,
    original: &[u8],
    after: &[u8],
    backup: &Path,
    #[cfg(target_os = "macos")] parent: &File,
) -> Result<(), ConfigIssue> {
    if original.len().max(after.len()) > MAX_BYTES {
        return Err(ConfigIssue::Limit);
    }
    let mut target = exclusive(path)?;
    if !same_bytes(&mut target, original)? {
        return Err(ConfigIssue::Changed);
    }
    // 独占目标句柄，从最终比对到回读都不按路径重新打开；备份只新建，绝不覆盖。
    #[cfg(not(target_os = "macos"))]
    let mut copy = {
        let mut options = File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        options
            .create_new(true)
            .read(true)
            .write(true)
            .open(backup)?
    };
    #[cfg(target_os = "macos")]
    let mut copy = {
        if path.parent() != backup.parent() || path == backup {
            return Err(ConfigIssue::Unsafe);
        }
        mac::create_file_at(parent, backup.file_name().ok_or(ConfigIssue::Unsafe)?)?
    };
    write_verify(&mut copy, original)?;
    // flock is advisory. Reject external edits and parent/file replacement
    // during backup; write and verify through the already checked descriptor.
    #[cfg(target_os = "macos")]
    {
        if !mac::same(
            parent,
            &mac::open(path.parent().ok_or(ConfigIssue::Unsafe)?, true, false)?,
        )? || !mac::same(&target, &mac::open(path, false, false)?)?
            || !mac::same(&copy, &mac::open(backup, false, false)?)?
            || !same_bytes(&mut target, original)?
        {
            return Err(ConfigIssue::Changed);
        }
    }
    if write_verify(&mut target, after).is_err() {
        // I/O 中断时尝试通过同一句柄恢复；保留备份供人工核查。
        let _ = write_verify(&mut target, original);
        return Err(ConfigIssue::Incomplete);
    }
    #[cfg(target_os = "macos")]
    if !mac::same(&target, &mac::open(path, false, false)?)? {
        return Err(ConfigIssue::Incomplete);
    }
    Ok(())
}

// 默认 Claude 的配置文件与 .claude 同级。锁定已有 .claude 的完整祖先链，
// 而非放宽 lock_root 对用户主目录的限制。
fn lock_anchor(path: &Path) -> Result<PathBuf, ConfigIssue> {
    let dir = path.parent().ok_or(ConfigIssue::Unsafe)?;
    if path.file_name().is_some_and(|part| part == ".claude.json")
        && dirs::home_dir().is_some_and(|home| same_path(&home, dir))
    {
        return Ok(dir.join(".claude"));
    }
    Ok(dir.to_path_buf())
}

pub(crate) fn lock_cli_directory(path: &Path) -> Result<Vec<File>, ConfigIssue> {
    lock_root(path)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn lock_cli_publish_directory(path: &Path) -> Result<Vec<File>, ConfigIssue> {
    let mut held = lock_cli_directory(path)?;
    // 先获得不共享删除的发布句柄，再释放末级只读锁。父链始终固定。
    *held.last_mut().ok_or(ConfigIssue::Unsafe)? = publish_parent(path)?;
    Ok(held)
}

pub(crate) fn inspect_cli_config(path: &Path) -> Result<Option<Vec<u8>>, ConfigIssue> {
    let _parents = lock_root(&lock_anchor(path)?)?;
    // 托管 profile 包含合并后的两份供应商文档和 CLI 保存的状态，不是待编辑的 Hook 文件。
    let limit = if path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
        (s.starts_with("cli-manager-p-") || s.starts_with("fardock-p-"))
            && s.ends_with(".config.toml")
    }) {
        CODEX_PROFILE_LIMIT
    } else {
        MAX_BYTES
    };
    exists(path)?.then(|| read_file(path, limit)).transpose()
}

pub(crate) fn apply_cli_config(
    path: &Path,
    before: Option<&[u8]>,
    after: &[u8],
    backup: &Path,
) -> Result<(), ConfigIssue> {
    let anchor = lock_anchor(path)?;
    let _parents = lock_root(&anchor)?;
    #[cfg(target_os = "macos")]
    let parent = {
        let dir = path.parent().ok_or(ConfigIssue::Unsafe)?;
        let offset = if dir == anchor {
            0
        } else if anchor.parent() == Some(dir) {
            1
        } else {
            return Err(ConfigIssue::Unsafe);
        };
        _parents
            .iter()
            .rev()
            .nth(offset)
            .ok_or(ConfigIssue::Unsafe)?
    };
    if after.len() > MAX_BYTES {
        return Err(ConfigIssue::Limit);
    }
    if let Some(original) = before {
        replace_with_backup(
            path,
            original,
            after,
            backup,
            #[cfg(target_os = "macos")]
            parent,
        )
    } else {
        #[cfg(not(target_os = "macos"))]
        write_new(path, after)?;
        #[cfg(target_os = "macos")]
        write_new_at(parent, path.file_name().ok_or(ConfigIssue::Unsafe)?, after)?;
        if read_file(path, MAX_BYTES)? != after {
            return Err(ConfigIssue::Incomplete);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn local_paths_exclude_unc_devices_and_data_streams() {
        for path in [
            r"\\example.invalid\skills",
            r"\\?\C:\dir",
            r"C:\dir\file:stream",
            r"C:\a\..\b",
        ] {
            assert!(!local_path(Path::new(path)));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_local_path_allows_system_alias_but_not_user_links() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir_in("/tmp")?;
        let folder = tmp.path().join("项目: folder.");
        fs::create_dir(&folder)?;
        let file = folder.join("history.jsonl");
        fs::write(&file, b"{}")?;
        assert!(plain_path(&file).is_ok_and(|m| m.is_file()));
        let link = tmp.path().join("alias");
        std::os::unix::fs::symlink(&folder, &link)?;
        assert!(plain_path(&link.join("history.jsonl")).is_err());
        assert!(!local_path(&folder.join("../other")));
        Ok(())
    }
}
