//! 按运行平台拆分的 Hook 命令模板、解析与归属校验；公共协议标记与超时策略共用。
use super::Issue;
use serde_json::{Value, json};
use std::path::Path;

pub(crate) const SUBAGENT_MARKER: &str = "--subagent-hook";
pub(crate) const LEGACY_SOURCE_MARKER: &str = "__hook --source ";

const MAX_EXE_LEN: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookPlatform {
    Windows,
    Wsl,
    MacOs,
}

impl HookPlatform {
    pub(crate) fn for_exe(exe: &str) -> Self {
        if exe.starts_with('/') {
            if crate::wsl::linux_to_drive(exe).is_some() {
                Self::Wsl
            } else {
                Self::MacOs
            }
        } else {
            Self::Windows
        }
    }

    pub(crate) const fn timeout(source: &str) -> u64 {
        if source.is_empty() { 5 } else { 15 }
    }

    pub(crate) fn primary_command(exe: &Path, source: &str) -> Result<String, Issue> {
        let path = exe.to_str().ok_or(Issue::Unsafe)?;
        match Self::for_exe(path) {
            Self::Wsl | Self::MacOs => {
                if !path.starts_with('/') || path.chars().any(char::is_control) {
                    return Err(Issue::Unsafe);
                }
                Ok(format!(
                    "'{}' {SUBAGENT_MARKER}{source}",
                    path.replace('\'', "'\\''")
                ))
            }
            Self::Windows => {
                if !exe.is_absolute()
                    || !crate::terminal::safe_argument(path)
                    || path.contains(['$', '\u{60}'])
                {
                    return Err(Issue::Unsafe);
                }
                let escaped = path.replace('\'', "''");
                Ok(format!(
                    "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '{escaped}' {SUBAGENT_MARKER}{source}\""
                ))
            }
        }
    }

    pub(crate) fn primary_group(exe: &Path, source: &str) -> Result<Value, Issue> {
        let command = Self::primary_command(exe, source)?;
        let timeout = Self::timeout(source);
        Ok(json!({"hooks":[{"type":"command","command":command,"timeout":timeout}]}))
    }

    pub(crate) fn legacy_command(exe: &str, source: &str, event: &str) -> String {
        let mut arg = format!("{LEGACY_SOURCE_MARKER}{source} --event {event}");
        if source == "kimi" {
            arg.push_str(" --owner cli-manager-local");
        }
        match Self::for_exe(exe) {
            Self::Wsl | Self::MacOs => format!("'{}' {arg}", exe.replace('\'', "'\\''")),
            Self::Windows => format!(
                "powershell -NoProfile -ExecutionPolicy Bypass -Command \"& '{}' {arg}\"",
                exe.replace('/', "\\").replace('\'', "''")
            ),
        }
    }

    /// 仅从可识别的 CLI-Manager 模板提取候选路径；调用方仍须重新生成完整模板比对，不得直接执行提取结果。
    pub(crate) fn extract_command_exe(cmd: &str) -> Option<(Self, String)> {
        if let Some(tail) = cmd
            .strip_prefix("powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '")
            .or_else(|| {
                cmd.strip_prefix("powershell -NoProfile -ExecutionPolicy Bypass -Command \"& '")
            })
        {
            let (quoted, _) = tail
                .split_once("' --subagent-hook")
                .or_else(|| tail.split_once("' __hook --source "))?;
            let raw = quoted.replace("''", "'");
            if !valid_len_and_text(&raw) || !is_windows_drive_path(&raw) {
                return None;
            }
            return Some((Self::Windows, raw));
        }

        let tail = cmd.strip_prefix('\'')?;
        let (quoted, _) = tail
            .split_once("' --subagent-hook")
            .or_else(|| tail.split_once("' __hook --source "))?;
        let raw = quoted.replace("'\\''", "'");
        if !valid_posix_abs(&raw) {
            return None;
        }
        Some((Self::for_exe(&raw), raw))
    }

    pub(crate) fn is_known_binary(self, exe: &str) -> bool {
        if !valid_len_and_text(exe) {
            return false;
        }
        match self {
            Self::Windows => {
                is_windows_drive_path(exe)
                    && has_binary_name(exe, &["cli-manager.exe"])
            }
            Self::Wsl => {
                valid_posix_abs(exe)
                    && crate::wsl::linux_to_drive(exe).is_some()
                    && has_binary_name(exe, &["cli-manager.exe"])
            }
            Self::MacOs => {
                valid_posix_abs(exe)
                    && crate::wsl::linux_to_drive(exe).is_none()
                    && has_binary_name(exe, &["cli-manager"])
            }
        }
    }

    /// 无冲突接管参数时，仅在同一平台且历史 `cli-manager` / `.app` 安装路径确实失效时允许自动迁移。
    pub(crate) fn is_missing_install(self, current_exe: &str, old_exe: &str) -> bool {
        if old_exe == current_exe || self != Self::for_exe(current_exe) {
            return false;
        }
        match self {
            Self::MacOs => super::legacy::missing_bundle(old_exe, current_exe),
            Self::Windows => {
                #[cfg(windows)]
                {
                    let path = Path::new(old_exe);
                    path.file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("cli-manager.exe"))
                        && crate::local_fs::missing_local_program(path)
                }
                #[cfg(not(windows))]
                {
                    let _ = old_exe;
                    false
                }
            }
            Self::Wsl => {
                #[cfg(windows)]
                {
                    let Some(path) = crate::wsl::linux_to_drive(old_exe) else {
                        return false;
                    };
                    path.file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("cli-manager.exe"))
                        && crate::local_fs::missing_local_program(&path)
                }
                #[cfg(not(windows))]
                {
                    let _ = old_exe;
                    false
                }
            }
        }
    }
}

fn valid_len_and_text(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= MAX_EXE_LEN && !raw.chars().any(char::is_control)
}

fn valid_posix_abs(raw: &str) -> bool {
    valid_len_and_text(raw)
        && raw.starts_with('/')
        && !raw.starts_with("//")
        && !raw[1..]
            .split('/')
            .any(|seg| matches!(seg, "" | "." | ".."))
}

fn is_windows_drive_path(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn has_binary_name(raw: &str, names: &[&str]) -> bool {
    raw.rsplit(['/', '\\'])
        .next()
        .is_some_and(|name| names.iter().any(|expected| name.eq_ignore_ascii_case(expected)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_commands_by_platform_and_shares_protocol_markers() {
        let win = HookPlatform::primary_command(
            Path::new(r"C:\My Tools\CLI-Manager's\cli-manager.exe"),
            " codex",
        )
        .unwrap();
        assert_eq!(
            win,
            "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& 'C:\\My Tools\\CLI-Manager''s\\cli-manager.exe' --subagent-hook codex\""
        );
        assert_eq!(
            HookPlatform::extract_command_exe(&win),
            Some((
                HookPlatform::Windows,
                r"C:\My Tools\CLI-Manager's\cli-manager.exe".into()
            ))
        );

        let wsl = HookPlatform::primary_command(
            Path::new("/mnt/e/Tools/Bob's/cli-manager.exe"),
            " claude",
        )
        .unwrap();
        assert_eq!(
            wsl,
            "'/mnt/e/Tools/Bob'\\''s/cli-manager.exe' --subagent-hook claude"
        );
        assert_eq!(
            HookPlatform::extract_command_exe(&wsl),
            Some((
                HookPlatform::Wsl,
                "/mnt/e/Tools/Bob's/cli-manager.exe".into()
            ))
        );

        let mac = HookPlatform::primary_command(
            Path::new("/Applications/CLI-Manager.app/Contents/MacOS/cli-manager"),
            " codex",
        )
        .unwrap();
        assert_eq!(
            mac,
            "'/Applications/CLI-Manager.app/Contents/MacOS/cli-manager' --subagent-hook codex"
        );
        assert_eq!(
            HookPlatform::extract_command_exe(&mac),
            Some((
                HookPlatform::MacOs,
                "/Applications/CLI-Manager.app/Contents/MacOS/cli-manager".into()
            ))
        );
    }

    #[test]
    fn rejects_injected_or_relative_commands() {
        assert_eq!(
            HookPlatform::extract_command_exe(
                "evil & powershell -NoProfile -ExecutionPolicy Bypass -Command \"& 'C:\\a\\cli-manager.exe' __hook --source codex --event Stop\""
            ),
            None
        );
        assert_eq!(
            HookPlatform::extract_command_exe(
                "'relative/cli-manager.exe' --subagent-hook codex"
            ),
            None
        );
        assert!(!HookPlatform::Wsl.is_known_binary("/mnt/data/cli-manager.exe"));
        assert!(!HookPlatform::Wsl.is_known_binary("/mnt/c/Tools/fardock.exe"));
        assert!(HookPlatform::Wsl.is_known_binary("/mnt/c/Tools/cli-manager.exe"));
        assert!(HookPlatform::MacOs.is_known_binary("/Applications/Another.app/Contents/MacOS/cli-manager"));
    }

    #[cfg(windows)]
    #[test]
    fn missing_install_relocates_wsl_only_for_missing_cli_manager() {
        crate::wsl::mounts::fixture();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("Old Dir").join("cli-manager.exe");
        let wsl_old = crate::wsl::drive_to_linux(&old).unwrap();
        let wsl_current = "/mnt/z/Current/cli-manager.exe";
        assert!(HookPlatform::Wsl.is_missing_install(wsl_current, &wsl_old));
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"exists").unwrap();
        assert!(!HookPlatform::Wsl.is_missing_install(wsl_current, &wsl_old));
        // Cross-platform or non-cli-manager binaries are never silently relocated.
        assert!(!HookPlatform::Wsl.is_missing_install(r"C:\Current\cli-manager.exe", &wsl_old));
        let wsl_other = wsl_old.replace("cli-manager.exe", "other.exe");
        assert!(!HookPlatform::Wsl.is_missing_install(wsl_current, &wsl_other));
    }
}
