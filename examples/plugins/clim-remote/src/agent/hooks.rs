//! Zero-intrusion default Hook handling and explicit opt-in Hook registration.
//!
//! Global CLI configuration (`~/.claude`, `~/.codex`, etc.) is NEVER touched
//! automatically when launching PTY sessions; only explicit `hooks install --yes`
//! modifies config after creating a backup.
#![allow(dead_code)]

use anyhow::{Result, bail, ensure};
use clim_plugin_sdk::bridge::telemetry::RemoteHookSignal;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const ENV_HOOK_CHANNEL: &str = "CLIM_REMOTE_HOOK_CHANNEL";
pub const ENV_ADMIN_IPC: &str = "CLIM_REMOTE_ADMIN";
const HOOK_MARKER: &str = "--agent hook-callback";

#[derive(Deserialize)]
struct RawHookPayload {
    #[serde(alias = "hookEventName", alias = "event")]
    hook_event_name: Option<String>,
    #[serde(alias = "sessionId", alias = "thread_id")]
    session_id: Option<String>,
    #[serde(default)]
    source: Value,
}

fn normalize_kind(raw: &str) -> Option<&'static str> {
    Some(match raw {
        "SessionStart" => "SessionStart",
        "SubagentStart" => "SubagentStart",
        "SubagentStop" => "SubagentStop",
        "UserPromptSubmit" => "UserPromptSubmit",
        "Notification" => "Notification",
        "Question" => "Question",
        "PermissionRequest" => "PermissionRequest",
        "PreToolUse" => "PreToolUse",
        "StopFailure" => "StopFailure",
        "Interrupt" => "Interrupt",
        "PostToolUse" => "PostToolUse",
        "Stop" => "Stop",
        _ => return None,
    })
}

fn valid_parent_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Extract strictly sanitized metadata from a CLI hook stdin payload.
/// Prompts, tool arguments, and file paths are never retained.
pub fn parse_hook_stdin(tool: &str, raw: &[u8]) -> Result<(String, String, bool, u64)> {
    ensure!(raw.len() <= 16 * 1024 * 1024, "hook payload too large");
    let parsed: RawHookPayload = serde_json::from_slice(raw)?;
    let kind = parsed
        .hook_event_name
        .as_deref()
        .and_then(normalize_kind)
        .ok_or_else(|| anyhow::anyhow!("unsupported hook event kind"))?;
    let parent = parsed
        .session_id
        .as_deref()
        .filter(|id| valid_parent_id(id))
        .ok_or_else(|| anyhow::anyhow!("invalid native session id"))?;
    let switched = tool == "claude"
        && kind == "SessionStart"
        && matches!(parsed.source.as_str(), Some("clear" | "resume"));
    Ok((kind.to_owned(), parent.to_owned(), switched, now_ms()))
}

pub fn build_signal(
    host_id: &str,
    session_id: &str,
    tool: &str,
    kind: String,
    parent: String,
    switched: bool,
    sent_ms: u64,
) -> RemoteHookSignal {
    RemoteHookSignal {
        host_id: host_id.to_owned(),
        session_id: session_id.to_owned(),
        tool: tool.to_owned(),
        kind,
        parent,
        switched,
        sent_ms,
    }
}

pub fn config_path_for(tool: &str) -> Result<PathBuf> {
    let home =
        crate::user_env::home().ok_or_else(|| anyhow::anyhow!("home directory unavailable"))?;
    match tool {
        "claude" => Ok(home.join(".claude").join("settings.json")),
        "codex" => Ok(home.join(".codex").join("hooks.json")),
        "agy" => Ok(home.join(".antigravity").join("hooks.json")),
        _ => bail!("unsupported hook tool: {tool}"),
    }
}

fn callback_command(exe: &Path, tool: &str) -> Result<String> {
    let exe_str = exe
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 executable path"))?;
    ensure!(!exe_str.chars().any(char::is_control), "unsafe exe path");
    #[cfg(windows)]
    {
        let escaped = exe_str.replace('\'', "''");
        Ok(format!(
            "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '{escaped}' {HOOK_MARKER} {tool}\""
        ))
    }
    #[cfg(not(windows))]
    {
        let escaped = exe_str.replace('\'', "'\\''");
        Ok(format!("'{escaped}' {HOOK_MARKER} {tool}"))
    }
}

pub fn hook_status(tool: &str) -> Result<(PathBuf, bool)> {
    let path = config_path_for(tool)?;
    if !path.exists() {
        return Ok((path, false));
    }
    let text = fs::read_to_string(&path)?;
    Ok((path, text.contains(HOOK_MARKER)))
}

fn is_our_group(val: &Value) -> bool {
    val.get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|cmd| cmd.contains(HOOK_MARKER))
            })
        })
}

fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let bak = path.with_extension(format!("clim-remote-{}.bak", now_ms()));
    fs::copy(path, &bak)?;
    Ok(Some(bak))
}

pub fn plan_install(tool: &str, exe: &Path, apply: bool) -> Result<String> {
    let path = config_path_for(tool)?;
    let cmd = callback_command(exe, tool)?;
    let mut doc: Value = if path.exists() {
        serde_json::from_slice(&fs::read(&path)?)?
    } else {
        json!({})
    };
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("hook config must be a JSON object"))?;
    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("hooks field must be an object"))?;

    let events: &[&str] = match tool {
        "claude" => &[
            "SessionStart",
            "UserPromptSubmit",
            "Notification",
            "Stop",
            "StopFailure",
        ],
        "codex" => &["SessionStart", "UserPromptSubmit", "Stop"],
        "agy" => &["SessionStart", "UserPromptSubmit", "Stop"],
        _ => bail!("unsupported hook tool: {tool}"),
    };
    let our_entry = json!({ "hooks": [{ "type": "command", "command": cmd, "timeout": 10 }] });
    for &ev in events {
        let arr = hooks
            .entry(ev)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("hook event {ev} must be an array"))?;
        arr.retain(|item| !is_our_group(item));
        arr.push(our_entry.clone());
    }

    let rendered = serde_json::to_string_pretty(&doc)?;
    if !apply {
        return Ok(format!("PREVIEW install -> {}\n{rendered}", path.display()));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bak = backup_file(&path)?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, rendered.as_bytes())?;
    if path.exists() {
        fs::remove_file(&path)?;
    }
    fs::rename(&tmp, &path)?;
    Ok(format!(
        "INSTALLED -> {}{}",
        path.display(),
        bak.map(|b| format!(" (backup: {})", b.display()))
            .unwrap_or_default()
    ))
}

pub fn plan_remove(tool: &str, apply: bool) -> Result<String> {
    let path = config_path_for(tool)?;
    if !path.exists() {
        return Ok(format!("ABSENT -> {}", path.display()));
    }
    let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
    if let Some(hooks) = doc.get_mut("hooks").and_then(Value::as_object_mut) {
        for arr in hooks.values_mut().filter_map(Value::as_array_mut) {
            arr.retain(|item| !is_our_group(item));
        }
    }
    let rendered = serde_json::to_string_pretty(&doc)?;
    if !apply {
        return Ok(format!("PREVIEW remove -> {}\n{rendered}", path.display()));
    }
    let bak = backup_file(&path)?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, rendered.as_bytes())?;
    fs::remove_file(&path)?;
    fs::rename(&tmp, &path)?;
    Ok(format!(
        "REMOVED -> {}{}",
        path.display(),
        bak.map(|b| format!(" (backup: {})", b.display()))
            .unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hook_stdin_strips_prompts_and_paths() {
        let raw = br#"{
            "hook_event_name": "UserPromptSubmit",
            "session_id": "12345678-1234-1234-1234-123456789abc",
            "prompt": "SECRET PROMPT MUST NOT LEAK",
            "cwd": "/secret/path"
        }"#;
        let (kind, parent, switched, ts) = parse_hook_stdin("codex", raw).unwrap();
        assert_eq!(kind, "UserPromptSubmit");
        assert_eq!(parent, "12345678-1234-1234-1234-123456789abc");
        assert!(!switched);
        assert!(ts > 0);

        let clear = br#"{"hookEventName":"SessionStart","sessionId":"abc-123","source":"clear"}"#;
        let (kind, _, switched, _) = parse_hook_stdin("claude", clear).unwrap();
        assert_eq!(kind, "SessionStart");
        assert!(switched);

        let bad_id = br#"{"hook_event_name":"Stop","session_id":"../../etc/passwd"}"#;
        assert!(parse_hook_stdin("claude", bad_id).is_err());
    }
}
