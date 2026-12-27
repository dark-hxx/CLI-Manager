//! GitHub is used only for discovery and transport. Neither release metadata nor
//! a checksum delivered along with an archive is a trust anchor.
use super::*;
pub(crate) const CURRENT: &str = "pre-0.0.4";
pub(crate) const PREVIOUS: &str = "pre-0.0.3";
pub(super) const SHA256: &str = "43a0b26cf5514e1d7811247fae28207207a198a7580227b54d70a8679e2224ee";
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
