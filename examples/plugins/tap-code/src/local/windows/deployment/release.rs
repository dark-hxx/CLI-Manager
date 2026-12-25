//! GitHub is used only for discovery and transport. Neither release metadata nor
//! the checksum served alongside an archive can extend this build's allowlist.
use super::*;
use serde_json::Value;
pub(crate) const CURRENT: &str = "pre-0.0.4";
pub(crate) const PREVIOUS: &str = "pre-0.0.3";
const SHA256: &str = "43a0b26cf5514e1d7811247fae28207207a198a7580227b54d70a8679e2224ee";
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

pub(super) fn check_update(file: File, local: &Path) -> Result<String> {
    let rows: Value = serde_json::from_reader(file.take(4 << 20))?;
    let remote = latest(&rows)?;
    let message = match version(&local.join("tap-code")) {
        Ok(Some(CURRENT)) => "已是本版支持的最新内核 / Current supported build",
        Ok(Some(PREVIOUS)) => "可停服后更新 / Stop Core to update",
        Ok(None) => "尚未安装 / Not installed",
        _ => "本地版本不在插件支持范围，不会覆盖 / Unsupported local build; left unchanged",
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

pub(super) fn extract(mut file: File, target: &Path) -> Result<()> {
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
