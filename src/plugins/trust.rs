//! Local trust is explicitly managed by the workspace owner, never supplied by a package.
//! A registry pin records what was approved, not permission to run it.
use super::registry::Store;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
};
use tempfile::NamedTempFile;

pub(crate) type Key = [u8; 32];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Origin {
    #[default]
    Legacy,
    Official,
    /// 列在社区目录里，由作者自己发布。源码没有经过官方审核。
    Community,
    User(Key),
    Developer,
    UnsignedData,
}

/// 2026-12 之前签署官方插件的公钥。只用来认出并清理旧安装，不再授权任何新的包。
pub(crate) const RETIRED_OFFICIAL: &str = "jHfxz7d7wBbsNvPIp9shAhtL+1ClcmNKYUwvNueMtKs=";

impl Origin {
    pub(super) fn matches(self, actual: Self) -> bool {
        self == actual
            || (self == Self::Legacy && matches!(actual, Self::Official | Self::UnsignedData))
    }
    pub(super) fn legacy(&self) -> bool {
        *self == Self::Legacy
    }
}

/// 能否用 `new` 来源的版本更新已安装的 `old`。来源必须相同，只有随程序附带的数据插件和
/// 以前附带的原生插件例外：它们没有签名，可以换成官方签名的版本。
pub(super) fn succeeds(old: &super::Manifest, origin: Origin, new: Origin) -> bool {
    use super::bundled;
    let unsigned = match origin {
        Origin::UnsignedData => bundled::includes(&old.id),
        Origin::Developer => bundled::formerly_bundled(old),
        _ => false,
    };
    origin.matches(new) || (unsigned && new == Origin::Official)
}

pub(crate) fn fingerprint(key: &Key) -> String {
    let digest = format!("{:X}", Sha256::digest(key));
    format!("SHA256 · {}", &digest[..24])
}

pub(crate) fn parse_key(text: &str) -> Result<Key> {
    let text = text.trim();
    let error = "需要 Base64 格式的 Ed25519 公钥 / Expected a Base64 Ed25519 public key";
    ensure!(text.len() == 44, error);
    let key: Key = STANDARD
        .decode(text)
        .context(error)?
        .try_into()
        .ok()
        .context(error)?;
    validate_key(&key)?;
    Ok(key)
}

fn validate_key(key: &Key) -> Result<()> {
    ensure!(
        VerifyingKey::from_bytes(key).is_ok_and(|k| !k.is_weak()),
        "无效的公钥 / Invalid public key"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Developer(bool),
    Add(Key),
    Remove(Key),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LocalTrust {
    pub developer: bool,
    pub keys: Vec<Key>,
}

impl LocalTrust {
    pub(super) fn allow(&self, origin: Origin, manifest: &super::Manifest) -> Result<()> {
        match origin {
            Origin::Developer => ensure!(
                self.developer || super::bundled::formerly_bundled(manifest),
                "未签名原生插件需要开启开发者模式 / Unsigned native plugin requires developer mode"
            ),
            Origin::User(key) => ensure!(
                self.keys.contains(&key),
                "签名公钥已不受信任 / Signing key no longer trusted"
            ),
            _ => {}
        }
        Ok(())
    }
    fn validate(&self, builtin: [Option<Key>; 2]) -> Result<()> {
        ensure!(
            self.keys.len() <= 16,
            "最多信任 16 个公钥 / Limit of 16 trusted keys"
        );
        for (i, key) in self.keys.iter().enumerate() {
            validate_key(key)?;
            ensure!(
                !builtin.contains(&Some(*key)) && !self.keys[..i].contains(key),
                "公钥已受信任 / Key already trusted"
            );
        }
        Ok(())
    }
}

impl Store {
    pub(super) fn load_trust(&self) -> Result<LocalTrust> {
        use super::registry::{directory, present};
        use crate::{files::text_buffer::identity, local_fs::local_drive_metadata};
        if !present(&self.root)? {
            return Ok(LocalTrust::default());
        }
        directory(&self.root)?;
        let path = self.root.join("trust.json");
        if !present(&path)? {
            return Ok(LocalTrust::default());
        }
        let error = "插件信任配置无效 / Invalid plugin trust settings";
        ensure!(
            local_drive_metadata(&path).is_some_and(|m| m.is_file() && m.len() <= 8192),
            error
        );
        let file = File::open(path)?;
        ensure!(!identity(&file)?.1, error);
        let mut bytes = Vec::new();
        file.take(8193).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 8192, error);
        let local: LocalTrust = serde_json::from_slice(&bytes).context(error)?;
        local.validate([self.trusted, self.community])?;
        Ok(local)
    }
    pub(super) fn trust_current(&self) -> Result<()> {
        ensure!(
            self.load_trust()? == self.local,
            "信任配置已变化，请刷新 / Trust changed; refresh first"
        );
        Ok(())
    }
    pub(super) fn change_trust(
        &mut self,
        change: Change,
        registry: &mut super::registry::Registry,
    ) -> Result<()> {
        let mut next = self.local.clone();
        match change {
            Change::Developer(enabled) => next.developer = enabled,
            Change::Add(key) => next.keys.push(key),
            Change::Remove(key) => {
                ensure!(next.keys.contains(&key), "未找到该公钥 / Key not found");
                next.keys.retain(|v| *v != key);
            }
        }
        next.validate([self.trusted, self.community])?;
        self.subdir("staging")?;
        self.trust_current()?;
        let mut file = NamedTempFile::new_in(&self.root)?;
        file.write_all(&serde_json::to_vec(&next)?)?;
        file.as_file().sync_all()?;
        // Disable first. A failed write must never restore execution on a later grant.
        let mut disabled = registry.clone();
        for record in &mut disabled.records {
            if next.allow(record.origin, &record.manifest).is_err() {
                record.enabled = false;
            }
        }
        if disabled != *registry {
            self.commit(registry, disabled)?;
        }
        self.trust_current()?;
        file.persist(self.root.join("trust.json"))?;
        self.local = next;
        Ok(())
    }
}
