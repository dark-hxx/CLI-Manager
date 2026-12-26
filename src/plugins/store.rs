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

const BASE: &str = "https://github.com/GAMPA228/FarDock/releases/download";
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

impl Store {
    fn snapshot(&self) -> Result<Option<(Policy, Vec<Entry>)>> {
        // Carry forward the last known revocations and serial on upgrade.
        // Never overwrite v1: old clients cannot parse commands.v2 manifests.
        let current = self.root.join("cache/index-v2.json");
        let path = if current.try_exists()? {
            current
        } else {
            self.root.join("cache/index.json")
        };
        if !path.try_exists()? {
            return Ok(None);
        }
        let raw = package::read_limited(package::open(&path)?, INDEX_LIMIT as u64)?;
        decode(&raw, self.trusted.as_ref().context(NO_KEY)?).map(Some)
    }

    pub(super) fn read_policy(&self) -> Policy {
        match self.snapshot() {
            Ok(None) => Policy::default(),
            Ok(Some((policy, _))) => policy,
            Err(_) => Policy {
                invalid: true,
                ..Policy::default()
            },
        }
    }

    fn online_catalog(&self, policy: &Policy, entries: Vec<Entry>) -> Result<Catalog> {
        let directory = self.subdir("cache")?;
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
                origin: super::trust::Origin::Official,
                path,
                release: Some(Release {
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
    // Opening Settings never contacts GitHub. Restore the last verified snapshot
    // so the Installed tab can show updates before a manual/online refresh.
    pub(super) fn cached_market(&self) -> Result<Option<Catalog>> {
        let Some((policy, entries)) = self.store.snapshot()? else {
            return Ok(None);
        };
        self.policy.accepts(&policy)?;
        ensure!(
            self.policy.serial == policy.serial,
            "请刷新在线目录 / Refresh the online catalog"
        );
        self.store.online_catalog(&policy, entries).map(Some)
    }

    pub(super) fn sync_market(
        &mut self,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Catalog> {
        let key = self.store.trusted.as_ref().context(NO_KEY)?;
        ensure!(current(), CANCELLED);
        let url = format!("{BASE}/plugin-store-v2/index.json");
        let raw = get(&url, INDEX_LIMIT, current);
        ensure!(current(), CANCELLED);
        let (policy, entries) = match &raw {
            Ok(bytes) => decode(bytes, key)?,
            Err(_) => self
                .store
                .snapshot()?
                .context("无法下载目录且无有效缓存，请检查网络及「设置 → 代理配置」 / No verified cache. Check network and Settings → Proxy.")?,
        };
        self.policy.accepts(&policy)?;
        let mut catalog = self.store.online_catalog(&policy, entries)?;
        ensure!(current(), CANCELLED);
        if let Ok(bytes) = raw {
            cache::save(&catalog.directory.join("index-v2.json"), &bytes)?;
        } else {
            catalog.offline = true;
            catalog.warnings.insert(
                0,
                "网络不可用，正在使用已验签的缓存目录；更新及撤销信息可能过期 / Offline: verified cached catalog, updates and withdrawals may be stale.".into(),
            );
        }
        self.apply_policy(policy);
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
        self.policy.allow(&candidate.manifest)?;
        ensure!(
            release.serial == self.policy.serial,
            "目录已变化，请重新选择 / Store snapshot changed"
        );
        self.fetch_verified(candidate, release, get, current)
    }
}
