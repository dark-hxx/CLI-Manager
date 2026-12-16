//! 每条归档与原件同卷。先落盘清单，再按已核验的独占句柄改名；还原只允许反向改名，不覆盖。
use super::super::{
    Sources,
    reader::{self, Entry},
};
use crate::{
    extensions::local_path,
    files::{allowed_name, is_link, text_buffer::identity},
    model::{Tool, cli_home},
};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

const DIRECTORY: &str = ".fardock-history-backups";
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
}

impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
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
    pub partial: bool,
}

#[cfg(windows)]
fn pin(root: &Path, relative: &Path) -> Result<Vec<File>, Issue> {
    crate::files::pin_parents(root, relative).map_err(|_| Issue::Unsafe)
}
#[cfg(not(windows))]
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

fn checked_relative(path: &Path) -> Result<&Path, Issue> {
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
    for part in parent.iter() {
        let name = part.to_string_lossy();
        if name.starts_with('.')
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "node_modules" | "subagents" | "tool-results"
            )
        {
            return Err(Issue::Unsafe);
        }
    }
    Ok(parent)
}

fn exclusive(path: &Path, for_rename: bool) -> Result<File, Issue> {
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

#[cfg(not(windows))]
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
    let mut reader = file;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().into())
}

// 目录指纹也覆盖原始相对路径，能识别清单意外损坏或被放入另一条归档。
fn key(bytes: &[u8]) -> String {
    let hash = Sha1::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn archive(sources: &Sources, entry: &Entry) -> Result<(), Issue> {
    let root = &entry.root;
    if !reader::TOOLS.contains(&entry.tool) || sources.get(entry.tool) != Some(root) {
        return Err(Issue::Changed);
    }
    let dirs = lock_root(root)?;
    let relative = entry.path().strip_prefix(root).map_err(|_| Issue::Unsafe)?;
    let _parents = pin(root, checked_relative(relative)?)?;
    let file = exclusive(entry.path(), true)?;
    let id = entry.file.file_id.ok_or(Issue::Changed)?;
    let modified = entry.file.modified;
    let size = entry.file.size;
    let record = Record {
        nonce: uuid::Uuid::new_v4().to_string(),
        time: SystemTime::now(),
        tool: entry.tool,
        relative: relative.to_owned(),
        root_id: identity(dirs.last().ok_or(Issue::Unsafe)?)?.0,
        id,
        modified,
        size,
        digest: check(&file, id, modified, size)?,
    };
    let bytes = serde_json::to_vec_pretty(&record).map_err(|_| Issue::Invalid)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Issue::Invalid);
    }
    let base = root.join(DIRECTORY);
    if let Err(e) = fs::create_dir(&base)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(Issue::Io);
    }
    let _base = pin(root, Path::new(DIRECTORY))?;
    let name = key(&bytes);
    let dir = base.join(&name);
    fs::create_dir(&dir)?;
    let _backup = pin(&base, Path::new(&name))?;
    let mut options = File::options();
    options.create_new(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut manifest = options.open(dir.join(MANIFEST))?;
    manifest.write_all(&bytes)?;
    manifest.sync_all()?;
    move_handle(&file, &dir.join(DATA))
}

fn read_manifest(dir: &Path) -> Result<Record, Issue> {
    let file = exclusive(&dir.join(MANIFEST), false)?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT || dir.file_name().and_then(|s| s.to_str()) != Some(&key(&bytes))
    {
        return Err(Issue::Invalid);
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| Issue::Invalid)?;
    checked_relative(&record.relative)?;
    Ok(record)
}

fn scan(root: &Path, tool: Tool, listing: &mut Listing) -> Result<(), Issue> {
    let dirs = lock_root(root)?;
    let root_id = identity(dirs.last().ok_or(Issue::Unsafe)?)?.0;
    let base = root.join(DIRECTORY);
    match fs::symlink_metadata(&base) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
        _ => return Err(Issue::Unsafe),
    }
    let _base = pin(root, Path::new(DIRECTORY))?;
    for (n, entry) in fs::read_dir(&base)?.enumerate() {
        if n >= 20_000 {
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
        let Ok(_backup) = pin(&base, Path::new(&name)) else {
            listing.partial = true;
            continue;
        };
        match fs::symlink_metadata(dir.join(DATA)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(meta) if meta.is_file() && !is_link(&meta) => {}
            _ => {
                listing.partial = true;
                continue;
            }
        }
        match read_manifest(&dir) {
            Ok(record) if record.tool != tool => continue,
            Ok(record) if record.root_id == root_id => listing.backups.push(Backup {
                root: root.to_owned(),
                dir,
                record,
            }),
            _ => listing.partial = true,
        }
    }
    Ok(())
}

pub(super) fn list(sources: &Sources) -> Listing {
    let mut listing = Listing::default();
    for tool in reader::TOOLS {
        if let Some(root) = sources.get(tool)
            && scan(root, tool, &mut listing).is_err()
        {
            listing.partial = true;
        }
    }
    listing
        .backups
        .sort_by_key(|b| std::cmp::Reverse(b.record.time));
    listing
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Check,
    Restore,
}

pub(super) fn restore(sources: &Sources, item: &Backup, action: Action) -> Result<(), Issue> {
    let root = &item.root;
    let record = &item.record;
    if !reader::TOOLS.contains(&record.tool) || sources.get(record.tool) != Some(root) {
        return Err(Issue::Changed);
    }
    let dirs = lock_root(root)?;
    let base = root.join(DIRECTORY);
    if item.dir.parent() != Some(base.as_path())
        || identity(dirs.last().ok_or(Issue::Unsafe)?)?.0 != record.root_id
    {
        return Err(Issue::Unsafe);
    }
    let _backup = pin(
        root,
        item.dir.strip_prefix(root).map_err(|_| Issue::Unsafe)?,
    )?;
    if read_manifest(&item.dir)? != *record {
        return Err(Issue::Changed);
    }
    let _parents = pin(root, checked_relative(&record.relative)?)?;
    let target = root.join(&record.relative);
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(Issue::Conflict),
    }
    let file = exclusive(&item.dir.join(DATA), true)?;
    if check(&file, record.id, record.modified, record.size)? != record.digest {
        return Err(Issue::Changed);
    }
    if action == Action::Restore {
        move_handle(&file, &target)?;
    }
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
    for path in [
        r"..\parent.jsonl",
        r"F:\other.jsonl",
        r"\\unc\share\session.jsonl",
        r"abc:stream.jsonl",
        r"subagents\abc.jsonl",
        r".git\config.jsonl",
        r".fardock-history-backups\abc.jsonl",
        "SESSION_INDEX.jsonl",
        "history.jsonl",
        "manifest.json",
    ] {
        assert_eq!(
            checked_relative(Path::new(path)),
            Err(Issue::Unsafe),
            "{path}"
        );
    }
}
