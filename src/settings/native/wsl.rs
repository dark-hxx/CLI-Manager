//! Explicit per-distribution CLI targets. Pass bytes on stdin, never in argv.
use crate::model::Tool;
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

fn wsl() -> Option<Command> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(crate::terminal::system_program("wsl.exe").trim_matches('"'));
        cmd.creation_flags(0x08000000);
        Some(cmd)
    }
    #[cfg(not(windows))]
    None
}
pub(crate) fn valid(s: &str) -> bool {
    s.len() <= 128
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
}
pub(crate) fn list() -> Vec<String> {
    let Some(mut command) = wsl() else {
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
        Tool::Pi => Some(".pi/agent/extensions/fardock.ts"),
        Tool::Grok => Some(".grok/hooks/fardock.json"),
        Tool::Agy => Some(".gemini/config/hooks.json"),
        _ => None,
    }
}
pub(crate) fn home(name: &str) -> Option<String> {
    let path = String::from_utf8(run(name, ".claude/settings.json", "home", None)?).ok()?;
    (path.starts_with('/') && !path.contains(char::is_control)).then_some(path)
}
fn run(name: &str, target: &str, exe: &str, data: Option<(&[u8], &[u8])>) -> Option<Vec<u8>> {
    if !valid(name) {
        return None;
    }
    let mut child = wsl()?
        .args([
            "--distribution",
            name,
            "--exec",
            "/usr/bin/python3",
            "-I",
            "-c",
            include_str!("target.py"),
            target,
            exe,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = child.stdin.take()?;
    if let Some((old, new)) = data {
        let result = writeln!(pipe, "{}", old.len())
            .and_then(|_| pipe.write_all(old))
            .and_then(|_| pipe.write_all(new));
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    }
    drop(pipe);
    let mut bytes = vec![];
    child
        .stdout
        .take()?
        .take(270000)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() >= 270000 {
        let _ = child.kill();
    }
    child.wait().ok()?.success().then_some(bytes)
}
pub(crate) fn read(name: &str, target: &str, exe: &Path) -> Option<(Option<Vec<u8>>, String)> {
    let data = run(name, target, exe.to_str()?, None)?;
    let (path, body) = data.split_at(data.iter().position(|b| *b == b'\n')?);
    let path = std::str::from_utf8(path).ok()?.to_owned();
    if !path.starts_with('/') {
        return None;
    }
    Some((
        if body.len() > 1 {
            Some(body[1..].to_vec())
        } else {
            None
        },
        path,
    ))
}
pub(crate) fn apply(name: &str, target: &str, old: Option<&[u8]>, new: &[u8]) -> bool {
    run(name, target, "apply", Some((old.unwrap_or_default(), new))).as_deref() == Some(b"ok")
}
