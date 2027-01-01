//! The distribution pins the default file; signed replacements need no rebuild. The writable workspace stores only
//! an explicit override; a repository can never nominate its own signing key.
use super::{
    registry::{Store, directory, present},
    trust::{self, Key, Origin},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::OnceLock};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarketSource {
    pub repository: String,
    pub custom: bool,
    pub key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    provider: String,
    repository: String,
    channel: String,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    super::package::read_limited(super::package::open(path)?, 4096)
}

fn repository(input: &str) -> Result<String> {
    const INVALID: &str =
        "请输入 GitHub 仓库地址或 owner/repo / Expected a GitHub repository or owner/repo";
    let raw = input.trim();
    let path = raw.strip_prefix("https://github.com/").unwrap_or(raw);
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/').context(INVALID)?;
    ensure!(
        (1..=39).contains(&owner.len())
            && !owner.starts_with('-')
            && !owner.ends_with('-')
            && !owner.contains("--")
            && owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && (1..=100).contains(&name.len())
            && !matches!(name, "." | "..")
            && !name.ends_with(".git")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        INVALID
    );
    Ok(path.to_owned())
}

impl MarketSource {
    pub(crate) fn custom(input: &str, key: &str) -> Result<Self> {
        let key = key.trim();
        Ok(Self {
            repository: repository(input)?,
            custom: true,
            key: if key.is_empty() {
                None
            } else {
                Some(STANDARD.encode(trust::parse_key(key)?))
            },
        })
    }

    /// The official marketplace entered by hand is still the official one, community included.
    pub(crate) fn settled(self) -> Self {
        match Self::official() {
            Ok(official)
                if self.key.is_none()
                    && official.repository.eq_ignore_ascii_case(&self.repository) =>
            {
                official
            }
            _ => self,
        }
    }

    pub(super) fn verify(bytes: &[u8], key: &Key) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Signed {
            payload: String,
            signature: String,
        }
        use sha2::{Digest, Sha256};
        // A distribution may ship the exact reviewed file without holding a
        // signing key. Any replacement must be signed by the pinned authority.
        if format!("{:x}", Sha256::digest(bytes)) == env!("MARKET_DEFAULT_SHA256") {
            return Self::parse_default(bytes);
        }
        let signed: Signed = serde_json::from_slice(bytes)?;
        let payload = STANDARD.decode(signed.payload)?;
        VerifyingKey::from_bytes(key)?.verify_strict(
            &payload,
            &Signature::from_slice(&STANDARD.decode(signed.signature)?)?,
        )?;
        Self::parse_default(&payload)
    }

    fn parse_default(bytes: &[u8]) -> Result<Self> {
        let cfg: Defaults = serde_json::from_slice(bytes)?;
        ensure!(
            cfg.provider == "github" && cfg.channel == "plugin-store-v3",
            "Unsupported market protocol"
        );
        Ok(Self {
            repository: repository(&cfg.repository)?,
            ..Self::default()
        })
    }

    pub(crate) fn official() -> Result<Self> {
        static DEFAULT: OnceLock<Result<MarketSource, String>> = OnceLock::new();
        DEFAULT
            .get_or_init(|| Self::load_default().map_err(|e| format!("{e:#}")))
            .clone()
            .map_err(anyhow::Error::msg)
    }

    fn load_default() -> Result<Self> {
        let key = super::official_key()?;
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("Missing application directory")?;
        #[cfg(target_os = "macos")]
        let dir = dir.parent().context("Missing Contents")?.join("Resources");
        let path = dir.join("marketplace.json");
        #[cfg(any(test, debug_assertions))]
        let path = if present(&path)? {
            path
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/marketplace.json")
        };
        Self::verify(
            &read(&path).context("未找到官方市场配置 / Missing marketplace.json")?,
            &key,
        )
        .context("官方市场配置校验失败 / Invalid marketplace.json")
    }

    pub(super) fn signer(&self, store: &Store) -> Result<(Key, Origin)> {
        ensure!(
            repository(&self.repository)? == self.repository,
            "Invalid repository"
        );
        if let Some(value) = &self.key {
            let key = trust::parse_key(value)?;
            ensure!(
                self.custom && store.local.keys.contains(&key),
                "请先在「开发者与信任」确认签名公钥 / Confirm the signing key in Developer & trust first"
            );
            store.trust_current()?;
            Ok((key, Origin::User(key)))
        } else {
            Ok((
                store
                    .trusted
                    .context("未配置市场公钥 / Missing market key")?,
                Origin::Official,
            ))
        }
    }
}

impl Store {
    pub(super) fn selected_source(&self) -> Result<MarketSource> {
        let path = self.root.join("marketplace.json");
        if present(&path)? {
            directory(&self.root)?;
            let choice: Option<MarketSource> = serde_json::from_slice(&read(&path)?)?;
            if let Some(choice) = choice {
                ensure!(choice.custom, "Invalid override");
                return Ok(MarketSource::custom(
                    &choice.repository,
                    choice.key.as_deref().unwrap_or_default(),
                )?
                .settled());
            }
        }
        MarketSource::official()
    }
}
