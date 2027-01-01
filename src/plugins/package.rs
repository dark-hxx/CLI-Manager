//! v1 插件包：签名覆盖原始清单字节，清单精确列出每份载荷及其 SHA-256。
//! 安装与启动均重新检查磁盘文件，不从插件清单或注册表接受新的信任根。
mod archive;
pub(super) mod details;
mod executable;
#[cfg(test)]
mod tests;

use super::{
    Kind, Manifest,
    trust::{Key, LocalTrust, Origin},
};
use crate::{files::text_buffer::identity, local_fs::local_drive_metadata};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    fs::{self, File},
    io::{Read, Seek},
    path::Path,
};

pub(super) use archive::unpack;

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
pub(super) const MANIFEST: &str = "manifest.json";
const SIGNATURE: &str = "signature.json";

pub(super) fn unique_strings<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Files;
    impl<'de> Visitor<'de> for Files {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("unique plugin keys")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut entries: M) -> Result<Self::Value, M::Error> {
            let mut files = BTreeMap::new();
            while let Some((path, hash)) = entries.next_entry()? {
                if files.len() >= MAX_ENTRIES || files.insert(path, hash).is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate or excessive plugin keys",
                    ));
                }
            }
            Ok(files)
        }
    }
    d.deserialize_map(Files)
}

fn safe_part(part: &str) -> bool {
    if part.is_empty()
        || part.len() > 64
        || part.ends_with('.')
        || !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return false;
    }
    let name = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(name.as_str(), "AUX" | "CON" | "PRN" | "NUL")
        && !(name.len() == 4
            && (name.starts_with("COM") || name.starts_with("LPT"))
            && name.as_bytes()[3].is_ascii_digit())
}

pub(super) fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.len() <= 96
            && id.contains('.')
            && id
                .split('.')
                .all(|part| safe_part(part) && part.as_bytes()[0].is_ascii_alphanumeric())
            && !id.bytes().any(|b| b.is_ascii_uppercase()),
        "插件 ID 无效"
    );
    Ok(())
}

fn safe_path(path: &str) -> bool {
    path.len() <= 180 && path.split('/').count() <= 12 && path.split('/').all(safe_part)
}

pub(super) fn target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        _ => "",
    }
}

// 禁止同名文件、文件与目录碰撞、大小写别名（含中间目录），各平台规则一致。
fn expected(m: &Manifest, signed: bool) -> Result<HashSet<&str>> {
    let mut dirs = HashSet::new();
    let mut names = HashMap::new();
    names.insert(MANIFEST.to_owned(), MANIFEST);
    names.insert(SIGNATURE.to_owned(), SIGNATURE);
    for path in m.files.keys() {
        ensure!(safe_path(path), "插件包路径不安全");
        for (offset, _) in path.match_indices('/') {
            let dir = &path[..offset];
            if dirs.insert(dir) {
                ensure!(
                    names.insert(dir.to_ascii_lowercase(), dir).is_none(),
                    "插件目录名冲突"
                );
            }
        }
        ensure!(
            names
                .insert(path.to_ascii_lowercase(), path.as_str())
                .is_none(),
            "插件文件名冲突"
        );
        ensure!(names.len() <= MAX_ENTRIES + 1, "插件包文件过多");
    }
    if !signed {
        names.remove(SIGNATURE);
    }
    ensure!(names.len() <= MAX_ENTRIES, "插件包文件过多");
    Ok(names.into_values().collect())
}

pub(super) fn validate(m: &Manifest) -> Result<()> {
    validate_stored(m)?;
    m.compatible()
}

pub(super) fn validate_stored(m: &Manifest) -> Result<()> {
    validate_id(&m.id)?;
    m.contributes.validate(m.kind)?;
    m.meta.validate()?;
    let screenshot = &m.meta.screenshot;
    ensure!(
        screenshot.is_empty() || (screenshot.ends_with(".png") && m.files.contains_key(screenshot)),
        "截图必须是清单中的 PNG / Invalid screenshot"
    );
    ensure!(
        !m.name.trim().is_empty()
            && m.name.len() <= 192
            && m.description.len() <= 2048
            && !m
                .name
                .chars()
                .chain(m.description.chars())
                .any(|c| c.is_control()
                    || matches!(c,
            '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "插件名称或说明无效"
    );
    ensure!(
        m.version.len() <= 64 && Version::parse(&m.version).is_ok(),
        "插件版本无效"
    );
    m.validate_declarations()?;
    m.validate_presentation()?;
    let native = matches!(m.kind, Kind::Native);
    ensure!(
        (!native && m.target == "universal") || (!m.target.is_empty() && m.target == target()),
        "插件与本机平台不兼容"
    );
    ensure!(m.files.contains_key(&m.entry), "插件缺失入口");
    if native {
        ensure!(
            m.entry.starts_with("bin/") && (!cfg!(windows) || m.entry.ends_with(".exe")),
            "原生插件入口无效"
        );
    } else {
        ensure!(m.entry.ends_with(".json"), "非原生插件入口必须是 JSON");
    }
    ensure!(
        m.files.values().all(|v| v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))),
        "无效的 SHA-256 校验值"
    );
    expected(m, native)?;
    Ok(())
}

pub(super) fn open(path: &Path) -> Result<File> {
    ensure!(
        local_drive_metadata(path).is_some_and(|m| m.is_file()),
        "插件文件不是本地普通文件，或路径包含链接"
    );
    let mut opts = File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && !crate::files::is_link(&meta)
            && !identity(&file)?.1
            && meta.len() <= MAX_BYTES,
        "插件文件过大或包含链接"
    );
    Ok(file)
}

pub(super) fn read_limited(file: File, max: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "插件文件过大");
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    signature: String,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Trust<'a> {
    pub official: Option<&'a Key>,
    pub community: Option<&'a Key>,
    pub local: Option<&'a LocalTrust>,
}

fn check_signature(dir: &Path, raw: &[u8], kind: Kind, trust: Trust<'_>) -> Result<Origin> {
    let path = dir.join(SIGNATURE);
    if let Err(error) = fs::symlink_metadata(&path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
        if kind != Kind::Native {
            return Ok(Origin::UnsignedData);
        }
        ensure!(
            trust
                .local
                .is_some_and(|l| l.developer || super::bundled::formerly_bundled_bytes(raw)),
            "未签名原生插件仅限本地开发，请在「本地安装 → 开发者与信任」中设置 / Unsigned native plugin: see Local install → Developer & trust"
        );
        return Ok(Origin::Developer);
    }
    let proof: Proof = serde_json::from_slice(&read_limited(open(&path)?, 4096)?)
        .context("签名格式无效 / Invalid signature format")?;
    let signature = Signature::from_slice(&STANDARD.decode(proof.signature)?)?;
    let valid = |bytes: &Key| {
        VerifyingKey::from_bytes(bytes).is_ok_and(|key| key.verify_strict(raw, &signature).is_ok())
    };
    if trust.official.is_some_and(valid) {
        return Ok(Origin::Official);
    }
    if trust.community.is_some_and(valid) {
        return Ok(Origin::Community);
    }
    if let Some(key) = trust.local.and_then(|l| l.keys.iter().find(|k| valid(k))) {
        return Ok(Origin::User(*key));
    }
    anyhow::bail!("签名无效或公钥不受信任 / Invalid signature or untrusted key")
}

fn inspect_tree(
    dir: &Path,
    prefix: &str,
    expected: &mut HashSet<&str>,
    m: &Manifest,
) -> Result<()> {
    let folder = dir.join(prefix);
    ensure!(
        local_drive_metadata(&folder).is_some_and(|a| a.is_dir()),
        "插件目录无效"
    );
    for item in fs::read_dir(folder)? {
        let item = item?;
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("插件路径无效"))?;
        ensure!(safe_part(&name), "插件目录存在非法名称");
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        ensure!(expected.remove(path.as_str()), "插件存在未声明的文件或目录");
        let meta = local_drive_metadata(&item.path()).context("插件目录包含链接")?;
        if meta.is_dir() {
            inspect_tree(dir, &path, expected, m)?;
        } else {
            ensure!(
                meta.is_file()
                    && (m.files.contains_key(&path) || path == MANIFEST || path == SIGNATURE),
                "插件目录结构不符"
            );
        }
    }
    Ok(())
}

pub(super) fn verify(dir: &Path, trusted: Trust<'_>) -> Result<(Manifest, Origin)> {
    verify_inner(dir, trusted, false)
}

fn verify_inner(dir: &Path, trusted: Trust<'_>, installing: bool) -> Result<(Manifest, Origin)> {
    let raw = read_limited(open(&dir.join(MANIFEST))?, 256 * 1024)?;
    let manifest: Manifest = serde_json::from_slice(&raw).context("插件清单格式错误")?;
    if installing {
        validate(&manifest)?;
    } else {
        validate_stored(&manifest)?;
    }
    let origin = check_signature(dir, &raw, manifest.kind, trusted)?;
    let signed = matches!(
        origin,
        Origin::Official | Origin::Community | Origin::User(_)
    );
    let mut paths = expected(&manifest, signed)?;
    inspect_tree(dir, "", &mut paths, &manifest)?;
    ensure!(paths.is_empty(), "插件文件缺失");
    let mut remaining = MAX_BYTES;
    let mut buffer = [0u8; 32 * 1024];
    for (name, hash) in &manifest.files {
        let mut file = open(&dir.join(name))?;
        let mut sha = Sha256::new();
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(count as u64)
                .context("插件解压总量超限")?;
            sha.update(&buffer[..count]);
        }
        ensure!(
            format!("{:x}", sha.finalize()) == *hash,
            "插件文件损坏或 SHA-256 校验失败"
        );
        if name == &manifest.entry {
            file.rewind()?;
            if matches!(manifest.kind, Kind::Native) {
                executable::verify(&mut file, installing)?;
            } else {
                let entry: serde_json::Value =
                    serde_json::from_slice(&read_limited(file, 1024 * 1024)?)?;
                ensure!(entry.is_object(), "插件入口应为 JSON 对象");
            }
        }
    }
    Ok((manifest, origin))
}
