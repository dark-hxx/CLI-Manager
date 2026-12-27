//! Public download coordinates, never device credentials. A release index is
//! informational: it cannot silently replace the user's pinned ZIP digest.
use super::*;
use serde::{Deserialize, Serialize};
use url::Url;

pub(crate) const SETTINGS: &str = "core-source.json";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub repository: String,
    pub version: String,
    pub url: String,
    pub digest: String,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            repository: REPOSITORY.into(),
            version: CURRENT.into(),
            url: String::new(),
            digest: String::new(),
        }
    }
}

pub(crate) fn valid_version(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.as_bytes()[0].is_ascii_alphanumeric()
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        && !v.contains("..")
        && !v.ends_with('.')
        && !matches!(
            v.split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM0"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT0"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

fn part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 180
        && !s.starts_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

impl Source {
    pub fn read(path: &Path) -> Result<Self> {
        if !exists(path)? {
            return Ok(Self::default());
        }
        let source: Self = serde_json::from_reader(locked(path, 4096)?)?;
        source.validate()?;
        Ok(source)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().context("No storage")?)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }

    pub fn valid_repository(repo: &str) -> bool {
        repo.len() <= 100
            && repo
                .split_once('/')
                .is_some_and(|(a, b)| part(a) && part(b))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            Self::valid_repository(&self.repository),
            "仓库应为 owner/repo / Enter owner/repo"
        );
        ensure!(
            valid_version(&self.version),
            "版本号无效 / Invalid release version"
        );
        ensure!(
            self.version != PREVIOUS && self.version != LOCAL_BUILD,
            "此旧版仅可作为升级来源 / Legacy build is upgrade-only"
        );
        self.github_asset()?;
        if self.version == CURRENT {
            ensure!(
                self.digest.is_empty() || self.digest == release::SHA256,
                "官方版本校验值固定，自编译请用独立版本号 / Use a distinct version for a fork"
            );
        } else {
            ensure!(
                self.digest.len() == 64 && self.digest.bytes().all(|b| b.is_ascii_hexdigit()),
                "请填写可信来源的 ZIP SHA-256 / Enter a trusted ZIP SHA-256"
            );
        }
        Ok(())
    }

    pub fn hash(&self) -> &str {
        if self.version == CURRENT {
            release::SHA256
        } else {
            &self.digest
        }
    }

    // Only accept an explicit drive path, never UNC/device paths or streams.
    // Opening the ZIP requires a separately confirmed install/update.
    pub fn local_zip(&self) -> Result<Option<&Path>> {
        let path = Path::new(&self.url);
        let bytes = self.url.as_bytes();
        if !path.has_root() && bytes.get(1) != Some(&b':') {
            return Ok(None);
        }
        ensure!(
            bytes.len() <= 320
                && path.is_absolute()
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && !self.url[2..].contains([':', '*', '?', '"', '<', '>', '|'])
                && !self.url.split(['\\', '/']).any(|s| s.ends_with(['.', ' ']))
                && self.url.to_ascii_lowercase().ends_with(".zip")
                && crate::clean(&self.url, 324) == self.url,
            "请使用本机 ZIP 的绝对路径 / Expected a local ZIP path"
        );
        Ok(Some(path))
    }

    // A pasted GitHub asset remains on the proxy-aware host path. Other HTTPS
    // endpoints are fetched by the plugin, without forwarding host credentials.
    pub fn github_asset(&self) -> Result<Option<(String, String)>> {
        if self.url.is_empty() {
            return Ok(Some((
                format!("core-{}", self.version),
                format!("tap-code-core-{}-windows-x64.zip", self.version),
            )));
        }
        if self.local_zip()?.is_some() {
            return Ok(None);
        }
        let invalid = "需公开 HTTPS ZIP 直链，不含凭据、查询或片段 / Public HTTPS ZIP URL only";
        ensure!(
            self.url.len() <= 320
                && self.url.starts_with("https://")
                && self.url.bytes().all(|c| c.is_ascii_graphic())
                && !self.url.contains(['\\', '@', '?', '#']),
            invalid
        );
        let u = Url::parse(&self.url).context(invalid)?;
        ensure!(
            u.as_str() == self.url
                && u.path().to_ascii_lowercase().ends_with(".zip")
                && u.domain()
                    .is_some_and(|host| host.contains('.') && !host.ends_with(".localhost")),
            invalid
        );
        if u.domain() != Some("github.com") {
            return Ok(None);
        }
        let prefix = format!("/{}/releases/download/", self.repository);
        let (tag, name) = u
            .path()
            .strip_prefix(&prefix)
            .and_then(|v| v.split_once('/'))
            .context("GitHub 下载地址须匹配仓库 / GitHub asset must match repository")?;
        ensure!(u.port().is_none() && part(tag) && part(name), invalid);
        Ok(Some((tag.into(), name.into())))
    }

    pub(super) fn download(&self) -> Result<tempfile::NamedTempFile> {
        self.validate()?;
        ensure!(
            self.local_zip()?.is_none() && self.github_asset()?.is_none(),
            "Use GitHub transport"
        );
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(220))
            .build()?;
        let response = client
            .get(&self.url)
            .send()
            .context("HTTPS 直连失败 / HTTPS download failed")?;
        const MAX: u64 = 128 << 20;
        ensure!(
            response.status() == reqwest::StatusCode::OK
                && response.content_length().is_none_or(|n| n <= MAX),
            "直链无效、重定向或超过 128 MiB / Invalid, redirected or oversized ZIP"
        );
        let mut tmp = tempfile::NamedTempFile::new()?;
        let n = std::io::copy(&mut response.take(MAX + 1), &mut tmp)?;
        ensure!(n > 0 && n <= MAX, "Invalid ZIP size");
        tmp.flush()?;
        Ok(tmp)
    }
}

#[test]
fn release_source_is_explicit_bounded_and_persistent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join(SETTINGS);
    let mut src = Source::read(&file)?;
    for bad in [
        "..", "../evil", "CON", "lPt2.foo", "x.", "v/2", "foo:abc", "a\r\n",
    ] {
        assert!(!valid_version(bad));
    }
    src.repository = "GAMPA228/tapcode".into();
    src.version = "pre-0.0.4-fardock.82a5e71".into();
    assert!(src.save(&file).is_err());
    src.digest = "a".repeat(64);
    src.url = "https://github.com/GAMPA228/tapcode/releases/download/nightly/custom.zip".into();
    src.save(&file)?;
    assert_eq!(Source::read(&file)?, src);
    assert_eq!(
        src.github_asset()?,
        Some(("nightly".into(), "custom.zip".into()))
    );
    src.url = "https://downloads.example.org/core.zip".into();
    assert!(src.github_asset()?.is_none());
    for bad in [
        "http://host.org/x.zip",
        "file:///C:/x.zip",
        "https://foo@public.org/x.zip",
        "https://foo.org/a.zip?token=secret",
        "https://127.0.0.1/a.zip",
        "https://github.com/other/repo/releases/download/t/a.zip",
    ] {
        src.url = bad.into();
        assert!(src.save(&file).is_err());
    }
    assert_eq!(Source::read(&file)?.version, src.version);
    Ok(())
}

#[test]
fn offline_source_is_not_a_download() -> Result<()> {
    let mut s = Source {
        url: r"F:\本机 包\core.zip".into(),
        ..Source::default()
    };
    s.validate()?;
    assert!(s.local_zip()?.is_some() && s.github_asset()?.is_none());
    for bad in [
        r"\\server\share\x.zip",
        r"\\?\C:\temp\x.zip",
        r"C:\dir\..\x.zip",
        r"C:x.zip",
        r"C:\x:ads.zip",
        r"C:\core.exe",
    ] {
        s.url = bad.into();
        assert!(s.validate().is_err(), "{bad}");
    }
    Ok(())
}
