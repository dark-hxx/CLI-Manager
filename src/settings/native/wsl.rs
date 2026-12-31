//! Explicit per-distribution CLI targets via POSIX `/bin/sh`. Pass bytes on stdin, never in argv.
use crate::model::Tool;
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};

pub(crate) use crate::wsl::valid_distro as valid;

const WSL_TIMEOUT: Duration = Duration::from_secs(30);
const READ_LIMIT: usize = 270_000;

const READ_SCRIPT: &str = r#"root=$1
[ -n "$root" ] || root=$HOME
[ -n "$root" ] || exit 1
target="${root%/}/$2"
if [ -n "$3" ]; then
  exe=$(wslpath -u -- "$3" 2>/dev/null) || exe=""
  if [ -n "$exe" ]; then
    printf '%s\n' "$exe"
  else
    printf '\n'
  fi
else
  printf '\n'
fi
[ -L "$target" ] && exit 1
[ -e "$target" ] || exit 44
[ -f "$target" ] || exit 1
[ -s "$target" ] || exit 44
exec cat -- "$target""#;

const APPLY_SCRIPT: &str = r#"umask 077
hash() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 | cut -d ' ' -f 1
  else
    return 1
  fi
}
root=$1
[ -n "$root" ] || root=$HOME
[ -n "$root" ] || exit 1
target="${root%/}/$2"
[ -L "$target" ] && exit 1
dir=$(dirname -- "$target")
mkdir -p -- "$dir" || exit 1
[ -d "$dir" ] && [ ! -L "$dir" ] || exit 1
t=$(mktemp "$target.XXXXXX") || exit 1
trap 'rm -f -- "$t"' EXIT
cat > "$t" || exit 1
[ "$(hash < "$t")" = "$4" ] || exit 1
if [ "$3" = - ]; then
  if [ -e "$target" ]; then
    [ -f "$target" ] && [ ! -s "$target" ] || exit 45
  fi
else
  [ -f "$target" ] && [ "$(hash < "$target")" = "$3" ] || exit 45
fi
mv -f -- "$t" "$target""#;

pub(crate) fn list() -> Vec<String> {
    let Some(mut command) = crate::wsl::command(None) else {
        return vec![];
    };
    let Ok(out) = command.args(["--list", "--quiet"]).output() else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    let text = if out.stdout.contains(&0) {
        let units = out
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| valid(s))
        .take(48)
        .map(str::to_string)
        .collect()
}
pub(super) fn target(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Claude => Some(".claude/settings.json"),
        Tool::Codex => Some(".codex/config.toml"),
        Tool::Agy => Some(".gemini/antigravity-cli/settings.json"),
        _ => None,
    }
}
pub(super) fn hook_target(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Kimi => Some(".kimi-code/config.toml"),
        Tool::Pi => Some(".pi/agent/extensions/cli-manager-hook.ts"),
        Tool::Grok => Some(".grok/hooks/cli-manager.json"),
        Tool::Agy => Some(".gemini/config/hooks.json"),
        Tool::OpenCode => Some(".config/opencode/plugins/cli-manager-hook.js"),
        _ => None,
    }
}
pub(crate) fn home(name: &str) -> Option<String> {
    if !valid(name) {
        return None;
    }
    let out = crate::wsl::run(
        Some(name),
        &["/bin/sh", "-c", "printf %s \"$HOME\""],
        b"",
        4096,
        WSL_TIMEOUT,
    )
    .ok()?;
    if out.code != Some(0) {
        return None;
    }
    let path = String::from_utf8(out.bytes).ok()?;
    valid_abs_linux(&path).then_some(path)
}

fn valid_abs_linux(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.chars().any(char::is_control)
        && !path[1..]
            .split('/')
            .any(|seg| matches!(seg, "" | "." | ".."))
}

fn valid_rel_target(target: &str) -> bool {
    !target.is_empty()
        && !target.starts_with('/')
        && !target.chars().any(char::is_control)
        && !target
            .split('/')
            .any(|seg| matches!(seg, "" | "." | ".."))
}

fn resolve_exe(raw_line: &[u8], exe: &Path) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(raw_line) {
        let trimmed = text.trim_end_matches('\r');
        if !trimmed.is_empty() && valid_abs_linux(trimmed) {
            return Some(trimmed.to_owned());
        }
    }
    if let Some(text) = exe.to_str()
        && valid_abs_linux(text)
    {
        return Some(text.to_owned());
    }
    None
}

fn parse_read_output(out: crate::wsl::Output, exe: &Path) -> Option<(Option<Vec<u8>>, String)> {
    if out.bytes.len() >= READ_LIMIT {
        return None;
    }
    let pos = out.bytes.iter().position(|b| *b == b'\n')?;
    let (head, rest) = out.bytes.split_at(pos);
    let linux_exe = resolve_exe(head, exe)?;
    let body = &rest[1..];
    match out.code {
        Some(44) => Some((None, linux_exe)),
        Some(0) => Some(((!body.is_empty()).then(|| body.to_vec()), linux_exe)),
        _ => None,
    }
}

pub(crate) fn read(name: &str, target: &str, exe: &Path) -> Option<(Option<Vec<u8>>, String)> {
    read_in(name, "", target, exe)
}

pub(crate) fn read_in(
    name: &str,
    base_dir: &str,
    target: &str,
    exe: &Path,
) -> Option<(Option<Vec<u8>>, String)> {
    if !valid(name)
        || (!base_dir.is_empty() && !valid_abs_linux(base_dir))
        || !valid_rel_target(target)
    {
        return None;
    }
    let exe_str = exe.to_str()?;
    let args = [
        "/bin/sh",
        "-c",
        READ_SCRIPT,
        "cli-manager",
        base_dir,
        target,
        exe_str,
    ];
    let out = crate::wsl::run(Some(name), &args, b"", READ_LIMIT, WSL_TIMEOUT).ok()?;
    if out.bytes.first() == Some(&b'\n') && !valid_abs_linux(exe_str) {
        crate::wsl::mounts::refresh(name);
        let mapped = crate::wsl::mounts::linux(Some(name), exe)?;
        return parse_read_output(out, Path::new(&mapped));
    }
    parse_read_output(out, exe)
}

pub(crate) fn apply(name: &str, target: &str, old: Option<&[u8]>, new: &[u8]) -> bool {
    apply_in(name, "", target, old, new)
}

pub(crate) fn apply_in(
    name: &str,
    base_dir: &str,
    target: &str,
    old: Option<&[u8]>,
    new: &[u8],
) -> bool {
    if !valid(name)
        || (!base_dir.is_empty() && !valid_abs_linux(base_dir))
        || !valid_rel_target(target)
        || new.len() >= READ_LIMIT
    {
        return false;
    }
    let sum = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let old_hash = old.map_or_else(|| "-".to_owned(), sum);
    let new_hash = sum(new);
    let args = [
        "/bin/sh",
        "-c",
        APPLY_SCRIPT,
        "cli-manager",
        base_dir,
        target,
        &old_hash,
        &new_hash,
    ];
    crate::wsl::run(Some(name), &args, new, 64, WSL_TIMEOUT)
        .is_ok_and(|out| out.code == Some(0))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn sum(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    #[test]
    fn posix_hook_scripts_create_parents_handle_zero_byte_and_guard_conflicts() {
        let home = tempfile::tempdir().unwrap();
        let exe = Path::new(r"C:\Program Files\CLI-Manager\cli-manager.exe");
        let exe_str = exe.to_str().unwrap();

        let Some(missing) = crate::wsl::posix_script(
            &["-c", READ_SCRIPT, "cli-manager", "", ".codex/hooks.json", exe_str],
            b"",
            &[],
            home.path(),
        ) else {
            return;
        };
        let mapped = Path::new("/mnt/c/Program Files/CLI-Manager/cli-manager.exe");
        assert!(resolve_exe(b"", exe).is_none());
        assert_eq!(
            resolve_exe(b"/mounts/host/c/demo.exe", exe).as_deref(),
            Some("/mounts/host/c/demo.exe")
        );
        let (content, resolved) = parse_read_output(missing, mapped).unwrap();
        assert_eq!(content, None);
        assert_eq!(resolved, "/mnt/c/Program Files/CLI-Manager/cli-manager.exe");

        // Creating missing parent directory and writing first payload succeeds.
        let payload1 = b"{\"hooks\":{}}\n";
        let out = crate::wsl::posix_script(
            &[
                "-c",
                APPLY_SCRIPT,
                "cli-manager",
                "",
                ".codex/hooks.json",
                "-",
                &sum(payload1),
            ],
            payload1,
            &[],
            home.path(),
        )
        .unwrap();
        assert_eq!(out.code, Some(0));

        let read1 = crate::wsl::posix_script(
            &["-c", READ_SCRIPT, "cli-manager", "", ".codex/hooks.json", exe_str],
            b"",
            &[],
            home.path(),
        )
        .unwrap();
        assert_eq!(
            parse_read_output(read1, mapped).unwrap().0.as_deref(),
            Some(payload1.as_slice())
        );

        // Stale base must be rejected (exit 45).
        let payload2 = b"{\"hooks\":{\"Stop\":[]}}\n";
        let conflict = crate::wsl::posix_script(
            &[
                "-c",
                APPLY_SCRIPT,
                "cli-manager",
                "",
                ".codex/hooks.json",
                "-",
                &sum(payload2),
            ],
            payload2,
            &[],
            home.path(),
        )
        .unwrap();
        assert_eq!(conflict.code, Some(45));

        // 0-byte existing file is treated as empty so initial install can replace it.
        let empty_rel = "custom dir/hooks.json";
        let custom_dir = home.path().join("custom dir");
        std::fs::create_dir_all(&custom_dir).unwrap();
        std::fs::write(custom_dir.join("hooks.json"), b"").unwrap();
        let read_zero = crate::wsl::posix_script(
            &["-c", READ_SCRIPT, "cli-manager", "", empty_rel, exe_str],
            b"",
            &[],
            home.path(),
        )
        .unwrap();
        assert_eq!(parse_read_output(read_zero, mapped).unwrap().0, None);
        let write_over_zero = crate::wsl::posix_script(
            &[
                "-c",
                APPLY_SCRIPT,
                "cli-manager",
                "",
                empty_rel,
                "-",
                &sum(payload2),
            ],
            payload2,
            &[],
            home.path(),
        )
        .unwrap();
        assert_eq!(write_over_zero.code, Some(0));
        assert_eq!(std::fs::read(custom_dir.join("hooks.json")).unwrap(), payload2);
    }
}
