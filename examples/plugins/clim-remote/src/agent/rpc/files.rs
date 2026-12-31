//! `files.*`：浏览和编辑共享项目里的文件。
//!
//! 路径一律相对项目根、用 `/` 分隔，逐级检查：不进 `.git`，不经过链接，最终位置必须仍在项目内。
//! 文件内容按原始字节往返，编码由主控端识别；`revision` 是内容摘要，写入时不一致就拒绝。
#[cfg(test)]
mod tests;
mod trash;
mod write;

use super::{Access, Caller, Reply};
use crate::agent::AgentState;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_CHILDREN: usize = 2_000;
const MAX_INDEX: usize = 10_000;
/// 图片预览的上限；文本上限更低，由主控端用 `limit` 指定。
const MAX_READ: u64 = 5 * 1024 * 1024;
const MAX_WRITE: usize = 1024 * 1024;
const MAX_PATHS: usize = 1_000;

/// 文件操作自身的失败，随结果返回；权限、断线等仍用 `RpcError`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Missing,
    Unavailable,
    Outside,
    Unsupported,
    Large,
    TooMany,
    InvalidName,
    Conflict,
    Changed,
    WriteFailed,
    #[cfg(not(windows))]
    NoTrash,
    Cancelled,
}

impl Fault {
    fn code(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
            Self::Outside => "outside",
            Self::Unsupported => "unsupported",
            Self::Large => "large",
            Self::TooMany => "too_many",
            Self::InvalidName => "invalid_name",
            Self::Conflict => "conflict",
            Self::Changed => "changed",
            Self::WriteFailed => "write_failed",
            #[cfg(not(windows))]
            Self::NoTrash => "no_trash",
            Self::Cancelled => "cancelled",
        }
    }
}

impl From<io::Error> for Fault {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Missing,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Deserialize)]
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
struct ReadArgs {
    path: String,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize)]
struct PathsArgs {
    paths: Vec<String>,
}

pub(super) fn access(method: &str) -> Option<Access> {
    match method {
        "files.list" | "files.index" | "files.read" | "files.stat" => Some(Access::View),
        "files.write" | "files.create" | "files.rename" | "files.trash" => Some(Access::Control),
        _ => None,
    }
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    params: Value,
    body: Vec<u8>,
) -> Result<Reply, RpcError> {
    let root = state.project_root(&params)?;
    let open = || Root::open(&root);
    let outcome = match method {
        "files.list" => {
            let ask: PathArgs = args(params)?;
            open().and_then(|root| {
                let (entries, limited) = root.list(&ask.path)?;
                let entries: Vec<_> = entries
                    .iter()
                    .map(|e| json!({ "name": e.name, "folder": e.folder }))
                    .collect();
                Ok(json!({ "entries": entries, "limited": limited }).into())
            })
        }
        "files.index" => open().and_then(|root| root.index(caller)),
        "files.read" => {
            let ask: ReadArgs = args(params)?;
            open().and_then(|root| {
                let limit = ask.limit.unwrap_or(MAX_READ).min(MAX_READ);
                let body = read_file(&root.resolve(&ask.path)?, limit)?.0;
                Ok(Reply {
                    result: json!({ "revision": revision(&body) }),
                    body,
                })
            })
        }
        "files.stat" => {
            let ask: PathsArgs = args(params)?;
            open().and_then(|root| root.stat(&ask.paths, caller))
        }
        "files.write" => {
            let ask = args(params)?;
            open().and_then(|root| write::save(&root, &ask, &body))
        }
        "files.create" => {
            let ask = args(params)?;
            open().and_then(|root| write::create(&root, &ask))
        }
        "files.rename" => {
            let ask = args(params)?;
            open().and_then(|root| write::rename(&root, &ask))
        }
        "files.trash" => {
            let ask: PathsArgs = args(params)?;
            open().and_then(|root| trash::send(&root, &ask.paths))
        }
        _ => unreachable!("{method} has no access rule"),
    };
    match outcome {
        Ok(reply) => Ok(reply),
        Err(Fault::Cancelled) => Err(RpcError::new(ErrorCode::Cancelled, "cancelled")),
        Err(fault) => Ok(json!({ "fault": fault.code() }).into()),
    }
}

fn args<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params)
        .map_err(|err| RpcError::new(ErrorCode::Internal, format!("invalid parameters: {err}")))
}

struct Entry {
    name: String,
    folder: bool,
}

/// 已核对的共享项目目录。
struct Root {
    dir: PathBuf,
}

impl Root {
    fn open(root: &Path) -> Result<Self, Fault> {
        if is_link(&root.symlink_metadata()?) {
            return Err(Fault::Outside);
        }
        Ok(Self {
            dir: root.canonicalize()?,
        })
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf, Fault> {
        let mut path = self.dir.clone();
        for name in rel.split('/').filter(|_| !rel.is_empty()) {
            if !allowed_name(name) {
                return Err(Fault::Outside);
            }
            path.push(name);
            if is_link(&path.symlink_metadata()?) {
                return Err(Fault::Outside);
            }
        }
        let real = path.canonicalize()?;
        // 8.3 短名等别名解析后可能落到 `.git` 里。
        let inside = real.strip_prefix(&self.dir).map_err(|_| Fault::Outside)?;
        if !inside
            .iter()
            .all(|name| name.to_str().is_some_and(allowed_name))
        {
            return Err(Fault::Outside);
        }
        Ok(real)
    }

    fn list(&self, rel: &str) -> Result<(Vec<Entry>, bool), Fault> {
        let mut entries = Vec::new();
        let mut limited = false;
        for (i, item) in fs::read_dir(self.resolve(rel)?)?.enumerate() {
            if i == MAX_CHILDREN {
                limited = true;
                break;
            }
            let item = item?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !allowed_name(&name) {
                continue;
            }
            let Ok(meta) = item.metadata() else {
                limited = true;
                continue;
            };
            if !is_link(&meta) && (meta.is_dir() || meta.is_file()) {
                entries.push(Entry {
                    name,
                    folder: meta.is_dir(),
                });
            }
        }
        entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
        Ok((entries, limited))
    }

    /// 逐层列出全部文件，供主控端按名称查找。先浅后深，数量超限时顶层仍完整。
    fn index(&self, caller: &Caller) -> Result<Reply, Fault> {
        let mut queue = VecDeque::from([String::new()]);
        let mut rows = Vec::new();
        let mut limited = false;
        while let Some(folder) = queue.pop_front() {
            if caller.cancelled() {
                return Err(Fault::Cancelled);
            }
            let (entries, partial) = match self.list(&folder) {
                Ok(found) => found,
                Err(fault) if folder.is_empty() => return Err(fault),
                Err(_) => {
                    limited = true;
                    continue;
                }
            };
            limited |= partial;
            for entry in entries {
                if rows.len() == MAX_INDEX {
                    return Ok(json!({ "entries": rows, "limited": true }).into());
                }
                let path = join(&folder, &entry.name);
                rows.push(json!({ "path": path, "folder": entry.folder }));
                if entry.folder {
                    queue.push_back(path);
                }
            }
        }
        Ok(json!({ "entries": rows, "limited": limited }).into())
    }

    /// 已打开文件的当前版本；不存在的给 `null`，读不了的给空串。
    fn stat(&self, paths: &[String], caller: &Caller) -> Result<Reply, Fault> {
        if paths.len() > MAX_PATHS {
            return Err(Fault::TooMany);
        }
        let mut revisions = Vec::with_capacity(paths.len());
        for path in paths {
            if caller.cancelled() {
                return Err(Fault::Cancelled);
            }
            let found = self
                .resolve(path)
                .and_then(|file| read_file(&file, MAX_READ));
            revisions.push(match found {
                Ok((bytes, _)) => json!(revision(&bytes)),
                Err(Fault::Missing) => Value::Null,
                Err(_) => json!(""),
            });
        }
        Ok(json!({ "revisions": revisions }).into())
    }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn split(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

fn revision(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// 返回内容，以及文件是否另有硬链接。
fn read_file(path: &Path, limit: u64) -> Result<(Vec<u8>, bool), Fault> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        // 允许打开目录，这样能给出「不是文件」而不是「无权访问」。
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // 命名管道会让普通的打开一直等下去。
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || is_link(&meta) {
        return Err(Fault::Unsupported);
    }
    if meta.len() > limit {
        return Err(Fault::Large);
    }
    let linked = has_other_links(&file)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Fault::Large);
    }
    Ok((bytes, linked))
}

#[cfg(windows)]
fn has_other_links(file: &fs::File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: 句柄由 file 持有，输出缓冲在调用期间有效。
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.nNumberOfLinks > 1)
}

#[cfg(unix)]
fn has_other_links(file: &fs::File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink() > 1)
}

/// 与主程序本机文件树的规则一致：Windows 上不合法的名字在各系统都不接受，避免主控端认错。
fn allowed_name(name: &str) -> bool {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.encode_utf16().count() > 255
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || r#"/\<>:"|?*"#.contains(c))
    {
        return false;
    }
    // HFS+ 比较名字时忽略这些字符，带着它们的 `.git` 仍是仓库目录。
    let visible = name.chars().filter(|c| {
        !matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
    });
    if visible.map(|c| c.to_ascii_lowercase()).eq(".git".chars()) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return false;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    if port.is_some_and(|n| {
        let mut chars = n.chars();
        matches!(
            (chars.next(), chars.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
    }) {
        return false;
    }
    // `.git` 的 8.3 短名。
    !stem
        .strip_prefix("GIT~")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Windows 的目录联接不算符号链接，但同样会通向项目外。
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
