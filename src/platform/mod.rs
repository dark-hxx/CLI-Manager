//! Native capabilities used by the shared workspace and Git services.
pub(crate) mod app_memory;
#[cfg(windows)]
#[path = "windows/conpty.rs"]
pub(crate) mod conpty;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod curl;
#[cfg(target_os = "macos")]
pub(crate) use curl as online;
#[cfg(windows)]
#[path = "windows/github_release.rs"]
pub(crate) mod github_release;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
#[path = "windows/plugin_process.rs"]
pub(crate) mod plugin_process;
#[cfg(unix)]
#[path = "macos/plugin_process.rs"]
pub(crate) mod plugin_process;
pub(crate) mod resources;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod text_check;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub(crate) use macos::{
    MONO_FONTS, UI_FONTS, bridge, cli_config, credentials, file_clipboard, files, notifications,
    paths, recovery, safe_fs, shell, system_language,
};
#[cfg(windows)]
pub(crate) use windows::{
    credentials, file_clipboard, legacy_install, online, paths, shell, system_language,
};

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) mod file_clipboard {
    use std::path::PathBuf;

    pub(crate) fn revision() -> Option<u64> {
        None
    }
    pub(crate) fn publish(_: &[PathBuf], _: bool) -> Result<u64, ()> {
        Err(())
    }
    pub(crate) fn clear_cut(_: u64) {}
    pub(crate) fn read_paths() -> Result<Vec<PathBuf>, ()> {
        Ok(Vec::new())
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) const UI_FONTS: [&str; 3] = ["Segoe UI", "Microsoft YaHei UI", "Arial"];
#[cfg(not(target_os = "macos"))]
pub(crate) const MONO_FONTS: [&str; 3] = ["Consolas", "Cascadia Mono", "Courier New"];

#[cfg(windows)]
pub(crate) fn initial_terminal_font() -> Option<String> {
    // 只在首次创建配置时应用系统已安装的字体，旧索引保持可跨平台读取。
    let fonts = std::path::PathBuf::from(std::env::var_os("SystemRoot")?).join("Fonts");
    fonts
        .join("CascadiaCode.ttf")
        .is_file()
        .then(|| "Cascadia Code".to_owned())
}

pub(crate) const CODE_FONT: &str = MONO_FONTS[0];

// Keep the existing portable behaviour for other, unverified targets.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) mod paths {
    pub(crate) use super::portable_data_dir as default_data_dir;
    pub(super) const GIT_FALLBACK: &[&str] = &[];
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn system_language() -> crate::model::Language {
    crate::model::Language::English
}

use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(not(target_os = "macos"))]
pub(crate) fn portable_data_dir() -> anyhow::Result<PathBuf> {
    Ok(env::current_exe()?
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing installation directory"))?
        .join("data"))
}

pub(crate) const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

pub(crate) fn git_command(project: &Path) -> Option<Command> {
    let path = env::var_os("PATH").unwrap_or_default();
    let binary = find_git(project, &path, paths::GIT_FALLBACK)?;
    #[cfg(windows)]
    return Some(windows::hidden_command(binary));
    #[cfg(not(windows))]
    Some(Command::new(binary))
}

// The caller passes the canonical project path. Don't load a Git shim from
// the selected project, including via a symlink in an otherwise trusted bin.
fn find_git(project: &Path, path: &OsStr, fallback: &[&str]) -> Option<PathBuf> {
    env::split_paths(path)
        .chain(fallback.iter().map(PathBuf::from))
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let bin = dir.join(if cfg!(windows) { "git.exe" } else { "git" });
            if !bin.is_file() || dir.canonicalize().ok()?.starts_with(project) {
                return None;
            }
            let resolved = bin.canonicalize().ok()?;
            if resolved.starts_with(project) {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if resolved.metadata().ok()?.permissions().mode() & 0o111 == 0 {
                    return None;
                }
            }
            Some(bin)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fake_git(dir: &Path) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let bin = dir.join(if cfg!(windows) { "git.exe" } else { "git" });
        fs::write(&bin, b"fixture, never executed").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        }
        bin
    }

    #[test]
    fn git_ignores_project_and_relative_bins_before_searching_fallbacks() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("项目 目录");
        let nested = project.join("bin");
        fake_git(&project);
        fake_git(&nested);
        let path = env::join_paths([Path::new("."), &project, &nested]).unwrap();
        let project = project.canonicalize().unwrap();
        assert!(find_git(&project, &path, &[]).is_none());
        let fallback = root.path().join("system bin");
        let system = fake_git(&fallback);
        let dirs = [fallback.to_str().unwrap()];
        assert_eq!(find_git(&project, &path, &dirs), Some(system));
        let custom = root.path().join("preferred");
        let first = fake_git(&custom);
        assert_eq!(find_git(&project, custom.as_os_str(), &dirs), Some(first));
    }

    #[cfg(unix)]
    #[test]
    fn git_skips_non_executables_and_symlinks_into_project() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let shim = fake_git(&project);
        let bad = fake_git(&root.path().join("disabled"));
        fs::set_permissions(&bad, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(shim, root.path().join("git")).unwrap();
        let path = env::join_paths([bad.parent().unwrap(), root.path()]).unwrap();
        assert!(find_git(&project.canonicalize().unwrap(), &path, &[]).is_none());
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
#[path = "windows/shell.rs"]
pub(crate) mod shell;
