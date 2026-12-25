//! 索引仅是可丢弃的加速层。磁盘记录不能直接用作列表或操作目标；
//! 必须通过 catalog 的目录枚举、文件指纹与身份检查，重新计算父链。
use super::reader::{Entry, Index, Sources};
use crate::{extensions::local_drive_metadata, provider::platform};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

// 新版会补读长头部并识别 Codex 的 item_completed，旧快照不再复用错误归属和计数。
const VERSION: u8 = 2;
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct Snapshot {
    version: u8,
    sources: Sources,
    entries: Vec<Entry>,
}

#[derive(Serialize)]
struct Borrowed<'a> {
    version: u8,
    sources: &'a Sources,
    entries: Vec<&'a Entry>,
}

fn load(path: &Path, sources: &Sources) -> Option<Index> {
    let meta = local_drive_metadata(path)?;
    if !meta.is_file() || meta.len() > LIMIT as u64 {
        return None;
    }
    let mut encrypted = Vec::new();
    super::reader::open_regular(path)
        .ok()?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut encrypted)
        .ok()?;
    if encrypted.len() > LIMIT {
        return None;
    }
    let data = platform::unprotect(&encrypted).ok()?;
    let snapshot: Snapshot = serde_json::from_str(&data).ok()?;
    if snapshot.version != VERSION || snapshot.sources != *sources {
        return None;
    }
    Some(Index {
        entries: snapshot.entries,
        ..Index::default()
    })
}

struct Buffer(Zeroizing<Vec<u8>>);
impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > LIMIT - self.0.len() {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn save(
    path: &Path,
    sources: &Sources,
    index: &Index,
    current: &impl Fn() -> bool,
) -> anyhow::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid cache path"))?;
    fs::create_dir_all(dir)?;
    anyhow::ensure!(
        local_drive_metadata(dir).is_some_and(|m| m.is_dir()),
        "invalid history cache"
    );
    let mut data = Buffer(Zeroizing::new(vec![]));
    serde_json::to_writer(
        &mut data,
        &Borrowed {
            version: VERSION,
            sources,
            entries: index.entries.iter().chain(&index.related).collect(),
        },
    )?;
    if !current() {
        return Ok(());
    }
    let encrypted = platform::protect(std::str::from_utf8(&data.0)?)?;
    if encrypted.len() > LIMIT {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&encrypted)?;
    if current() {
        file.persist(path)?;
    }
    Ok(())
}

type Fingerprint = (u64, Option<(u64, u64)>, std::time::SystemTime, u64);
fn fingerprints(index: &Index) -> Vec<Fingerprint> {
    let mut items: Vec<_> = index
        .entries
        .iter()
        .chain(&index.related)
        .map(|e| (e.id, e.file.file_id, e.file.modified, e.file.size))
        .collect();
    items.sort_unstable();
    items
}

pub(super) fn refresh(
    path: Option<&Path>,
    sources: &Sources,
    memory: Option<std::sync::Arc<Index>>,
    current: impl Fn() -> bool,
    progress: impl FnMut(usize, usize, &[Entry]),
) -> Index {
    let previous = memory
        .map(std::sync::Arc::unwrap_or_clone)
        .or_else(|| path.and_then(|p| load(p, sources)));
    let old = previous.as_ref().map(fingerprints);
    let index = super::reader::catalog(
        sources,
        None,
        previous.unwrap_or_default(),
        &current,
        progress,
    );
    if current()
        && let Some(path) = path
        && old.is_none_or(|v| v != fingerprints(&index))
    {
        // 不可写、系统凭据保护不可用或超过预算都不影响本次查询。
        let _ = save(path, sources, &index, &current);
    }
    index
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
#[test]
fn restart_revalidates_cache_and_never_trusts_corruption() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("cache/catalog.bin");
    let root = temp.path().join("logs");
    fs::create_dir(&root)?;
    let file = root.join("a.jsonl");
    let mut sources = Sources::default();
    sources.set(crate::model::Tool::Claude, Some(root));
    let write = |body: &str| {
        fs::write(
            &file,
            serde_json::json!({"type":"user","message":{"role":"user","content":body}}).to_string(),
        )
    };
    write("private-title")?;
    let run = || refresh(Some(&path), &sources, None, || true, |_, _, _| {});
    let first = run();
    assert!(!first.entries[0].spans.is_empty());
    let bytes = fs::read(&path)?;
    assert!(!String::from_utf8_lossy(&bytes).contains("private-title"));
    assert!(load(&path, &Sources::default()).is_none());
    let second = run();
    assert!(second.entries[0].spans.is_empty());
    assert_eq!(fs::read(&path)?, bytes);
    assert_eq!(
        super::reader::search(&second.entries, "private-title", || true)
            .hits
            .len(),
        1
    );
    write("longer replacement")?;
    let changed = run();
    assert!(!changed.entries[0].spans.is_empty());
    assert!(changed.entries[0].title.contains("replacement"));
    fs::write(&path, b"bad data")?;
    assert!(load(&path, &sources).is_none());
    assert_eq!(run().entries.len(), 1);
    fs::remove_file(&file)?;
    assert!(run().entries.is_empty());
    Ok(())
}
