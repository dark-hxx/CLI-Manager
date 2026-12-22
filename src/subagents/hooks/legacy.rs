//! Match whole historical Codex registrations. Never execute a command from hooks.json.
use super::*;

// The original launcher encoded the semantic event in argv, including both
// PreToolUse registrations. Codex itself sends the native event on stdin.
pub(in crate::subagents) const CALLBACKS: &[(&str, &str, &str)] = &[
    ("SessionStart", "", "SessionStart"),
    ("UserPromptSubmit", "", "UserPromptSubmit"),
    ("PermissionRequest", "", "PermissionRequest"),
    ("Stop", "", "Stop"),
    ("SubagentStart", "", "SubagentStart"),
    ("SubagentStop", "", "SubagentStop"),
    (
        "PreToolUse",
        "^request_user_input(_async)?$",
        "Notification",
    ),
    ("PreToolUse", "", "ToolStart"),
    ("PostToolUse", "", "ToolStop"),
];

const BUNDLE: &str = "/CLI-Manager.app/Contents/MacOS/cli-manager";

pub(in crate::subagents) fn transient(path: &Path) -> bool {
    let Some(path) = path.to_str() else {
        return false;
    };
    path.contains("/AppTranslocation/")
        || path
            .strip_prefix("/Volumes/")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(volume, _)| {
                volume == "CLI-Manager"
                    || volume.strip_prefix("CLI-Manager ").is_some_and(|index| {
                        !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit())
                    })
            })
}

fn missing_bundle(old: &str, current: &str) -> bool {
    if !current.ends_with(BUNDLE)
        || !old.ends_with(BUNDLE)
        || old.len() > 4096
        || !old.starts_with('/')
        || old.chars().any(char::is_control)
        || old[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return false;
    }
    // Windows must never probe arbitrary POSIX paths from WSL registrations.
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
    #[cfg(target_os = "macos")]
    {
        let path = Path::new(old);
        let physical = crate::platform::paths::physical(path);
        let path = physical.as_deref().unwrap_or(path);
        let mut part = std::path::PathBuf::new();
        for component in path.components() {
            part.push(component);
            match std::fs::symlink_metadata(&part) {
                Ok(meta) if !meta.file_type().is_symlink() => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
                _ => return false,
            }
        }
        false
    }
}

fn original(exe: &str, event: &str, matcher: &str) -> Value {
    let arg = format!("__hook --source codex --event {event}");
    let command = if exe.starts_with('/') {
        format!("'{}' {arg}", exe.replace('\'', "'\\''"))
    } else {
        format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"& '{}' {arg}\"",
            exe.replace('\'', "''")
        )
    };
    json!({"matcher":matcher,"hooks":[{"type":"command","command":command,"timeout":15}]})
}

// The parsed path is only a candidate. Regenerate the entire quoted command
// and group before inspecting a stale bundle or modifying any configuration.
pub(super) fn matches(rule: &Rule, entry: &Value, exe: &Path, previous: Option<&Path>) -> bool {
    let Some(current) = exe.to_str() else {
        return false;
    };
    let matcher = rule.group["matcher"].as_str().unwrap_or("");
    let Some(&(_, _, callback)) = CALLBACKS
        .iter()
        .find(|&&(event, pattern, _)| event == rule.event && pattern == matcher)
    else {
        return false;
    };
    for template in std::iter::once(&rule.group).chain(rule.previous.iter()) {
        let mut five = template.clone();
        five["hooks"][0]["timeout"] = json!(5);
        if *entry == five {
            return true;
        }
    }
    if *entry == original(current, callback, matcher)
        || previous
            .and_then(Path::to_str)
            .is_some_and(|old| *entry == original(old, callback, matcher))
    {
        return true;
    }
    if !current.ends_with(BUNDLE) {
        return false;
    }
    let Some(quoted) = entry["hooks"][0]["command"]
        .as_str()
        .and_then(|s| s.strip_prefix('\''))
        .and_then(|s| {
            s.split_once("' --subagent-hook codex")
                .or_else(|| s.split_once("' __hook --source codex "))
        })
        .map(|(path, _)| path)
    else {
        return false;
    };
    let old = quoted.replace("'\\''", "'");
    if old == current || !old.ends_with(BUNDLE) {
        return false;
    }
    let mut moved = rule.group.clone();
    moved["hooks"][0]["command"] = json!(format!(
        "'{}' --subagent-hook codex",
        old.replace('\'', "'\\''")
    ));
    let exact = *entry == moved || *entry == original(&old, callback, matcher);
    moved["hooks"][0]["timeout"] = json!(5);
    (exact || *entry == moved) && missing_bundle(&old, current)
}
