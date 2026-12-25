//! GitHub is used only for discovery and transport. Neither release metadata nor
//! a checksum delivered along with an archive is a trust anchor.
use super::*;
use serde_json::Value;
pub(crate) const CURRENT: &str = "pre-0.0.4";
pub(crate) const PREVIOUS: &str = "pre-0.0.3";
pub(super) const SHA256: &str = "43a0b26cf5514e1d7811247fae28207207a198a7580227b54d70a8679e2224ee";
fn latest(rows: &Value) -> Result<&str> {
    rows.as_array()
        .context("Invalid GitHub response")?
        .iter()
        .filter(|r| r["draft"] == false)
        .find_map(|r| {
            let version = r["tag_name"].as_str()?.strip_prefix("core-")?;
            if !valid_version(version) {
                return None;
            }
            let name = format!("tap-code-core-{version}-windows-x64.zip");
            r["assets"]
                .as_array()?
                .iter()
                .any(|a| a["name"] == name)
                .then_some(version)
        })
        .context("未找到 Windows x64 内核包 / No Windows Core release")
}

pub(super) fn check_update(file: File, local: &Path, source: &Source) -> Result<String> {
    let rows: Value = serde_json::from_reader(file.take(4 << 20))?;
    let remote = latest(&rows)?;
    let installed = match version(&local.join("tap-code")) {
        Ok(Some(v)) => v,
        Ok(None) => "未安装 / None".into(),
        Err(_) => "未核验 / Unknown".into(),
    };
    Ok(format!(
        "GitHub {remote} · 本机 / Local {installed} · 目标 / Target {} · {}",
        source.version, source.repository
    ))
}

pub(super) fn extract(mut file: File, target: &Path, digest: &str) -> Result<()> {
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    ensure!(
        format!("{:x}", sha.finalize()) == digest,
        "内核包 SHA-256 不符 / Archive digest mismatch"
    );
    let mut zip = zip::ZipArchive::new(file)?;
    ensure!(zip.len() <= 1024, "Too many archive entries");
    let mut size = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        size = size.saturating_add(entry.size());
        ensure!(
            size <= 200 << 20
                && !entry.is_symlink()
                && entry
                    .name()
                    .split('/')
                    .all(|s| !s.ends_with(['.', ' ']) && !s.chars().any(char::is_control))
                && !entry.name().contains([':', '\\'])
                && entry
                    .enclosed_name()
                    .is_some_and(|p| p.starts_with("tap-code")),
            "Invalid component archive"
        );
        let path = target.join(entry.enclosed_name().context("Invalid ZIP entry")?);
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        fs::create_dir_all(path.parent().context("Missing parent")?)?;
        let mut out = File::create_new(path)?;
        let expected = entry.size();
        let n = std::io::copy(&mut (&mut entry).take(expected + 1), &mut out)?;
        ensure!(n == expected, "ZIP size mismatch");
    }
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
