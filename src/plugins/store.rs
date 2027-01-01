//! Read-only GitHub Release source. The signed snapshot also carries withdrawals;
//! a failed refresh must not replace it with a partial or older catalog.
//!
//! The official repository publishes two directories. The official one lists packages we build
//! and sign. The community one lists packages their authors publish, by address and SHA-256,
//! under a key of its own. Trouble with the community directory never hides the official one.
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
const COMMUNITY_FOLDER: &str = "community";
const INDEX_FILE: &str = "index-v3.json";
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
struct Withdrawal {
    id: String,
    version: String,
}

// Fields this version does not know are ignored here. An entry it can't read is skipped on its
// own, see `online_catalog`: one new plugin must never close the store for everyone else.
#[derive(Deserialize)]
struct Index {
    schema: u32,
    #[serde(default)]
    channel: String,
    serial: u64,
    entries: Vec<serde_json::Value>,
    revoked: HashSet<Withdrawal>,
}

#[derive(Deserialize)]
struct Entry {
    manifest: Manifest,
    /// Where a community package is published. Official packages live in the store's repository.
    repository: Option<String>,
    /// The directory's signature over a community package's own manifest bytes.
    signature: Option<String>,
    tag: String,
    asset: String,
    sha256: String,
    size: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Release {
    market: String,
    pub repository: String,
    pub tag: String,
    asset: String,
    sha256: String,
    pub size: usize,
    signature: Option<String>,
    serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    Official,
    Community,
}

impl Channel {
    fn name(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Community => "community",
        }
    }
}

/// One directory: who signs it, where it is cached, and every address it can be read from.
struct Feed {
    channel: Channel,
    key: Key,
    origin: Origin,
    folder: PathBuf,
    urls: Vec<String>,
}

struct Fresh {
    policy: Policy,
    entries: Vec<serde_json::Value>,
    bytes: Vec<u8>,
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

fn snapshot_tag(tag: &str) -> bool {
    let Some((run, attempt)) = tag.strip_prefix("plugins-").and_then(|v| v.split_once('-')) else {
        return false;
    };
    [run, attempt]
        .iter()
        .all(|s| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn decode(raw: &[u8], key: &Key, channel: Channel) -> Result<(Policy, Vec<serde_json::Value>)> {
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
    // Schema 1 is what a custom marketplace's cached withdrawals may still be written in.
    ensure!(
        (index.schema == 3 && index.channel == channel.name())
            || (index.schema == 1 && channel == Channel::Official),
        "市场目录格式不兼容 / Incompatible catalog"
    );
    ensure!(
        index.serial > 0 && index.entries.len() <= 2048 && index.revoked.len() <= 4096,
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

type Snapshot = Option<(Policy, Vec<serde_json::Value>)>;

fn snapshot(folder: &Path, key: Option<&Key>, channel: Channel) -> Result<Snapshot> {
    let path = folder.join(INDEX_FILE);
    if !super::registry::present(&path)? {
        return Ok(None);
    }
    let raw = package::read_limited(package::open(&path)?, INDEX_LIMIT as u64)?;
    decode(&raw, key.context(NO_KEY)?, channel).map(Some)
}

/// What a signed entry must satisfy before its package may be fetched.
fn releasable(entry: &Entry, feed: &Feed) -> Result<Version> {
    let m = &entry.manifest;
    package::validate_id(&m.id)?;
    let version = Version::parse(&m.version)?;
    let source = match feed.channel {
        Channel::Official => {
            entry.repository.is_none() && entry.signature.is_none() && snapshot_tag(&entry.tag)
        }
        Channel::Community => {
            entry.signature.is_some()
                && entry
                    .repository
                    .as_deref()
                    .is_some_and(crate::online::repository)
                && crate::online::release_tag(&entry.tag)
        }
    };
    ensure!(
        version.build.is_empty()
            && source
            && entry.asset == format!("{}-{}-{}.fdplug", m.id, m.version, m.target)
            && entry.sha256.len() == 64
            && entry
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            && (42..=PACKAGE_LIMIT).contains(&entry.size),
        "无效的发布信息 / Invalid store release"
    );
    package::validate(m)?;
    Ok(version)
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
                snapshot(
                    &self.root.join("cache"),
                    self.trusted.as_ref(),
                    Channel::Official,
                )?
                .map(|v| v.0)
                .unwrap_or_default()
            } else {
                Policy::default()
            };
            if let Some(key) = author.or(self.trusted.as_ref()) {
                let path = signer_path(&self.root, key);
                if super::registry::present(&path)? {
                    let bytes = package::read_limited(package::open(&path)?, INDEX_LIMIT as u64)?;
                    let (other, _) = decode(&bytes, key, Channel::Official)?;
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

    pub(super) fn community_policy(&self) -> Policy {
        if self.community.is_none() {
            return Policy::default();
        }
        let folder = self.root.join("cache").join(COMMUNITY_FOLDER);
        match snapshot(&folder, self.community.as_ref(), Channel::Community) {
            Ok(found) => found.map(|v| v.0).unwrap_or_default(),
            Err(_) => Policy {
                invalid: true,
                ..Policy::default()
            },
        }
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

    /// The directory `channel` of `source`. A custom marketplace has only its own.
    fn feed(&self, source: &MarketSource, channel: Channel) -> Result<Option<Feed>> {
        let (key, origin, folder) = match channel {
            Channel::Official => {
                let (key, origin) = source.signer(self)?;
                (key, origin, self.market_folder(source, &key)?)
            }
            Channel::Community => {
                let Some(key) = self.community.filter(|_| !source.custom) else {
                    return Ok(None);
                };
                let folder = self.subdir("cache")?.join(COMMUNITY_FOLDER);
                super::registry::create(&folder)?;
                (key, Origin::Community, folder)
            }
        };
        let mut urls = vec![crate::online::plugin_index_url(
            &source.repository,
            channel.name(),
        )];
        if !source.custom {
            urls.extend(crate::online::plugin_index_mirrors(
                &source.repository,
                channel.name(),
            ));
        }
        Ok(Some(Feed {
            channel,
            key,
            origin,
            folder,
            urls,
        }))
    }

    fn online_catalog(
        &self,
        source: &MarketSource,
        feed: &Feed,
        policy: &Policy,
        entries: Vec<serde_json::Value>,
    ) -> Catalog {
        let mut catalog = Catalog {
            serial: Some(policy.serial),
            directory: feed.folder.clone(),
            ..Catalog::default()
        };
        let mut releases = Vec::new();
        let mut names = HashSet::new();
        for value in entries {
            let named = |key: &str| {
                value["manifest"][key]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            };
            let (id, version, target) = (named("id"), named("version"), named("target"));
            // Another system's package, including one for a system this version never heard of.
            // An entry that names no system at all is unreadable and is counted below.
            if !matches!(target.as_str(), "" | "universal") && target != package::target() {
                catalog.incompatible.push((id, version));
                continue;
            }
            let entry = serde_json::from_value::<Entry>(value)
                .map_err(anyhow::Error::from)
                .and_then(|entry| Ok((releasable(&entry, feed)?, entry)));
            let (version, entry) = match entry {
                Ok(found) => found,
                Err(_) => {
                    catalog.incompatible.push((id, version));
                    catalog.newer += 1;
                    continue;
                }
            };
            if policy.allow(&entry.manifest).is_err() || !names.insert(entry.asset.clone()) {
                continue;
            }
            let path = catalog.directory.join(format!("{}.fdplug", entry.sha256));
            let candidate = Candidate {
                manifest: entry.manifest,
                origin: feed.origin,
                path,
                release: Some(Release {
                    market: source.repository.clone(),
                    repository: entry
                        .repository
                        .unwrap_or_else(|| source.repository.clone()),
                    tag: entry.tag,
                    asset: entry.asset,
                    sha256: entry.sha256,
                    size: entry.size,
                    signature: entry.signature,
                    serial: policy.serial,
                }),
            };
            releases.push((version, candidate));
        }
        catalog.group_releases(releases);
        catalog
    }
}

impl Host {
    pub(super) fn policy_for(&self, origin: Origin) -> &Policy {
        match origin {
            Origin::Community => &self.community,
            Origin::User(key) => self.signer_policies.get(&key).unwrap_or(&self.policy),
            _ => &self.policy,
        }
    }

    fn cached_feed(&self, feed: &Feed) -> Result<Option<Catalog>> {
        let Some((policy, entries)) = snapshot(&feed.folder, Some(&feed.key), feed.channel)? else {
            return Ok(None);
        };
        let known = self.policy_for(feed.origin);
        if policy.serial < known.serial {
            return Ok(None);
        }
        known.accepts(&policy)?;
        ensure!(
            !known.invalid && known.serial == policy.serial,
            "请刷新在线目录 / Refresh the online catalog"
        );
        Ok(Some(self.store.online_catalog(
            &self.source,
            feed,
            &policy,
            entries,
        )))
    }

    fn cached_community(&self) -> Option<Catalog> {
        let feed = self.store.feed(&self.source, Channel::Community).ok()??;
        self.cached_feed(&feed).ok()?
    }

    pub(super) fn cached_market(&self) -> Result<Option<Catalog>> {
        let feed = self
            .store
            .feed(&self.source, Channel::Official)?
            .context(NO_KEY)?;
        let mut catalog = self.cached_feed(&feed)?;
        if let Some(catalog) = &mut catalog
            && let Some(community) = self.cached_community()
        {
            catalog.merge(community);
        }
        Ok(catalog)
    }

    /// Ask each address in turn. The outer error is a directory that must not be used; the inner
    /// one is no answer at all. A mirror may lag, so one that is behind only counts as no answer.
    fn read_feed(
        &self,
        feed: &Feed,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<Result<Fresh>> {
        let check = |bytes: Vec<u8>| {
            let (policy, entries) = decode(&bytes, &feed.key, feed.channel)?;
            self.policy_for(feed.origin).accepts(&policy)?;
            Ok(Fresh {
                policy,
                entries,
                bytes,
            })
        };
        let (primary, mirrors) = feed.urls.split_first().context("Missing address")?;
        let response = get(primary, INDEX_LIMIT, current);
        ensure!(current(), CANCELLED);
        let error = match response {
            Ok(bytes) => return check(bytes).map(Ok),
            Err(error) => error,
        };
        for url in mirrors {
            let response = get(url, INDEX_LIMIT, current).and_then(check);
            ensure!(current(), CANCELLED);
            if let Ok(fresh) = response {
                return Ok(Ok(fresh));
            }
        }
        Ok(Err(error))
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
        let feed = self
            .store
            .feed(&source, Channel::Official)?
            .context(NO_KEY)?;
        ensure!(current(), CANCELLED);
        let fresh = match self.read_feed(&feed, get, current)? {
            Ok(fresh) => fresh,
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
        let mut catalog = self
            .store
            .online_catalog(&source, &feed, &fresh.policy, fresh.entries);
        ensure!(current(), CANCELLED);
        if save == Some(false) {
            return Ok(catalog);
        }
        if source.custom {
            cache::save(&signer_path(&self.store.root, &feed.key), &fresh.bytes)?;
        }
        cache::save(&feed.folder.join(INDEX_FILE), &fresh.bytes)?;
        self.apply_policy(feed.origin, fresh.policy);
        if save == Some(true) {
            let raw = serde_json::to_vec(&source.custom.then_some(&source))?;
            cache::save(&self.store.root.join("marketplace.json"), &raw)?;
            self.source = source;
        }
        self.add_community(&mut catalog, get, current)?;
        Ok(catalog)
    }

    /// Only a cancelled request fails. Otherwise the official directory stands on its own.
    fn add_community(
        &mut self,
        catalog: &mut Catalog,
        get: &Get<'_>,
        current: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Some(feed) = self.store.feed(&self.source, Channel::Community)? else {
            return Ok(());
        };
        let fresh = self.read_feed(&feed, get, current);
        ensure!(current(), CANCELLED);
        match fresh {
            Ok(Ok(fresh)) => {
                let found =
                    self.store
                        .online_catalog(&self.source, &feed, &fresh.policy, fresh.entries);
                cache::save(&feed.folder.join(INDEX_FILE), &fresh.bytes)?;
                self.apply_policy(feed.origin, fresh.policy);
                catalog.merge(found);
            }
            _ => {
                catalog.community_stale = true;
                if let Some(found) = self.cached_community() {
                    catalog.merge(found);
                }
            }
        }
        Ok(())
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
        let channel = match candidate.origin {
            Origin::Community => Channel::Community,
            _ => Channel::Official,
        };
        let feed = self
            .store
            .feed(&self.source, channel)?
            .context("目录已变化，请重新选择 / Store snapshot changed")?;
        let policy = self.policy_for(feed.origin);
        policy.allow(&candidate.manifest)?;
        ensure!(
            release.market == self.source.repository
                && candidate.origin == feed.origin
                && release.serial == policy.serial,
            "目录已变化，请重新选择 / Store snapshot changed"
        );
        self.fetch_verified(candidate, release, &feed, get, current)
    }
}
