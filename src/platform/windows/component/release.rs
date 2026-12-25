//! GitHub is used only for discovery and transport. Neither release metadata nor
//! the checksum served alongside an archive can extend this build's allowlist.
use super::*;
use crate::platform::curl::{option, system_curl};
use serde_json::Value;
use std::io::Write;
use zeroize::Zeroizing;

pub(super) const CURRENT: &str = "pre-0.0.4";
pub(super) const PREVIOUS: &str = "pre-0.0.3";
const INDEX: &str = "https://api.github.com/repos/tapaixx/tapcode/releases?per_page=20";
const ASSET: &str = "https://github.com/tapaixx/tapcode/releases/download/core-pre-0.0.4/tap-code-core-pre-0.0.4-windows-x64.zip";
const SHA256: &str = "43a0b26cf5514e1d7811247fae28207207a198a7580227b54d70a8679e2224ee";
const FAILED: &str = "无法下载官方发布，请检查网络或全局代理 / Check network or global proxy";

fn fetch(proxy: &MarketProxy, asset: bool) -> Result<File> {
    let mut cmd = system_curl()?;
    let root = Path::new(cmd.get_program())
        .parent()
        .and_then(Path::parent)
        .context(FAILED)?
        .to_owned();
    cmd.env_clear().env("SystemRoot", root);
    let mut config = Zeroizing::new(String::new());
    if let Some((address, bypass)) = proxy.resolve()? {
        option(&mut config, "proxy", &address)?;
        option(&mut config, "noproxy", &bypass)?;
    } else {
        for key in ["HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
    }
    let mut file = tempfile::tempfile()?;
    let mut child = cmd
        .args([
            "-q",
            "--silent",
            "--fail",
            "--globoff",
            "--user-agent",
            "CLI-Manager",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--location",
            "--max-redirs",
            "3",
            "--connect-timeout",
            "12",
            "--max-time",
            if asset { "240" } else { "25" },
            "--max-filesize",
            if asset { "86702963" } else { "4194304" },
            "--config",
            "-",
            if asset { ASSET } else { INDEX },
        ])
        .stdin(Stdio::piped())
        .stdout(file.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context(FAILED)?;
    let send = child
        .stdin
        .take()
        .context(FAILED)?
        .write_all(config.as_bytes());
    drop(config);
    let status = child.wait().context(FAILED)?;
    ensure!(status.success() && send.is_ok(), FAILED);
    std::io::Seek::rewind(&mut file)?;
    Ok(file)
}

fn latest(rows: &Value) -> Result<&str> {
    rows.as_array()
        .context("Invalid GitHub response")?
        .iter()
        .filter(|r| r["draft"] == false)
        .find_map(|r| {
            let version = r["tag_name"].as_str()?.strip_prefix("core-")?;
            let number = version.strip_prefix("pre-").unwrap_or(version);
            if version.len() > 32
                || number.split('.').count() != 3
                || !number.split('.').all(|part| part.parse::<u32>().is_ok())
            {
                return None;
            }
            let name = format!("tap-code-core-{version}-windows-x64.zip");
            r["assets"]
                .as_array()?
                .iter()
                .any(|a| a["name"] == name)
                .then_some(version)
        })
        .context("未找到官方 Windows Core / No Windows Core release")
}

pub(crate) fn check_update(proxy: &MarketProxy) -> Result<String> {
    let rows: Value = serde_json::from_reader(fetch(proxy, false)?.take(4 << 20))?;
    let remote = latest(&rows)?;
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("No LOCALAPPDATA")?)
        .join("tap-code");
    let message = match deployment::version(&local)? {
        Some(CURRENT) => "已是本版支持的最新内核 / Current supported build",
        Some(PREVIOUS) => "可停服后更新 / Stop Core to update",
        None => "尚未安装 / Not installed",
        _ => bail!("请用官方工具管理此版本 / Use official tools"),
    };
    let notice = if remote == CURRENT {
        ""
    } else {
        " · 其他版本请用官方工具 / Other builds require official tools"
    };
    Ok(format!(
        "{message} · GitHub {remote} · 已核验 / Verified {CURRENT}{notice}"
    ))
}

pub(super) fn extract(
    proxy: &MarketProxy,
    target: &Path,
    report: &dyn Fn(&'static str),
) -> Result<()> {
    report("download");
    let mut file = fetch(proxy, true)?;
    report("verify_download");
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    ensure!(
        format!("{:x}", sha.finalize()) == SHA256,
        "官方包 SHA-256 不符 / Archive digest mismatch"
    );
    let mut zip = zip::ZipArchive::new(file)?;
    ensure!(zip.len() <= 1024, "Too many archive entries");
    let mut size = 0u64;
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        size = size.saturating_add(entry.size());
        ensure!(
            size <= 200 << 20
                && !entry.is_symlink()
                && !entry.name().contains([':', '\\'])
                && entry
                    .enclosed_name()
                    .is_some_and(|p| p.starts_with("tap-code")),
            "Invalid component archive"
        );
    }
    zip.extract(target)?;
    Ok(())
}

#[test]
fn only_windows_core_releases_are_offered() {
    use serde_json::json;
    let rows = json!([
        {"draft":false,"tag_name":"app-pre-0.0.5","assets":[]},
        {"draft":true,"tag_name":"core-pre-0.0.6","assets":[{"name":"tap-code-core-pre-0.0.6-windows-x64.zip"}]},
        {"draft":false,"tag_name":"core-pre-0.0.4","assets":[{"name":"tap-code-core-pre-0.0.4-windows-x64.zip"}]}
    ]);
    assert_eq!(latest(&rows).unwrap(), CURRENT);
    assert!(latest(&json!([])).is_err());
}
