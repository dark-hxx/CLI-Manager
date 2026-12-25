//! 索引仅是可丢弃的加速层。磁盘记录不能直接用作列表或操作目标；
//! 必须通过 catalog 的目录枚举、文件指纹与身份检查，重新计算父链与分桶校验。
use super::reader::{Entry, Index, ScanMode, Sources, Stats};
use crate::{local_fs::local_drive_metadata, provider::platform};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    path::Path,
};
use zeroize::Zeroizing;

const VERSION: &str = "2";
const BUCKET_COUNT: usize = 64;
const MAX_DB_BYTES: u64 = 64 * 1024 * 1024;
const DB_FILE: &str = "catalog-v2.sqlite";

#[derive(Serialize)]
struct BorrowedMeta<'a> {
    version: u8,
    sources: &'a Sources,
    stats: &'a [Stats; 12],
}

#[derive(Deserialize)]
struct OwnedMeta {
    version: u8,
    sources: Sources,
    stats: [Stats; 12],
}

#[derive(Serialize)]
struct BorrowedBucket<'a> {
    entries: Vec<&'a Entry>,
    related: Vec<&'a Entry>,
}

#[derive(Deserialize)]
struct OwnedBucket {
    entries: Vec<Entry>,
    related: Vec<Entry>,
}

enum LoadError {
    Missing,
    Mismatch,
    Corrupt,
}

struct DiskState {
    index: Index,
    meta_digest: String,
    bucket_hashes: HashMap<usize, String>,
}

fn sha256_hex(domain: &[u8], payload: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(domain);
    h.update(payload);
    let digest = h.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn bucket_for(entry: &Entry) -> usize {
    let mut h = Sha256::new();
    let tag = serde_json::to_string(&(entry.tool, entry.adapter)).unwrap_or_default();
    h.update(tag.as_bytes());
    h.update([0]);
    h.update(entry.file.path.to_string_lossy().as_bytes());
    h.update([0]);
    if let Some(id) = entry.native_id.as_deref() {
        h.update(id.as_bytes());
    }
    (h.finalize()[0] & 63) as usize
}

fn encrypt_json(plain: &str) -> anyhow::Result<String> {
    let cipher = platform::protect(plain)?;
    Ok(STANDARD.encode(cipher))
}

fn decrypt_verified(cipher_b64: &str, domain: &[u8], expected_hash: &str) -> Option<Zeroizing<String>> {
    let cipher = STANDARD.decode(cipher_b64.as_bytes()).ok()?;
    let plain = platform::unprotect(&cipher).ok()?;
    if sha256_hex(domain, plain.as_bytes()) != expected_hash {
        return None;
    }
    Some(plain)
}

fn purge_corrupt_db(dir: &Path) {
    let path = dir.join(DB_FILE);
    if let Ok(m) = fs::symlink_metadata(&path)
        && m.is_file()
        && !crate::files::is_link(&m)
    {
        let _ = fs::remove_file(&path);
    }
}

fn load_disk(dir: &Path, sources: &Sources) -> Result<DiskState, LoadError> {
    let db_path = dir.join(DB_FILE);
    match fs::symlink_metadata(&db_path) {
        Ok(m) if m.is_file() && !crate::files::is_link(&m) && m.len() <= MAX_DB_BYTES => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(LoadError::Missing),
        _ => return Err(LoadError::Corrupt),
    }
    let db = crate::sqlite::Connection::open_catalog_cache_readonly(dir)
        .map_err(|_| LoadError::Corrupt)?;
    let mut has_meta = false;
    let mut has_buckets = false;
    db.run(
        c"SELECT name FROM sqlite_master WHERE type='table' AND name IN ('meta','buckets')",
        &[],
        &|| true,
        |row| {
            match row.text(0).as_str() {
                "meta" => has_meta = true,
                "buckets" => has_buckets = true,
                _ => {}
            }
            Ok(true)
        },
    )
    .map_err(|_| LoadError::Corrupt)?;
    if !has_meta || !has_buckets {
        return Err(LoadError::Corrupt);
    }

    let mut meta = HashMap::new();
    db.run(c"SELECT k, v FROM meta", &[], &|| true, |row| {
        meta.insert(row.text(0), row.text(1));
        Ok(true)
    })
    .map_err(|_| LoadError::Corrupt)?;

    if meta.get("version").map(String::as_str) != Some(VERSION) {
        return Err(LoadError::Corrupt);
    }
    let meta_digest = meta.remove("digest").ok_or(LoadError::Corrupt)?;
    let header_b64 = meta.remove("header").ok_or(LoadError::Corrupt)?;
    let meta_plain = decrypt_verified(&header_b64, b"meta-v2\0", &meta_digest)
        .ok_or(LoadError::Corrupt)?;
    let owned_meta: OwnedMeta =
        serde_json::from_str(&meta_plain).map_err(|_| LoadError::Corrupt)?;
    if owned_meta.version != 2 {
        return Err(LoadError::Corrupt);
    }
    if owned_meta.sources != *sources {
        return Err(LoadError::Mismatch);
    }

    let mut rows = Vec::new();
    db.run(
        c"SELECT bucket, hash, payload FROM buckets",
        &[],
        &|| true,
        |row| {
            rows.push((row.text(0), row.text(1), row.text(2)));
            Ok(true)
        },
    )
    .map_err(|_| LoadError::Corrupt)?;

    let mut entries = Vec::new();
    let mut related = Vec::new();
    let mut bucket_hashes = HashMap::with_capacity(rows.len());
    for (bucket_str, hash, payload) in rows {
        let bucket_id: usize = bucket_str.parse().map_err(|_| LoadError::Corrupt)?;
        if bucket_id >= BUCKET_COUNT || bucket_hashes.contains_key(&bucket_id) {
            return Err(LoadError::Corrupt);
        }
        let plain = decrypt_verified(&payload, b"bucket-v2\0", &hash).ok_or(LoadError::Corrupt)?;
        let bucket: OwnedBucket =
            serde_json::from_str(&plain).map_err(|_| LoadError::Corrupt)?;
        entries.extend(bucket.entries);
        related.extend(bucket.related);
        bucket_hashes.insert(bucket_id, hash);
    }
    entries.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    related.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    Ok(DiskState {
        index: Index {
            stats: owned_meta.stats,
            entries,
            related,
        },
        meta_digest,
        bucket_hashes,
    })
}

pub(super) fn load_cached(dir: &Path, sources: &Sources, writable: bool) -> Option<Index> {
    match load_disk(dir, sources) {
        Ok(state) => Some(state.index),
        Err(LoadError::Corrupt) => {
            if writable {
                purge_corrupt_db(dir);
            }
            None
        }
        Err(LoadError::Missing | LoadError::Mismatch) => None,
    }
}

fn read_existing_hashes(dir: &Path) -> Option<(String, HashMap<usize, String>)> {
    let db_path = dir.join(DB_FILE);
    let m = fs::symlink_metadata(&db_path).ok()?;
    if !m.is_file() || crate::files::is_link(&m) || m.len() > MAX_DB_BYTES {
        return None;
    }
    let db = crate::sqlite::Connection::open_catalog_cache_readonly(dir).ok()?;
    let mut version = None;
    let mut digest = None;
    db.run(
        c"SELECT k, v FROM meta WHERE k IN ('version','digest')",
        &[],
        &|| true,
        |row| {
            match row.text(0).as_str() {
                "version" => version = Some(row.text(1)),
                "digest" => digest = Some(row.text(1)),
                _ => {}
            }
            Ok(true)
        },
    )
    .ok()?;
    if version.as_deref() != Some(VERSION) {
        return None;
    }
    let digest = digest?;
    let mut hashes = HashMap::new();
    let mut ok = true;
    db.run(c"SELECT bucket, hash FROM buckets", &[], &|| true, |row| {
        if let Ok(b) = row.text(0).parse::<usize>()
            && b < BUCKET_COUNT
        {
            hashes.insert(b, row.text(1));
        } else {
            ok = false;
            return Ok(false);
        }
        Ok(true)
    })
    .ok()?;
    ok.then_some((digest, hashes))
}

fn save_incremental(
    dir: &Path,
    sources: &Sources,
    index: &Index,
    disk_hashes: Option<(String, HashMap<usize, String>)>,
    current: &impl Fn() -> bool,
) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    anyhow::ensure!(
        local_drive_metadata(dir).is_some_and(|m| m.is_dir()),
        "invalid history cache"
    );

    let meta_json = Zeroizing::new(serde_json::to_string(&BorrowedMeta {
        version: 2,
        sources,
        stats: &index.stats,
    })?);
    let new_meta_digest = sha256_hex(b"meta-v2\0", meta_json.as_bytes());

    let mut groups: Vec<(Vec<&Entry>, Vec<&Entry>)> = vec![(Vec::new(), Vec::new()); BUCKET_COUNT];
    for entry in &index.entries {
        groups[bucket_for(entry)].0.push(entry);
    }
    for entry in &index.related {
        groups[bucket_for(entry)].1.push(entry);
    }

    let mut prepared: Vec<Option<(Zeroizing<String>, String)>> = Vec::with_capacity(BUCKET_COUNT);
    for (mut entries, mut related) in groups {
        if entries.is_empty() && related.is_empty() {
            prepared.push(None);
            continue;
        }
        entries.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        related.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        let json = Zeroizing::new(serde_json::to_string(&BorrowedBucket { entries, related })?);
        let hash = sha256_hex(b"bucket-v2\0", json.as_bytes());
        prepared.push(Some((json, hash)));
    }

    let existing = disk_hashes.or_else(|| read_existing_hashes(dir));
    if let Some((old_meta_digest, old_buckets)) = &existing
        && *old_meta_digest == new_meta_digest
        && prepared.iter().enumerate().all(|(b, item)| {
            item.as_ref().map(|(_, h)| h.as_str()) == old_buckets.get(&b).map(String::as_str)
        })
    {
        return Ok(());
    }

    if !current() {
        return Ok(());
    }

    let prepared_ref: Vec<_> = prepared
        .iter()
        .map(|item| item.as_ref().map(|(j, h)| (j.as_str(), h.as_str())))
        .collect();
    if let Err(_) = write_db(
        dir,
        &meta_json,
        &new_meta_digest,
        &prepared_ref,
        existing.as_ref(),
        current,
    ) {
        purge_corrupt_db(dir);
        write_db(dir, &meta_json, &new_meta_digest, &prepared_ref, None, current)?;
    }
    Ok(())
}

fn write_db(
    dir: &Path,
    meta_json: &str,
    new_meta_digest: &str,
    prepared: &[Option<(&str, &str)>],
    existing: Option<&(String, HashMap<usize, String>)>,
    current: &impl Fn() -> bool,
) -> anyhow::Result<()> {
    let db = crate::sqlite::Connection::open_catalog_cache(dir)?;
    db.run(
        c"CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL) WITHOUT ROWID",
        &[],
        &|| true,
        |_| Ok(true),
    )?;
    db.run(
        c"CREATE TABLE IF NOT EXISTS buckets (bucket INTEGER PRIMARY KEY, hash TEXT NOT NULL, payload TEXT NOT NULL)",
        &[],
        &|| true,
        |_| Ok(true),
    )?;
    db.run(c"BEGIN IMMEDIATE", &[], &|| true, |_| Ok(true))?;

    let write_res = (|| -> anyhow::Result<()> {
        let old_meta = existing.map(|(d, _)| d.as_str());
        if old_meta != Some(new_meta_digest) {
            anyhow::ensure!(current(), "cancelled");
            let header_cipher = encrypt_json(meta_json)?;
            for (k, v) in [
                ("version", VERSION),
                ("digest", new_meta_digest),
                ("header", header_cipher.as_str()),
            ] {
                db.run(
                    c"INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
                    &[k, v],
                    current,
                    |_| Ok(true),
                )?;
            }
        }
        let old_buckets = existing.map(|(_, b)| b);
        for (bucket_id, item) in prepared.iter().enumerate() {
            anyhow::ensure!(current(), "cancelled");
            let bucket_key = bucket_id.to_string();
            let old_hash = old_buckets.and_then(|map| map.get(&bucket_id));
            match (*item, old_hash) {
                (Some((json, hash)), prev) if prev.map(String::as_str) != Some(hash) => {
                    let cipher = encrypt_json(json)?;
                    db.run(
                        c"INSERT OR REPLACE INTO buckets (bucket, hash, payload) VALUES (CAST(?1 AS INTEGER), ?2, ?3)",
                        &[&bucket_key, hash, &cipher],
                        current,
                        |_| Ok(true),
                    )?;
                }
                (None, Some(_)) => {
                    db.run(
                        c"DELETE FROM buckets WHERE bucket = CAST(?1 AS INTEGER)",
                        &[&bucket_key],
                        current,
                        |_| Ok(true),
                    )?;
                }
                _ => {}
            }
        }
        Ok(())
    })();

    if write_res.is_err() {
        let _ = db.run(c"ROLLBACK", &[], &|| true, |_| Ok(true));
        return write_res;
    }
    db.run(c"COMMIT", &[], &|| true, |_| Ok(true))?;
    Ok(())
}

pub(super) fn refresh(
    dir: Option<&Path>,
    sources: &Sources,
    memory: Option<std::sync::Arc<Index>>,
    mode: ScanMode,
    current: impl Fn() -> bool,
    progress: impl FnMut(usize, usize, &[Entry]),
) -> Index {
    let mut disk_hashes = None;
    let previous = if let Some(mem) = memory {
        Some(std::sync::Arc::unwrap_or_clone(mem))
    } else if let Some(dir) = dir {
        match load_disk(dir, sources) {
            Ok(state) => {
                disk_hashes = Some((state.meta_digest, state.bucket_hashes));
                Some(state.index)
            }
            Err(LoadError::Corrupt) => {
                purge_corrupt_db(dir);
                None
            }
            Err(LoadError::Missing | LoadError::Mismatch) => None,
        }
    } else {
        None
    };

    let mut partial_entries = Vec::new();
    let index = super::reader::catalog_collect(
        sources,
        None,
        previous.unwrap_or_default(),
        mode,
        &current,
        progress,
        dir.map(|_| &mut partial_entries),
    );
    if let Some(dir) = dir {
        if current() {
            // 不可写、系统凭据保护不可用或超过预算都不影响本次查询。
            let _ = save_incremental(dir, sources, &index, disk_hashes, &current);
        } else if !partial_entries.is_empty() {
            let (related, entries): (Vec<_>, Vec<_>) = partial_entries
                .into_iter()
                .partition(|e| e.root_id.is_some());
            let partial_index = Index {
                entries,
                related,
                ..Index::default()
            };
            let _ = save_incremental(dir, sources, &partial_index, disk_hashes, &|| true);
        }
    }
    index
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
#[test]
fn restart_revalidates_cache_and_never_trusts_corruption() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let cache_dir = temp.path().join("cache");
    let db_path = cache_dir.join(DB_FILE);
    let root = temp.path().join("logs");
    fs::create_dir(&root)?;
    let file = root.join("a.jsonl");
    let file_b = root.join("b.jsonl");
    let mut sources = Sources::default();
    sources.set(crate::model::Tool::Claude, Some(root));
    let write = |path: &Path, body: &str| {
        fs::write(
            path,
            serde_json::json!({"type":"user","message":{"role":"user","content":body}}).to_string(),
        )
    };
    write(&file, "private-title")?;
    write(&file_b, "second-bucket-title")?;

    let run = |mode| refresh(Some(&cache_dir), &sources, None, mode, || true, |_, _, _| {});
    let first = run(ScanMode::Fast);
    assert_eq!(first.entries.len(), 2);
    assert!(first.entries.iter().all(|e| !e.spans.is_empty()));

    let bytes = fs::read(&db_path)?;
    assert!(!String::from_utf8_lossy(&bytes).contains("private-title"));
    assert!(!String::from_utf8_lossy(&bytes).contains("second-bucket-title"));
    assert!(load_cached(&cache_dir, &Sources::default(), true).is_none());

    let cached = load_cached(&cache_dir, &sources, true).expect("cold cache load");
    assert_eq!(cached.entries.len(), 2);

    let second = run(ScanMode::Fast);
    assert!(second.entries.iter().all(|e| e.spans.is_empty()));
    assert_eq!(fs::read(&db_path)?, bytes);
    assert_eq!(
        super::reader::search(&second.entries, "private-title", || true)
            .hits
            .len(),
        1
    );

    // 只修改 file 时仍正确增量更新，且另一分桶数据不丢失。
    write(&file, "longer replacement")?;
    let changed = run(ScanMode::Fast);
    let updated = changed
        .entries
        .iter()
        .find(|e| e.path() == file)
        .expect("updated entry");
    assert!(!updated.spans.is_empty());
    assert!(updated.title.contains("replacement"));
    assert!(
        changed
            .entries
            .iter()
            .any(|e| e.path() == file_b && e.title.contains("second-bucket-title"))
    );

    // 破坏数据库文件必须被拒绝、清除并重建，不抛错也不信任脏数据。
    fs::write(&db_path, b"bad data")?;
    assert!(load_cached(&cache_dir, &sources, false).is_none());
    assert!(db_path.exists());
    assert!(load_cached(&cache_dir, &sources, true).is_none());
    assert!(!db_path.exists());
    assert_eq!(run(ScanMode::Verify).entries.len(), 2);

    fs::remove_file(&file)?;
    fs::remove_file(&file_b)?;
    assert!(run(ScanMode::Fast).entries.is_empty());
    Ok(())
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
#[test]
fn cancelled_scan_checkpoints_partial_entries_into_sqlite() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let cache_dir = temp.path().join("cache");
    let root = temp.path().join("logs");
    fs::create_dir(&root)?;
    for i in 0..10 {
        fs::write(
            root.join(format!("s{i}.jsonl")),
            serde_json::json!({"type":"user","message":{"role":"user","content":format!("msg-{i}")}})
                .to_string(),
        )?;
    }
    let mut sources = Sources::default();
    sources.set(crate::model::Tool::Claude, Some(root));
    let done = std::cell::Cell::new(0usize);
    let cancelled = refresh(
        Some(&cache_dir),
        &sources,
        None,
        ScanMode::Fast,
        || done.get() < 4,
        |n, _, _| done.set(n),
    );
    assert!(cancelled.entries.is_empty());

    let checkpointed = load_cached(&cache_dir, &sources, true).expect("checkpoint saved");
    assert_eq!(checkpointed.entries.len(), 4);

    let completed = refresh(
        Some(&cache_dir),
        &sources,
        None,
        ScanMode::Fast,
        || true,
        |_, _, _| {},
    );
    assert_eq!(completed.entries.len(), 10);
    let reused_count = completed
        .entries
        .iter()
        .filter(|e| e.spans.is_empty())
        .count();
    let fresh_count = completed
        .entries
        .iter()
        .filter(|e| !e.spans.is_empty())
        .count();
    assert_eq!((reused_count, fresh_count), (4, 6));
    Ok(())
}
