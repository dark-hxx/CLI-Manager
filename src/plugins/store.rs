//! Read-only GitHub Release source. The signed snapshot also carries withdrawals;
//! a failed refresh must not replace it with a partial or older catalog.
mod cache;
#[cfg(test)]
mod tests;

use super::{
    Manifest,
    catalog::{Candidate, Catalog},
    host::Host,
    package,
    registry::{Preview, Store},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

use super::{
    MarketSource,
    trust::{Key, Origin},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
const INDEX_LIMIT: usize = 4 * 1024 * 1024;
const PACKAGE_LIMIT: usize = 32 * 1024 * 1024;
const NO_KEY: &str =
    "此构建未配置市场签名公钥，可使用本地目录 / This build has no store key. Use a local folder.";
const CANCELLED: &str = "已取消 / Cancelled";
type Get<'a> = dyn Fn(&str, usize, &dyn Fn() -> bool) -> Result<Vec<u8>> + 'a;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
struct Withdrawal {
    id: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema: u32,
    serial: u64,
    entries: Vec<Entry>,
    revoked: HashSet<Withdrawal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    manifest: Manifest,
    tag: String,
    asset: String,
    sha256: String,
    size: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Release {
    pub repository: String,
    pub tag: String,
    asset: String,
    sha256: String,
    pub size: usize,
    serial: u64,
}

#[derive(Default)]
pub(super) struct Policy {
    serial: u64,
    digest: [u8; 32],
    revoked: HashSet<Withdrawal>,
    invalid: bool,
}

impl Policy {
    pub(super) fn allow(&self, m: &Manifest) -> Result<()> {
        ensure!(
            !self.invalid,
            "市场撤销记录无法验证，请刷新在线目录 / Cannot verify withdrawals. Refresh the online catalog."
        );
        ensure!(
            !self.revoked.contains(&Withdrawal {
                id: m.id.clone(),
                version: m.version.clone()
            }),
            "此插件版本已撤销 / This plugin release has been withdrawn"
        );
        Ok(())
    }

    fn accepts(&self, next: &Self) -> Result<()> {
        ensure!(
            next.serial > self.serial || (next.serial == self.serial && self.digest == next.digest),
            "拒绝旧版或冲突的市场目录 / Outdated or conflicting store snapshot"
        );
        ensure!(
            self.revoked.is_subset(&next.revoked),
            "撤销记录缺失 / Withdrawals cannot be silently removed"
        );
        Ok(())
    }
}

fn valid_tag(tag: &str) -> bool {
    let Some((run, attempt)) = tag.strip_prefix("plugins-").and_then(|v| v.split_once('-')) else {
        return false;
    };
    [run, attempt]
        .iter()
        .all(|s| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn decode(raw: &[u8], key: &[u8; 32]) -> Result<(Policy, Vec<Entry>)> {
    ensure!(
        raw.len() <= INDEX_LIMIT,
        "市场目录过大 / Store index too large"
    );
    let envelope: Envelope =
        serde_json::from_slice(raw).context("无效的市场目录 / Invalid store envelope")?;
    let bytes = STANDARD.decode(envelope.payload)?;
    let signature = Signature::from_slice(&STANDARD.decode(envelope.signature)?)?;
    VerifyingKey::from_bytes(key)?
        .verify_strict(&bytes, &signature)
        .context("市场目录签名无效 / Invalid store signature")?;
    let index: Index =
        serde_json::from_slice(&bytes).context("市场目录格式不兼容 / Incompatible catalog")?;
    ensure!(
        index.schema == 1
            && index.serial > 0
            && index.entries.len() <= 256
            && index.revoked.len() <= 4096,
        "市场协议版本或数量无效 / Invalid catalog schema or size"
    );
    for w in &index.revoked {
        package::validate_id(&w.id)?;
        ensure!(
            w.version.len() <= 64 && Version::parse(&w.version).is_ok(),
            "撤销记录无效 / Invalid withdrawal"
        );
    }
    Ok((
        Policy {
            serial: index.serial,
            digest: Sha256::digest(&bytes).into(),
            revoked: index.revoked,
            invalid: false,
        },
        index.entries,
    ))
}

pub(super) fn for_signer<'a>(
    official: &'a Policy,
    others: &'a HashMap<Key, Policy>,
    origin: Origin,
) -> &'a Policy {
    if let Origin::User(key) = origin
        && let Some(policy) = others.get(&key)
    {
        return policy;
    }
    official
}

fn snapshot(folder: &Path, key: Option<&Key>) -> Result<Option<(Policy, Vec<Entry>)>> {
    use super::registry::present;
    let current = folder.join("index-v2.json");
    let path = if present(&current)? {
        current
    } else {
        folder.join("index.json")
    };
    if !present(&path)? {
        return Ok(None);
    }
    let raw = package::read_limited(package::open(&path)?, INDEX_LIMIT as u64)?;
    decode(&raw, key.context(NO_KEY)?).map(Some)
}

fn signer_path(root: &Path, key: &Key) -> PathBuf {
    root.join("cache")
        .join(format!("signer-{:x}.json", Sha256::digest(key)))
}

impl Store {
    // Keep the high-water mark and withdrawals by signing identity, not by
    // mirror. Never present a mirror's entries as another repository's list.
    pub(super) fn read_policy(&self, author: Option<&Key>) -> Policy {
        let load = || -> Result<Policy> {
            let mut policy = if author.is_none() {
                snapshot(&self.root.join("cache"), self.trusted.as_ref())?
                    .map(|v| v.0)
                    .unwrap_or_default()
            } else {
                Policy::default()
            };
            if let Some(key) = author.or(self.trusted.as_ref()) {
                let path = signer_path(&self.root, key);
                if super::registry::present(&path)? {
                    let bytes = package::read_limited(package::open(&path)?, INDEX_LIMIT as u64)?;
                    let (other, _) = decode(&bytes, key)?;
                    if other.serial >= policy.serial {
                        policy.accepts(&other)?;
                        policy = other;
                    } else {
                        other.accepts(&policy)?;
                    }
                }
            }
            Ok(policy)
        };
        load().unwrap_or_else(|_| Policy {
            invalid: true,
            ..Policy::default()
        })
    }

    pub(super) fn signer_policies(&self) -> HashMap<Key, Policy> {
        self.local
            .keys
            .iter()
            .map(|key| (*key, self.read_policy(Some(key))))
            .collect()
    }

    fn market_folder(&self, source: &MarketSource, key: &Key) -> Result<PathBuf> {
        let root = self.subdir("cache")?;
        if !source.custom {
            return Ok(root);
        }
        let mut digest = Sha256::new();
        digest.update(key);
        digest.update(source.repository.to_ascii_lowercase());
        let folder = root.join(format!("source-{:x}", digest.finalize()));
        super::registry::create(&folder)?;
        Ok(folder)
    }

    fn online_catalog(
        &self,
        source: &MarketSource,
        policy: &Policy,
        entries: Vec<Entry>,
    ) -> Result<Catalog> {
        let (key, origin) = source.signer(self)?;
        let directory = self.market_folder(source, &key)?;
        let mut catalog = Catalog {
            serial: Some(policy.serial),
            directory,
            ..Catalog::default()
        };
        let mut releases = Vec::new();
        let mut names = HashSet::new();
        for Entry {
            manifest: m,
            tag,
            asset,
            sha256,
            size,
        } in entries
        {
            package::validate_id(&m.id)?;
            let version = Version::parse(&m.version)?;
            ensure!(
                version.build.is_empty()
                    && valid_tag(&tag)
                    && matches!(
                        m.target.as_str(),
                        "windows-x64" | "darwin-x64" | "darwin-arm64" | "universal"
                    )
                    && asset == format!("{}-{}-{}.fdplug", m.id, m.version, m.target)
                    && names.insert(asset.clone())
                    && sha256.len() == 64
                    && sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                    && (42..=PACKAGE_LIMIT).contains(&size),
                "无效的发布信息 / Invalid store release"
            );
            if policy.allow(&m).is_err() {
                continue;
            }
            if m.target != "universal" && m.target != package::target() {
                catalog.incompatible.push((m.id, m.version));
                continue;
            }
            if let Err(e) = package::validate(&m) {
                catalog.warnings.push(format!("{}: {e}", m.id));
                if m.compatible().is_err() {
                    catalog.incompatible.push((m.id, m.version));
                }
                continue;
            }
            let path = catalog.directory.join(format!("{sha256}.fdplug"));
            let candidate = Candidate {
                manifest: m,
                origin,
                path,
                release: Some(Release {
                    repository: source.repository.clone(),
                    tag,
                    asset,
                    sha256,
                    size,
                    serial: policy.serial,
                }),
            };
            releases.push((version, candidate));
        }
        catalog.group_releases(releases);
        Ok(catalog)
    }
}

impl Host {
    pub(super) fn policy_for(&self, origin: Origin) -> &Policy {
        for_signer(&self.policy, &self.signer_policies, origin)
    }

    pub(super) fn cached_market(&self) -> Result<Option<Catalog>> {
        let (key, origin) = self.source.signer(&self.store)?;
        let folder = self.store.market_folder(&self.source, &key)?;
        let Some((policy, entries)) = snapshot(&folder, Some(&key))? else {
            return Ok(None);
        };
        let known = self.policy_for(origin);
        if policy.serial < known.serial {
            return Ok(None);
        }
        known.accepts(&policy)?;
        ensure!(
            !known.invalid && known.serial == policy.serial,
            "请刷新在线目录 / Refresh the online catalog"
        );
        self.store
            .online_catalog(&self.source, &policy, entries)
            .map(Some)
    }

    pub(super) fn sync_market(
        &mut self,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Catalog> {
        self.load_market(self.source.clone(), None, get, current)
    }

    // None refreshes the selected source. Some(false) is a non-committing
    // connection test. Neither testing nor switching can succeed from cache.
    pub(super) fn load_market(
        &mut self,
        source: MarketSource,
        save: Option<bool>,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Catalog> {
        let (key, origin) = source.signer(&self.store)?;
        ensure!(current(), CANCELLED);
        let url = crate::online::plugin_index_url(&source.releases());
        let response = get(&url, INDEX_LIMIT, current);
        ensure!(current(), CANCELLED);
        let bytes = match response {
            Ok(bytes) => bytes,
            Err(error) => {
                if save.is_none()
                    && let Some(mut catalog) = self.cached_market()?
                {
                    catalog.offline = true;
                    catalog.warnings.insert(0, "目录刷新失败，正在使用已验签的缓存目录；更新及撤销信息可能过期 / Refresh failed: using verified cache. Updates and withdrawals may be stale.".into());
                    return Ok(catalog);
                }
                return Err(error).context("无法下载市场目录，请检查仓库、发布和代理 / Check repository, release and proxy");
            }
        };
        let (policy, entries) = decode(&bytes, &key)?;
        self.policy_for(origin).accepts(&policy)?;
        let catalog = self.store.online_catalog(&source, &policy, entries)?;
        ensure!(current(), CANCELLED);
        if save == Some(false) {
            return Ok(catalog);
        }
        if source.custom {
            cache::save(&signer_path(&self.store.root, &key), &bytes)?;
        }
        cache::save(&catalog.directory.join("index-v2.json"), &bytes)?;
        self.apply_policy(origin, policy);
        if save == Some(true) {
            let raw = serde_json::to_vec(&source.custom.then_some(&source))?;
            cache::save(&self.store.root.join("marketplace.json"), &raw)?;
            self.source = source;
        }
        Ok(catalog)
    }

    pub(super) fn download(
        &self,
        candidate: &Candidate,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Preview> {
        let release = candidate
            .release
            .as_ref()
            .context("Not an online release")?;
        let (_, origin) = self.source.signer(&self.store)?;
        let policy = self.policy_for(origin);
        policy.allow(&candidate.manifest)?;
        ensure!(
            release.repository == self.source.repository
                && candidate.origin == origin
                && release.serial == policy.serial,
            "目录已变化，请重新选择 / Store snapshot changed"
        );
        self.fetch_verified(candidate, release, get, current)
    }
}
