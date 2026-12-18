use std::path::{Path, PathBuf};

// UI comparisons must not access arbitrary paths supplied by transcript data.
// This is not an authorization check. File access still validates every component.
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    fn alias(path: &Path) -> &Path {
        if path.starts_with("/private/var") || path.starts_with("/private/tmp") {
            path.strip_prefix("/private").unwrap_or(path)
        } else if path.starts_with("/var") || path.starts_with("/tmp") {
            path.strip_prefix("/").unwrap_or(path)
        } else {
            path
        }
    }
    a == b || (a.is_absolute() && b.is_absolute() && alias(a) == alias(b))
}

// Finder and tempfile may give us /var or /tmp rather than /private/... .
pub(crate) fn physical(path: &Path) -> Option<PathBuf> {
    ["/var", "/tmp"].into_iter().find_map(|alias| {
        let suffix = path.strip_prefix(alias).ok()?;
        let base = Path::new("/private").join(&alias[1..]);
        (Path::new(alias).canonicalize().ok()? == base).then(|| base.join(suffix))
    })
}

// Finder launches do not necessarily inherit the interactive shell's PATH.
pub(crate) const GIT_FALLBACK: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];

pub(crate) fn default_data_dir() -> anyhow::Result<std::path::PathBuf> {
    let root = dirs::data_dir()
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| anyhow::anyhow!("Missing macOS Application Support directory"))?;
    Ok(root.join("CLI-Manager-GPUI"))
}

#[test]
fn workspace_is_outside_the_bundle_and_separate_from_tauri() -> anyhow::Result<()> {
    assert_eq!(
        default_data_dir()?,
        dirs::home_dir()
            .unwrap()
            .join("Library/Application Support/CLI-Manager-GPUI")
    );
    Ok(())
}
