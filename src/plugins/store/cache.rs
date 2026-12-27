use super::*;
use crate::local_fs::local_drive_metadata;
use std::{fs, io::Write, path::Path};
use tempfile::{Builder, NamedTempFile};

const MAX_CACHE: u64 = 128 * 1024 * 1024;

// Never truncate a shared file. Publish only fully verified files within the app's own cache.
pub(super) fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Cache path")?;
    ensure!(
        local_drive_metadata(parent).is_some_and(|m| m.is_dir()),
        "无效的缓存目录 / Unsafe cache"
    );
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

fn matches_hash(data: &[u8], hash: &str) -> bool {
    format!("{:x}", Sha256::digest(data)) == hash
}

fn evict(folder: &Path, target: &Path, size: usize) -> Result<()> {
    let mut used = size as u64;
    let mut files = Vec::new();
    for (i, item) in fs::read_dir(folder)?.enumerate() {
        ensure!(i < 1024, "缓存文件过多 / Too many cache entries");
        let p = item?.path();
        if p == target {
            continue;
        }
        let Some(hash) = p
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".fdplug"))
        else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(meta) = local_drive_metadata(&p).filter(|m| m.is_file()) {
            used = used.saturating_add(meta.len());
            files.push((meta.modified()?, p));
        }
    }
    files.sort_unstable();
    for (_, p) in files {
        if used <= MAX_CACHE {
            break;
        }
        let Ok(data) =
            package::open(&p).and_then(|f| package::read_limited(f, PACKAGE_LIMIT as u64))
        else {
            continue;
        };
        if matches_hash(
            &data,
            p.file_stem().and_then(|s| s.to_str()).unwrap_or_default(),
        ) {
            fs::remove_file(&p)?;
            used = used.saturating_sub(data.len() as u64);
        }
    }
    ensure!(
        used <= MAX_CACHE,
        "缓存已满，未删除未知文件 / Cache full; unknown files retained"
    );
    Ok(())
}

impl Host {
    pub(super) fn fetch_verified(
        &self,
        candidate: &Candidate,
        release: &Release,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Preview> {
        ensure!(current(), CANCELLED);
        let (key, origin) = self.source.signer(&self.store)?;
        let folder = self.store.market_folder(&self.source, &key)?;
        let path = folder.join(format!("{}.fdplug", release.sha256));
        ensure!(
            candidate.path == path,
            "无效的缓存位置 / Invalid cache location"
        );
        let cached = package::open(&path)
            .and_then(|f| package::read_limited(f, release.size as u64))
            .ok()
            .filter(|data| data.len() == release.size && matches_hash(data, &release.sha256));
        let hit = cached.is_some();
        let bytes = match cached {
            Some(data) => data,
            None => {
                let url = format!(
                    "{}{}/{}",
                    self.source.releases(),
                    release.tag,
                    release.asset
                );
                let data =
                    get(&url, release.size, current).context("插件下载失败 / Download failed")?;
                ensure!(
                    data.len() == release.size && matches_hash(&data, &release.sha256),
                    "插件包长度或摘要错误 / Package size or SHA-256 mismatch"
                );
                data
            }
        };
        ensure!(current(), CANCELLED);
        // Inspect the exact bytes we hashed, not a cache path another program can replace.
        let mut tmp = Builder::new()
            .suffix(".fdplug")
            .tempfile_in(self.store.subdir("staging")?)?;
        tmp.write_all(&bytes)?;
        let tmp = tmp.into_temp_path();
        let mut preview = if matches!(origin, Origin::Official) {
            self.store.inspect_official(tmp.as_ref())?
        } else {
            self.store
                .inspect(&crate::plugins::registry::Registry::default(), tmp.as_ref())?
        };
        ensure!(
            preview.origin == origin && *preview == candidate.manifest,
            "插件签名缺失或清单与目录不符 / Unsigned or mismatched store package"
        );
        ensure!(current(), CANCELLED);
        if !hit {
            evict(&folder, &path, bytes.len())?;
            save(&path, &bytes)?;
        }
        preview.source = candidate.source();
        Ok(preview)
    }
}
