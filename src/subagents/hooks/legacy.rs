//! Match whole historical CLI registrations. Never execute a command from hooks.json.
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

pub(crate) fn transient(path: &Path) -> bool {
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

pub(crate) fn missing_bundle(old: &str, current: &str) -> bool {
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

pub(in crate::subagents) const CLAUDE: &[(&str, &str, &str)] = &[
    ("SessionStart", "", "SessionStart"),
    ("UserPromptSubmit", "", "UserPromptSubmit"),
    (
        "Notification",
        "permission_prompt|idle_prompt",
        "Notification",
    ),
    ("PreToolUse", "AskUserQuestion", "Notification"),
    ("Stop", "", "Stop"),
    ("StopFailure", "", "StopFailure"),
    ("SubagentStart", "", "SubagentStart"),
    ("SubagentStop", "", "SubagentStop"),
    ("PreToolUse", "Agent|Task", "AgentToolStart"),
    ("PostToolUse", "Agent|Task", "AgentToolStop"),
    ("PreToolUse", "", "ToolStart"),
    ("PostToolUse", "", "ToolStop"),
];

pub(crate) fn original_command(exe: &str, source: &str, event: &str) -> String {
    let mut arg = format!("__hook --source {source} --event {event}");
    if source == "kimi" {
        arg.push_str(" --owner cli-manager-local");
    }
    if exe.starts_with('/') {
        format!("'{}' {arg}", exe.replace('\'', "'\\''"))
    } else {
        format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -Command \"& '{}' {arg}\"",
            exe.replace('/', "\\").replace('\'', "''")
        )
    }
}

// Regenerate the entire template before probing a quoted, stale .app path.
// Never use config-supplied executable names as a launch destination.
pub(crate) fn verified_command(current: &str, cmd: &str, exact: impl Fn(&str) -> bool) -> bool {
    if exact(current)
        || crate::settings::native::previous_hook_program(current)
            .as_deref()
            .is_some_and(&exact)
    {
        return true;
    }
    if !current.ends_with(BUNDLE) {
        return false;
    }
    let Some((path, _)) = cmd.strip_prefix('\'').and_then(|s| {
        s.split_once("' --subagent-hook ")
            .or_else(|| s.split_once("' __hook --source "))
    }) else {
        return false;
    };
    let old = path.replace("'\\''", "'");
    old != current && old.ends_with(BUNDLE) && exact(&old) && missing_bundle(&old, current)
}

#[cfg(windows)]
fn missing_codex_install(command: &str, exact: impl Fn(&str) -> bool) -> bool {
    let Some((_, tail)) = command.split_once("-Command \"& '") else {
        return false;
    };
    let Some((quoted, _)) = tail.rsplit_once("' ") else {
        return false;
    };
    let old = quoted.replace("''", "'");
    let path = Path::new(&old);
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cli-manager.exe"))
        && exact(&old)
        && crate::local_fs::missing_local_program(path)
}

pub(super) fn matches(tool: Tool, rule: &Rule, entry: &Value, exe: &Path) -> bool {
    let Some(current) = exe.to_str() else {
        return false;
    };
    let Some(command) = entry["hooks"][0]["command"].as_str() else {
        return false;
    };
    let matcher = rule.group["matcher"].as_str().unwrap_or("");
    let definitions = if tool == Tool::Claude {
        CLAUDE
    } else {
        CALLBACKS
    };
    let Some(&(_, _, callback)) = definitions
        .iter()
        .find(|&&(native, pattern, _)| native == rule.event && pattern == matcher)
    else {
        return false;
    };
    let exact = |candidate: &str| {
        let original = original_command(candidate, tool.command(), callback);
        if *entry
            == json!({"matcher":matcher,"hooks":[{"type":"command","command":original,"timeout":15}]})
        {
            return true;
        }
        let Some(mut template) = group(Path::new(candidate), rule.source).ok() else {
            return false;
        };
        if !matcher.is_empty() {
            template["matcher"] = json!(matcher);
        }
        if *entry == template {
            return true;
        }
        template["hooks"][0]["timeout"] = json!(5);
        if tool == Tool::Claude
            && matcher.is_empty()
            && matches!(rule.event, "PreToolUse" | "PostToolUse")
        {
            return group(Path::new(candidate), " claude").is_ok_and(|mut old| {
                old["hooks"][0]["timeout"] = json!(5);
                *entry == old
            });
        }
        *entry == template
    };
    if verified_command(current, command, exact) {
        return true;
    }
    #[cfg(windows)]
    if tool == Tool::Codex && !current.starts_with('/') {
        return missing_codex_install(command, exact);
    }
    false
}
