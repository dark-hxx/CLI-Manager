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
