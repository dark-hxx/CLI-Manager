//! 历史记录先写入可校验的本机备份；WSL 来源只通过发行版内操作归档与恢复。
use super::super::{
    Sources,
    reader::{self, Entry},
};
#[cfg(target_os = "macos")]
use crate::platform::recovery::{self as mac, Handle, create_directory, remove_empty};
use crate::{
    files::{allowed_name, is_link, text_buffer::identity},
    local_fs::local_path,
    model::{Tool, cli_home},
};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
#[cfg(not(target_os = "macos"))]
use std::fs::{File as Handle, create_dir as create_directory, remove_dir as remove_empty};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime},
};

const RESTORED: &str = "restored";
const RETENTION: Duration = Duration::from_secs(7 * 86400);
pub(super) const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const HISTORY_DIRS: [&str; 2] = [".cli-manager-history-backups", ".fardock-history-backups"];
const DATA: &str = "session.bak";
const MANIFEST: &str = "manifest.json";
const LIMIT: u64 = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Issue {
    Io,
    Unsafe,
    Changed,
    Conflict,
    Occupied,
    Invalid,
    #[cfg(target_os = "macos")]
    DifferentVolume,
}

impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<PathBuf>,
    nonce: String,
    pub tool: Tool,
    pub relative: PathBuf,
    pub size: u64,
    pub time: SystemTime,
    root_id: (u64, u64),
    id: (u64, u64),
    modified: SystemTime,
    digest: [u8; 20],
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Backup {
    pub root: PathBuf,
    pub dir: PathBuf,
    pub record: Record,
}

impl Backup {
    pub fn manifest(&self) -> PathBuf {
        self.dir.join(MANIFEST)
    }
}

#[derive(Default)]
pub(super) struct Listing {
    pub backups: Vec<Backup>,
    pub base: Option<PathBuf>,
    pub bytes: u64,
    pub protected: usize,
    restored: Vec<Backup>,
    pub partial: bool,
}

#[cfg(windows)]
fn pin(root: &Path, relative: &Path) -> Result<Vec<File>, Issue> {
    crate::files::pin_parents(root, relative).map_err(|_| Issue::Unsafe)
}
#[cfg(target_os = "macos")]
fn pin(root: &Path, relative: &Path) -> Result<Vec<File>, Issue> {
    Ok(vec![
        mac::directory(&root.join(relative)).map_err(|_| Issue::Unsafe)?,
    ])
}
#[cfg(not(any(windows, target_os = "macos")))]
fn pin(_: &Path, _: &Path) -> Result<Vec<File>, Issue> {
    Err(Issue::Unsafe)
}

fn lock_root(path: &Path) -> Result<Vec<File>, Issue> {
    if path.file_name().is_none() || !local_path(path) || !cli_home::readable(path) {
        return Err(Issue::Unsafe);
    }
    // 从盘符根开始锁定整条路径，包括来源的上层目录。
    let drive = path.ancestors().last().ok_or(Issue::Unsafe)?;
    pin(drive, path.strip_prefix(drive).map_err(|_| Issue::Unsafe)?)
}

fn checked_relative(tool: Tool, path: &Path) -> Result<&Path, Issue> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
        || path.components().count() > 5
        || !path
            .components()
            .all(|c| matches!(c,Component::Normal(n) if allowed_name(n)))
        || ["history.jsonl", "session_index.jsonl"]
            .iter()
            .any(|name| path.as_os_str().eq_ignore_ascii_case(name))
    {
        return Err(Issue::Unsafe);
    }
    let parent = path.parent().ok_or(Issue::Unsafe)?;
    let antigravity_layout = tool == Tool::Agy
        && path.components().count() == 5
        && path.starts_with("brain")
        && path
            .file_name()
            .is_some_and(|name| name == "transcript.jsonl")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "logs")
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == ".system_generated");
    for part in parent.iter() {
        let name = part.to_string_lossy();
        if name.starts_with('.') && !(antigravity_layout && name == ".system_generated")
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "node_modules" | "subagents" | "tool-results"
            )
        {
            return Err(Issue::Unsafe);
        }
    }
    if tool == Tool::Agy && !antigravity_layout {
        return Err(Issue::Unsafe);
    }
    Ok(parent)
}

#[cfg(target_os = "macos")]
fn exclusive(path: &Path, _: bool) -> Result<Handle, Issue> {
    Handle::open(path, false).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidData => Issue::Unsafe,
        _ => Issue::Occupied,
    })
}

#[cfg(not(target_os = "macos"))]
fn exclusive(path: &Path, for_rename: bool) -> Result<Handle, Issue> {
    let mut opts = File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT};
        opts.access_mode(0x8000_0000 | if for_rename { DELETE } else { 0 })
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(not(windows))]
    let _ = for_rename;
    let file = opts.open(path).map_err(|_| Issue::Occupied)?;
    let meta = file.metadata()?;
    if !meta.is_file() || is_link(&meta) || identity(&file)?.1 {
        return Err(Issue::Unsafe);
    }
    Ok(file)
}

#[cfg(windows)]
fn move_handle(file: &File, target: &Path) -> Result<(), Issue> {
    use std::{
        mem::{offset_of, size_of},
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    if !local_path(target) {
        return Err(Issue::Unsafe);
    }
    let name = target.as_os_str().encode_wide().collect::<Vec<_>>();
    let bytes = name.len() * size_of::<u16>();
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    // usize 保证结构体对齐；清零的 ReplaceIfExists 和 RootDirectory 表示拒绝覆盖、使用绝对路径。
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: 可变长 UTF-16 尾部在上面分配的连续缓冲区内，文件句柄和内存在调用期间有效。
    let ok = unsafe {
        (*info).FileNameLength = bytes as u32;
        let dst = info
            .cast::<u8>()
            .add(offset_of!(FILE_RENAME_INFO, FileName))
            .cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len());
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn move_handle(_: &File, _: &Path) -> Result<(), Issue> {
    Err(Issue::Unsafe)
}

fn check(file: &File, id: (u64, u64), modified: SystemTime, size: u64) -> Result<[u8; 20], Issue> {
    let meta = file.metadata()?;
    if meta.len() != size || meta.modified()? != modified || identity(file)? != (id, false) {
        return Err(Issue::Changed);
    }
    let mut hash = Sha1::new();
    let mut buf = [0u8; 65536];
    let mut reader = file.take(size.saturating_add(1));
    let mut bytes = 0;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        bytes += n as u64;
    }
    if bytes != size || file.metadata()?.modified()? != modified {
        return Err(Issue::Changed);
    }
    Ok(hash.finalize().into())
}

// 目录指纹也覆盖原始相对路径，能识别清单意外损坏或被放入另一条归档。
fn key(bytes: &[u8]) -> String {
    let hash = Sha1::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn base() -> Result<PathBuf, Issue> {
    let data = crate::model::data_dir().map_err(|_| Issue::Io)?;
    let _data = lock_root(&data)?;
    let path = data.join("backups");
    if let Err(e) = create_directory(&path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(Issue::Io);
    }
    lock_root(&path)?;
    Ok(path)
}

#[cfg(windows)]
fn dispose(file: &File, delete: bool) -> Result<(), Issue> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    // SAFETY: 已取得 DELETE 权限的独占句柄；操作始终作用于已核对的文件，不按路径重开。
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(Issue::Io);
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn dispose(file: &Handle, delete: bool) -> Result<(), Issue> {
    if !delete {
        return Err(Issue::Unsafe);
    }
    file.remove().map_err(Into::into)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn dispose(_: &File, _: bool) -> Result<(), Issue> {
    Err(Issue::Unsafe)
}

#[cfg(target_os = "macos")]
fn create(path: &Path) -> Result<Handle, Issue> {
    Handle::open(path, true).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            Issue::Conflict
        } else {
            Issue::Io
        }
    })
}

#[cfg(not(target_os = "macos"))]
fn create(path: &Path) -> Result<Handle, Issue> {
    let mut options = File::options();
    options.create_new(true).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::DELETE;
        options.access_mode(0xc0000000 | DELETE).share_mode(0);
    }
    options.open(path).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            Issue::Conflict
        } else {
            Issue::Io
        }
    })
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<Handle, Issue> {
    let mut file = create(path)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = dispose(&file, true);
        return Err(e.into());
    }
    Ok(file)
}

fn verify(file: &mut File, record: &Record) -> Result<(), Issue> {
    file.rewind()?;
    let meta = file.metadata()?;
    if meta.len() != record.size
        || check(file, identity(file)?.0, meta.modified()?, record.size)? != record.digest
    {
        return Err(Issue::Changed);
    }
    Ok(())
}

fn copy_checked(file: &mut File, record: &Record, target: &Path) -> Result<Handle, Issue> {
    file.rewind()?;
    let mut dest = create(target)?;
    let copied = (|| {
        let writer: &mut File = &mut dest;
        io::copy(&mut file.take(record.size.saturating_add(1)), writer)?;
        dest.set_times(fs::FileTimes::new().set_modified(record.modified))?;
        dest.sync_all()?;
        verify(&mut dest, record)
    })();
    if let Err(e) = copied {
        let _ = dispose(&dest, true);
        return Err(e);
    }
    Ok(dest)
}

struct Prepared {
    original: Handle,
    _dirs: Vec<File>,
    #[cfg(not(target_os = "macos"))]
    _copy: Handle,
    _manifest: Handle,
    #[cfg(target_os = "macos")]
    backup: Backup,
}

fn prepare(base: &Path, sources: &Sources, entry: &Entry) -> Result<Prepared, Issue> {
    let root = &entry.root;
    let antigravity = entry.adapter == Some(super::super::adapters::Kind::Antigravity);
    let source_matches = if antigravity {
        sources
            .extra
            .get(&super::super::adapters::Kind::Antigravity)
            .is_some_and(|source| source.enabled && source.path == *root)
    } else {
        sources.get(entry.tool) == Some(root)
    };
    if entry.adapter.is_some() && !antigravity
        || !reader::ARCHIVE_TOOLS.contains(&entry.tool)
        || !source_matches
        || checked_relative(
            entry.tool,
            entry.path().strip_prefix(root).map_err(|_| Issue::Unsafe)?,
        )
        .is_err()
    {
        return Err(Issue::Changed);
    }
    let mut dirs = lock_root(root)?;
    let root_id = identity(dirs.last().ok_or(Issue::Unsafe)?)?.0;
    let relative = entry.path().strip_prefix(root).map_err(|_| Issue::Unsafe)?;
    dirs.extend(pin(root, checked_relative(entry.tool, relative)?)?);
    let mut file = exclusive(entry.path(), true)?;
    if !entry.verify_relation(&mut file) {
        return Err(Issue::Changed);
    }
    let id = entry.file.file_id.ok_or(Issue::Changed)?;
    let size = entry.file.size;
    let modified = entry.file.modified;
    let record = Record {
        nonce: uuid::Uuid::new_v4().to_string(),
        source: Some(root.clone()),
        time: SystemTime::now(),
        tool: entry.tool,
        relative: relative.to_owned(),
        root_id,
        id,
        modified,
        size,
        digest: check(&file, id, modified, size)?,
    };
    let bytes = serde_json::to_vec_pretty(&record).map_err(|_| Issue::Invalid)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Issue::Invalid);
    }
    let name = key(&bytes);
    let dir = base.join(&name);
    create_directory(&dir)?;
    dirs.extend(pin(base, Path::new(&name))?);
    #[cfg(not(target_os = "macos"))]
    let copy = copy_checked(&mut file, &record, &dir.join(DATA))?;
    #[cfg(target_os = "macos")]
    if identity(dirs.last().ok_or(Issue::Unsafe)?)?.0.0 != id.0 {
        let _ = remove_empty(&dir);
        return Err(Issue::DifferentVolume);
    }
    let manifest = write_new(&dir.join(MANIFEST), &bytes).inspect_err(|_err| {
        #[cfg(not(target_os = "macos"))]
        let _ = dispose(&copy, true);
    })?;
    Ok(Prepared {
        original: file,
        _dirs: dirs,
        #[cfg(not(target_os = "macos"))]
        _copy: copy,
        _manifest: manifest,
        #[cfg(target_os = "macos")]
        backup: Backup {
            root: root.clone(),
            dir,
            record,
        },
    })
}

// 同一父链全部预检并保存清单后再提交，持有文件及父目录句柄到提交结束。
pub(super) fn archive(base: &Path, sources: &Sources, entries: &[Entry]) -> Result<(), Issue> {
    if entries
        .iter()
        .any(|entry| crate::wsl::unc(entry.path()).is_some())
    {
        if !entries
            .iter()
            .all(|entry| crate::wsl::unc(entry.path()).is_some())
        {
            return Err(Issue::Unsafe);
        }
        return archive_wsl(base, sources, entries);
    }
    let _base = lock_root(base)?;
    let mut pending: Vec<Prepared> = Vec::new();
    for entry in entries {
        match prepare(base, sources, entry) {
            Ok(item) => pending.push(item),
            Err(e) => {
                for prior in pending {
                    #[cfg(not(target_os = "macos"))]
                    let _ = dispose(&prior._copy, true);
                    let _ = dispose(&prior._manifest, true);
                    #[cfg(target_os = "macos")]
                    let _ = remove_empty(&prior.backup.dir);
                }
                return Err(e);
            }
        }
    }
    #[cfg(target_os = "macos")]
    commit_moves(&mut pending)?;
    #[cfg(not(target_os = "macos"))]
    for (i, item) in pending.iter().enumerate() {
        if let Err(e) = dispose(&item.original, true) {
            for prior in &pending[..i] {
                let _ = dispose(&prior.original, false);
            }
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(windows)]
struct WslPrepared {
    place: crate::wsl::Place,
    path: String,
    stamp: crate::wsl::FileFingerprint,
    backup: Backup,
    _copy: Handle,
    _manifest: Handle,
}

#[cfg(windows)]
fn prepare_wsl(base: &Path, sources: &Sources, entry: &Entry) -> Result<WslPrepared, Issue> {
    let root = &entry.root;
    let Some((distro, linux_root)) = crate::wsl::unc(root) else {
        return Err(Issue::Unsafe);
    };
    if entry.adapter.is_some()
        || !reader::ARCHIVE_TOOLS.contains(&entry.tool)
        || !wsl_source_matches(sources, entry.tool, root)
    {
        return Err(Issue::Changed);
    }
    let relative = entry.path().strip_prefix(root).map_err(|_| Issue::Unsafe)?;
    checked_relative(entry.tool, relative)?;
    let (path_distro, linux_path) = crate::wsl::unc(entry.path()).ok_or(Issue::Unsafe)?;
    if !path_distro.eq_ignore_ascii_case(&distro) {
        return Err(Issue::Unsafe);
    }
    let place = crate::wsl::Place::of(root).ok_or(Issue::Unsafe)?;
    let root_id = place
        .directory_identity(&linux_root)
        .map_err(|_| Issue::Changed)?;
    let stamp = place
        .fingerprint(&linux_path)
        .map_err(|_| Issue::Occupied)?
        .ok_or(Issue::Changed)?;
    if stamp.links != 1 || stamp.size != entry.file.size {
        return Err(Issue::Unsafe);
    }
    let mut file = entry.file.open().map_err(|_| Issue::Occupied)?;
    if !entry.file.verify(&file).is_ok() || !entry.verify_relation(&mut file) {
        return Err(Issue::Changed);
    }
    let meta = file.metadata()?;
    let modified = meta.modified()?;
    let digest = check(&file, identity(&file)?.0, modified, stamp.size)?;
    if digest != stamp.digest {
        return Err(Issue::Changed);
    }
    file.rewind()?;
    let record = Record {
        source: Some(root.clone()),
        nonce: uuid::Uuid::new_v4().to_string(),
        tool: entry.tool,
        relative: relative.to_owned(),
        root_id,
        id: (stamp.device, stamp.inode),
        modified,
        size: stamp.size,
        digest,
        time: SystemTime::now(),
    };
    let bytes = serde_json::to_vec_pretty(&record).map_err(|_| Issue::Invalid)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Issue::Invalid);
    }
    let dir = base.join(key(&bytes));
    create_directory(&dir)?;
    let copy = match copy_checked(&mut file, &record, &dir.join(DATA)) {
        Ok(copy) => copy,
        Err(error) => {
            let _ = remove_empty(&dir);
            return Err(error);
        }
    };
    if place
        .fingerprint(&linux_path)
        .map_err(|_| Issue::Occupied)?
        .as_ref()
        != Some(&stamp)
    {
        let _ = dispose(&copy, true);
        let _ = remove_empty(&dir);
        return Err(Issue::Changed);
    }
    let manifest = match write_new(&dir.join(MANIFEST), &bytes) {
        Ok(file) => file,
        Err(error) => {
            let _ = dispose(&copy, true);
            let _ = remove_empty(&dir);
            return Err(error);
        }
    };
    Ok(WslPrepared {
        place,
        path: linux_path,
        stamp,
        backup: Backup {
            root: root.clone(),
            dir,
            record,
        },
        _copy: copy,
        _manifest: manifest,
    })
}

#[cfg(windows)]
fn discard_wsl_backup(item: WslPrepared) {
    let _ = dispose(&item._copy, true);
    let _ = dispose(&item._manifest, true);
    let _ = remove_empty(&item.backup.dir);
}

#[cfg(windows)]
fn restore_wsl_backup(item: &WslPrepared) -> bool {
    // `_copy` is intentionally kept open with exclusive sharing until the whole
    // archive batch commits. Reuse that handle; opening the path again would fail
    // on Windows and make every multi-entry rollback lose its restore attempt.
    let mut data = match item._copy.try_clone() {
        Ok(file) => file,
        Err(_) => return false,
    };
    if verify(&mut data, &item.backup.record).is_err() {
        return false;
    }
    let modified = item
        .backup
        .record
        .modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|time| time.as_secs() as i64)
        .unwrap_or_default();
    if data.rewind().is_err() {
        return false;
    }
    item.place
        .create_file_from_reader(
            &item.path,
            data,
            item.backup.record.size,
            modified,
            &item.backup.record.digest,
        )
        .is_ok()
}

#[cfg(windows)]
fn archive_wsl(base: &Path, sources: &Sources, entries: &[Entry]) -> Result<(), Issue> {
    let _base = lock_root(base)?;
    let mut pending = Vec::with_capacity(entries.len());
    for entry in entries {
        match prepare_wsl(base, sources, entry) {
            Ok(item) => pending.push(item),
            Err(error) => {
                for item in pending {
                    discard_wsl_backup(item);
                }
                return Err(error);
            }
        }
    }
    for (index, item) in pending.iter().enumerate() {
        if item
            .place
            .remove_file_if_unchanged(&item.path, &item.stamp)
            .is_err()
        {
            let mut discard = vec![false; pending.len()];
            for prior in (0..index).rev() {
                discard[prior] = restore_wsl_backup(&pending[prior]);
            }
            // A failed WSL command can have removed the original before its
            // acknowledgement was lost. Discard only after positively confirming
            // the exact original inode and content are still present.
            for (position, item) in pending.iter().enumerate().skip(index) {
                discard[position] =
                    item.place.fingerprint(&item.path).ok().flatten().as_ref() == Some(&item.stamp);
            }
            let rollback_failed = discard[..index].iter().any(|safe| !safe);
            for (position, item) in pending.into_iter().enumerate() {
                if discard[position] {
                    discard_wsl_backup(item);
                } else {
                    // Keep the durable manifest and data if the source state is unknown.
                    drop(item);
                }
            }
            return Err(if rollback_failed {
                Issue::Io
            } else {
                Issue::Changed
            });
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn archive_wsl(_: &Path, _: &Sources, _: &[Entry]) -> Result<(), Issue> {
    Err(Issue::Unsafe)
}

#[cfg(target_os = "macos")]
fn commit_moves(pending: &mut [Prepared]) -> Result<(), Issue> {
    // Darwin's flock is advisory. Never unlink a source based on a pathname:
    // move its inode into the private backup directory, without replacing files.
    let mut moved = 0;
    let result = (|| {
        for item in pending.iter_mut() {
            let backup = &item.backup;
            item._manifest.verify()?;
            item._manifest.rewind()?;
            if parse_manifest(&item._manifest, &backup.dir)? != backup.record {
                return Err(Issue::Changed);
            }
            verify(&mut item.original, &backup.record)?;
            let destination = item._dirs.last().ok_or(Issue::Unsafe)?;
            item.original.move_to(&backup.dir.join(DATA), destination)?;
            moved += 1;
            verify(&mut item.original, &backup.record)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for item in pending[..moved].iter_mut().rev() {
            let target = item.backup.root.join(&item.backup.record.relative);
            if let Some((_, parents)) = item._dirs.split_last()
                && let Some(parent) = parents.last()
            {
                // A new file at the source wins. Keep the backup and manifest
                // recoverable if the group cannot be fully moved back.
                let _ = item.original.move_to(&target, parent);
            }
        }
        for item in pending.iter() {
            if fs::symlink_metadata(item.backup.dir.join(DATA))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                let _ = item._manifest.remove();
                let _ = remove_empty(&item.backup.dir);
            }
        }
    }
    result
}

fn read_manifest(dir: &Path) -> Result<Record, Issue> {
    let file = exclusive(&dir.join(MANIFEST), false)?;
    parse_manifest(&file, dir)
}

fn parse_manifest(reader: &File, dir: &Path) -> Result<Record, Issue> {
    let mut bytes = Vec::new();
    reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT || dir.file_name().and_then(|s| s.to_str()) != Some(&key(&bytes))
    {
        return Err(Issue::Invalid);
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| Issue::Invalid)?;
    checked_relative(record.tool, &record.relative)?;
    Ok(record)
}

fn source_original_matches(sources: &Sources, item: &Backup) -> bool {
    let Ok(_source) = pin_source(sources, item) else {
        return false;
    };
    let target = item.root.join(&item.record.relative);
    let Some((_, linux_path)) = crate::wsl::unc(&target) else {
        return fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_file() && !is_link(&meta));
    };
    let Some(place) = crate::wsl::Place::of(&target) else {
        return false;
    };
    place.fingerprint(&linux_path).is_ok_and(|stamp| {
        stamp.is_some_and(|stamp| {
            // Restoring a WSL backup creates a new inode. Content, size and the
            // single-link check—not the pre-archive inode—identify that copy.
            stamp.links == 1
                && stamp.size == item.record.size
                && stamp.digest == item.record.digest
                && item
                    .record
                    .modified
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .is_ok_and(|time| time.as_secs().abs_diff(stamp.modified_seconds as u64) <= 1)
        })
    })
}

fn scan(
    base: &Path,
    sources: &Sources,
    legacy: Option<(&Path, Tool)>,
    listing: &mut Listing,
) -> Result<(), Issue> {
    let _base = lock_root(base)?;
    for (n, entry) in fs::read_dir(base)?.enumerate() {
        if n >= 20000 {
            listing.partial = true;
            break;
        }
        let entry = entry?;
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let dir = entry.path();
        let Ok(_backup) = pin(base, Path::new(&name)) else {
            listing.partial = true;
            listing.protected += 1;
            continue;
        };
        let size = match fs::symlink_metadata(dir.join(DATA)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(meta) if meta.is_file() && !is_link(&meta) => meta.len(),
            _ => {
                listing.partial = true;
                listing.protected += 1;
                continue;
            }
        };
        let Ok(record) = read_manifest(&dir) else {
            listing.bytes = listing.bytes.saturating_add(size);
            listing.partial = true;
            listing.protected += 1;
            continue;
        };
        let root = match (legacy, &record.source) {
            (Some((root, tool)), None) if tool == record.tool => root.to_owned(),
            (None, Some(root))
                if local_path(root) && reader::ARCHIVE_TOOLS.contains(&record.tool) =>
            {
                root.clone()
            }
            (None, Some(root))
                if crate::wsl::unc(root).is_some()
                    && wsl_source_matches(sources, record.tool, root) =>
            {
                root.clone()
            }
            _ => continue,
        };
        let item = Backup { root, dir, record };
        listing.bytes = listing.bytes.saturating_add(size);
        if size != item.record.size {
            listing.partial = true;
            listing.protected += 1;
            continue;
        }
        // 恢复后原件又被移走时，这份副本重新进入可恢复列表。
        if legacy.is_none() && marker(&item).is_ok() && source_original_matches(sources, &item) {
            listing.restored.push(item);
        } else {
            listing.protected += 1;
            listing.backups.push(item);
        }
    }
    Ok(())
}

pub(super) fn list(base: Option<&Path>, sources: &Sources) -> Listing {
    let mut listing = Listing {
        base: base.map(Path::to_owned),
        ..Default::default()
    };
    if base.is_none_or(|path| scan(path, sources, None, &mut listing).is_err()) {
        listing.partial = true;
    }
    let mut scan_legacy = |root: &Path, tool| {
        if lock_root(root).is_err() {
            listing.partial = true;
            return;
        }
        for name in HISTORY_DIRS {
            let path = root.join(name);
            if path.try_exists().unwrap_or(true)
                && scan(&path, sources, Some((root, tool)), &mut listing).is_err()
            {
                listing.partial = true;
            }
        }
    };
    for tool in reader::TOOLS {
        if let Some(root) = sources.get(tool) {
            scan_legacy(root, tool);
        }
    }
    if let Some(source) = sources
        .extra
        .get(&super::super::adapters::Kind::Antigravity)
        && source.enabled
    {
        scan_legacy(&source.path, Tool::Agy);
    }
    listing
        .backups
        .sort_by_key(|item| std::cmp::Reverse(item.record.time));
    listing
}

fn marker(item: &Backup) -> Result<Handle, Issue> {
    let file = exclusive(&item.dir.join(RESTORED), true)?;
    let mut nonce = String::new();
    let reader: &File = &file;
    reader.take(80).read_to_string(&mut nonce)?;
    if nonce != item.record.nonce {
        return Err(Issue::Invalid);
    }
    Ok(file)
}

fn pin_item(base: &Path, item: &Backup) -> Result<Vec<File>, Issue> {
    let root = if let Some(path) = &item.record.source {
        if *path != item.root {
            return Err(Issue::Changed);
        }
        base.to_owned()
    } else {
        HISTORY_DIRS
            .into_iter()
            .map(|dir| item.root.join(dir))
            .find(|path| item.dir.parent() == Some(path.as_path()))
            .ok_or(Issue::Unsafe)?
    };
    if item.dir.parent() != Some(root.as_path()) {
        return Err(Issue::Unsafe);
    }
    let pins = lock_root(&item.dir)?;
    if read_manifest(&item.dir)? != item.record {
        return Err(Issue::Changed);
    }
    Ok(pins)
}

fn wsl_source_matches(sources: &Sources, tool: Tool, root: &Path) -> bool {
    reader::ARCHIVE_TOOLS.contains(&tool)
        && crate::wsl::unc(root).is_some()
        && sources
            .roots(tool)
            .iter()
            .any(|candidate| reader::same_directory(&candidate.path, root))
}

fn pin_source(sources: &Sources, item: &Backup) -> Result<Vec<File>, Issue> {
    let record = &item.record;
    if let Some((_, linux_root)) = crate::wsl::unc(&item.root) {
        if record.tool == Tool::Agy || !wsl_source_matches(sources, record.tool, &item.root) {
            return Err(Issue::Changed);
        }
        checked_relative(record.tool, &record.relative)?;
        let place = crate::wsl::Place::of(&item.root).ok_or(Issue::Unsafe)?;
        if place
            .directory_identity(&linux_root)
            .map_err(|_| Issue::Changed)?
            != record.root_id
        {
            return Err(Issue::Changed);
        }
        return Ok(Vec::new());
    }
    let source_matches = if record.tool == Tool::Agy {
        sources
            .extra
            .get(&super::super::adapters::Kind::Antigravity)
            .is_some_and(|source| source.enabled && source.path == item.root)
    } else {
        reader::TOOLS.contains(&record.tool) && sources.get(record.tool) == Some(&item.root)
    };
    if !source_matches {
        return Err(Issue::Changed);
    }
    let mut dirs = lock_root(&item.root)?;
    if identity(dirs.last().ok_or(Issue::Unsafe)?)?.0 != record.root_id {
        return Err(Issue::Changed);
    }
    dirs.extend(pin(
        &item.root,
        checked_relative(record.tool, &record.relative)?,
    )?);
    Ok(dirs)
}

pub(super) fn export(base: &Path, item: &Backup, destination: &Path) -> Result<(), Issue> {
    let _pins = pin_item(base, item)?;
    if !local_path(destination)
        || !destination
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        || !destination.file_name().is_some_and(allowed_name)
    {
        return Err(Issue::Unsafe);
    }
    let _target = lock_root(destination.parent().ok_or(Issue::Unsafe)?)?;
    let bytes = serde_json::to_vec_pretty(&item.record).map_err(|_| Issue::Invalid)?;
    write_new(destination, &bytes)?;
    Ok(())
}

fn reclaim(base: &Path, sources: &Sources, item: &Backup) -> Result<(), Issue> {
    if crate::wsl::unc(&item.root).is_some() {
        let _pins = pin_item(base, item)?;
        let _source = pin_source(sources, item)?;
        if !source_original_matches(sources, item) {
            return Err(Issue::Changed);
        }
        let restored = marker(item)?;
        let mut copy = exclusive(&item.dir.join(DATA), true)?;
        verify(&mut copy, &item.record)?;
        let mut manifest = exclusive(&item.manifest(), true)?;
        let mut bytes = Vec::new();
        let reader: &mut File = &mut manifest;
        reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if item.dir.file_name().and_then(|f| f.to_str()) != Some(&key(&bytes)) {
            return Err(Issue::Changed);
        }
        dispose(&copy, true)?;
        dispose(&restored, true)?;
        dispose(&manifest, true)?;
        return Ok(());
    }
    let _source = pin_source(sources, item)?;
    let _pins = pin_item(base, item)?;
    let restored = marker(item)?;
    let mut original = exclusive(&item.root.join(&item.record.relative), false)?;
    verify(&mut original, &item.record)?;
    let mut copy = exclusive(&item.dir.join(DATA), true)?;
    verify(&mut copy, &item.record)?;
    let mut manifest = exclusive(&item.manifest(), true)?;
    let mut bytes = Vec::new();
    let reader: &mut File = &mut manifest;
    reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if item.dir.file_name().and_then(|f| f.to_str()) != Some(&key(&bytes)) {
        return Err(Issue::Changed);
    }
    #[cfg(target_os = "macos")]
    {
        original.verify()?;
        verify(&mut original, &item.record)?;
    }
    dispose(&copy, true)?;
    dispose(&restored, true)?;
    dispose(&manifest, true)?;
    Ok(())
}

// 永不自动删除未还原的最后一份会话数据；旧版归档、损坏或无法验证的目录也不处理。
pub(super) fn cleanup(base: &Path, sources: &Sources, now: SystemTime) -> Result<usize, Issue> {
    let _base = lock_root(base)?;
    let mut listing = list(Some(base), sources);
    listing.restored.sort_by_key(|item| item.record.time);
    let mut removed = 0;
    for item in listing.restored {
        if listing.bytes <= MAX_BYTES
            && now
                .duration_since(item.record.time)
                .is_ok_and(|age| age <= RETENTION)
        {
            continue;
        }
        if reclaim(base, sources, &item).is_ok() {
            let _ = remove_empty(&item.dir);
            listing.bytes = listing.bytes.saturating_sub(item.record.size);
            removed += 1;
        }
    }
    Ok(removed)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Check,
    Restore,
}

pub(super) fn restore(
    base: &Path,
    sources: &Sources,
    item: &Backup,
    action: Action,
) -> Result<(), Issue> {
    let record = &item.record;
    let _pins = pin_item(base, item)?;
    let _source = pin_source(sources, item)?;
    let target = item.root.join(&record.relative);
    if let Some((_, linux_path)) = crate::wsl::unc(&target) {
        let place = crate::wsl::Place::of(&target).ok_or(Issue::Unsafe)?;
        if place.path_exists(&linux_path).map_err(|_| Issue::Io)? {
            return Err(Issue::Conflict);
        }
        let mut file = exclusive(&item.dir.join(DATA), record.source.is_none())?;
        verify(&mut file, record)?;
        if action == Action::Restore {
            if record.size > MAX_BYTES {
                return Err(Issue::Invalid);
            }
            file.rewind()?;
            let reader = file.try_clone()?;
            let modified = record
                .modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|time| time.as_secs() as i64)
                .unwrap_or_default();
            place
                .create_file_from_reader(&linux_path, reader, record.size, modified, &record.digest)
                .map_err(|error| {
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        Issue::Conflict
                    } else {
                        Issue::Io
                    }
                })?;
            let _ = write_new(&item.dir.join(RESTORED), record.nonce.as_bytes());
        }
        return Ok(());
    }
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(Issue::Conflict),
    }
    let mut file = exclusive(&item.dir.join(DATA), record.source.is_none())?;
    if record.source.is_none() {
        if check(&file, record.id, record.modified, record.size)? != record.digest {
            return Err(Issue::Changed);
        }
        if action == Action::Restore {
            #[cfg(target_os = "macos")]
            file.move_to(&target, _source.last().ok_or(Issue::Unsafe)?)?;
            #[cfg(not(target_os = "macos"))]
            move_handle(&file, &target)?;
        }
        return Ok(());
    }
    verify(&mut file, record)?;
    if action == Action::Restore {
        let temp =
            target.with_file_name(format!(".cli-manager-restore-{}.tmp", uuid::Uuid::new_v4()));
        let staged = copy_checked(&mut file, record, &temp)?;
        #[cfg(target_os = "macos")]
        {
            let mut staged = staged;
            let result = staged.move_to(&target, _source.last().ok_or(Issue::Unsafe)?);
            if let Err(err) = result {
                let _ = staged.remove();
                return Err(if err.kind() == io::ErrorKind::AlreadyExists {
                    Issue::Conflict
                } else {
                    Issue::Io
                });
            }
        }
        #[cfg(not(target_os = "macos"))]
        move_handle(&staged, &target).inspect_err(|_| {
            let _ = dispose(&staged, true);
        })?;
        // 标记失败时保守地继续保护备份，不误报已恢复的原件丢失。
        let _ = write_new(&item.dir.join(RESTORED), record.nonce.as_bytes());
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn advisory_locks_do_not_allow_a_swapped_child_to_delete_its_group() -> Result<(), Issue> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let repository = tempfile::tempdir_in("/tmp")?;
    let base = repository.path();
    let (sources, entries) = super::tests::synthetic(tmp.path(), &["a.jsonl", "b.jsonl"]);
    let mut group = entries
        .iter()
        .map(|e| prepare(base, &sources, e))
        .collect::<Result<Vec<_>, _>>()?;
    let before = fs::read(entries[0].path())?;
    let moved = tmp.path().join("moved.jsonl");
    fs::rename(entries[1].path(), &moved)?;
    fs::write(entries[1].path(), b"new")?;
    assert!(commit_moves(&mut group).is_err());
    drop(group);
    assert_eq!(fs::read(entries[0].path())?, before);
    assert_eq!(fs::read(entries[1].path())?, b"new");
    assert_eq!(fs::read(&moved)?, before);
    assert!(list(Some(base), &sources).backups.is_empty());
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn legacy_backup_without_source_is_listed_and_restored_in_place() -> Result<(), Issue> {
    for name in HISTORY_DIRS {
        restore_legacy_directory(name)?;
    }
    Ok(())
}

#[cfg(all(test, windows))]
fn restore_legacy_directory(name: &str) -> Result<(), Issue> {
    let temp = tempfile::tempdir()?;
    let repository = tempfile::tempdir()?;
    let root = temp.path();
    let mut sources = Sources::default();
    sources.set(Tool::Codex, Some(root.to_owned()));
    let relative = PathBuf::from("legacy.jsonl");
    let target = root.join(&relative);
    fs::write(&target, "legacy content")?;
    let file = exclusive(&target, true)?;
    let meta = file.metadata()?;
    let id = identity(&file)?.0;
    let record = Record {
        source: None,
        nonce: uuid::Uuid::new_v4().to_string(),
        tool: Tool::Codex,
        relative,
        size: meta.len(),
        time: SystemTime::now(),
        root_id: identity(lock_root(root)?.last().ok_or(Issue::Unsafe)?)?.0,
        id,
        modified: meta.modified()?,
        digest: check(&file, id, meta.modified()?, meta.len())?,
    };
    let bytes = serde_json::to_vec_pretty(&record).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("\"source\""));
    let dir = root.join(name).join(key(&bytes));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(MANIFEST), bytes)?;
    move_handle(&file, &dir.join(DATA))?;
    drop(file);
    let listing = list(Some(repository.path()), &sources);
    assert_eq!(listing.backups.len(), 1);
    restore(
        repository.path(),
        &sources,
        &listing.backups[0],
        Action::Restore,
    )?;
    assert_eq!(fs::read_to_string(target)?, "legacy content");
    assert!(!dir.join(DATA).exists());
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn even_a_racing_destination_cannot_be_replaced() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let from = tmp.path().join(DATA);
    let to = tmp.path().join("session.jsonl");
    fs::write(&from, "archived")?;
    let file = exclusive(&from, true).unwrap();
    fs::write(&to, "new")?;
    assert!(move_handle(&file, &to).is_err());
    drop(file);
    assert_eq!(fs::read_to_string(from)?, "archived");
    assert_eq!(fs::read_to_string(to)?, "new");
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn manifest_target_must_be_a_regular_indexed_session_path() {
    assert!(
        checked_relative(
            Tool::Agy,
            Path::new("brain/123/.system_generated/logs/transcript.jsonl")
        )
        .is_ok()
    );
    assert_eq!(
        checked_relative(
            Tool::Codex,
            Path::new("brain/123/.system_generated/logs/transcript.jsonl")
        ),
        Err(Issue::Unsafe)
    );
    for path in [
        "brain/123/other/logs/transcript.jsonl",
        "brain/123/.system_generated/private/transcript.jsonl",
        "brain/123/.system_generated/logs/other.jsonl",
        r"..\parent.jsonl",
        r"F:\other.jsonl",
        r"\\unc\share\session.jsonl",
        r"abc:stream.jsonl",
        r"subagents\abc.jsonl",
        r".git\config.jsonl",
        r".cli-manager-history-backups\abc.jsonl",
        "SESSION_INDEX.jsonl",
        "history.jsonl",
        "manifest.json",
    ] {
        assert_eq!(
            checked_relative(
                if path.starts_with("brain/") {
                    Tool::Agy
                } else {
                    Tool::Codex
                },
                Path::new(path)
            ),
            Err(Issue::Unsafe),
            "{path}"
        );
    }
}

#[cfg(all(test, windows))]
mod wsl_rollback_tests {
    use super::*;

    struct Temp {
        place: crate::wsl::Place,
        path: String,
    }

    impl Temp {
        fn create(distro: &str) -> Option<Self> {
            let place = crate::wsl::Place {
                distro: Some(distro.to_owned()),
                dir: "/tmp".into(),
            };
            let output = place
                .run(
                    &["/usr/bin/mktemp", "-d", "/tmp/fardock-rollback-test.XXXXXX"],
                    b"",
                    512,
                )
                .ok()?;
            if output.code != Some(0) {
                return None;
            }
            let path = String::from_utf8(output.bytes).ok()?.trim().to_owned();
            (path.starts_with("/tmp/fardock-rollback-test.") && !path.contains(char::is_control))
                .then_some(Self { place, path })
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = self
                .place
                .run(&["/usr/bin/rm", "-rf", "--", &self.path], b"", 64);
        }
    }

    #[test]
    #[ignore = "requires a registered Linux WSL distribution; run manually on Windows"]
    fn rollback_reads_the_already_open_exclusive_backup_handle() -> Result<(), Issue> {
        let distro = crate::settings::native::wsl::list()
            .into_iter()
            .find(|name| !name.to_ascii_lowercase().starts_with("docker"))
            .ok_or(Issue::Io)?;
        let temp = Temp::create(&distro).ok_or(Issue::Io)?;
        let path = format!("{}/session.jsonl", temp.path);
        let bytes = b"rollback fixture\n";
        temp.place.replace(&path, None, bytes)?;
        let stamp = temp.place.fingerprint(&path)?.ok_or(Issue::Changed)?;
        temp.place.remove_file_if_unchanged(&path, &stamp)?;

        let local = tempfile::tempdir()?;
        let mut copy = write_new(&local.path().join(DATA), bytes)?;
        let metadata = copy.metadata()?;
        let id = identity(&copy)?.0;
        let modified = metadata.modified()?;
        copy.rewind()?;
        let digest = check(&copy, id, modified, metadata.len())?;
        let record = Record {
            source: Some(crate::wsl::to_unc(&distro, &temp.path).ok_or(Issue::Unsafe)?),
            nonce: uuid::Uuid::new_v4().to_string(),
            tool: Tool::Codex,
            relative: PathBuf::from("session.jsonl"),
            size: metadata.len(),
            time: SystemTime::now(),
            root_id: temp.place.directory_identity(&temp.path)?,
            id,
            modified,
            digest,
        };
        let manifest = write_new(&local.path().join(MANIFEST), b"fixture manifest")?;
        let item = WslPrepared {
            place: temp.place.clone(),
            path,
            stamp,
            backup: Backup {
                root: crate::wsl::to_unc(&distro, &temp.path).ok_or(Issue::Unsafe)?,
                dir: local.path().to_owned(),
                record,
            },
            _copy: copy,
            _manifest: manifest,
        };

        assert!(restore_wsl_backup(&item));
        assert_eq!(
            temp.place.read(&item.path, 1024)?.as_deref(),
            Some(bytes.as_slice())
        );
        Ok(())
    }
}
