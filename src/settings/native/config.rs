//! Explicit previews only. No commands or destination file names come from a profile.
use super::*;
use crate::{
    extensions::{apply_cli_config, inspect_cli_config},
    subagents::setup::Fields,
};
use serde_json::{Value, json, value::to_raw_value};
use std::time::SystemTime;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};
use zeroize::Zeroizing;

pub(super) struct Review {
    pub tool: Tool,
    pub path: PathBuf,
    pub distro: Option<String>,
    pub action: Action,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Zeroizing<Vec<u8>>,
    pub layout: Option<Profile>,
}
#[derive(PartialEq, Debug, Copy, Clone)]
pub(super) enum Action {
    Install,
    Remove,
    Update,
    Same,
}
type Change = Option<(Action, Vec<u8>)>;

fn block(raw: &[u8], key: &str, wanted: Value, status: bool, remove: bool) -> Change {
    let raw = if raw.is_empty() {
        b"{}".as_slice()
    } else {
        raw
    };
    let mut doc =
        serde_json::from_slice::<Fields>(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw))
            .ok()?
            .0;
    let next = to_raw_value(&wanted).ok()?;
    let action = if let Some(old) = doc.get(key) {
        let existing: Value = serde_json::from_str(old.get()).ok()?;
        if existing == wanted {
            if status && !remove {
                return Some((Action::Same, vec![]));
            }
            doc.remove(key);
            Action::Remove
        } else {
            if !status {
                return None;
            }
            // Only our closed command format and known settings are replaceable.
            let command = existing.get("command")?.as_str()?;
            let (prefix, arg) = command.rsplit_once(' ')?;
            let expected = wanted.get("command")?.as_str()?.rsplit_once(' ')?.0;
            if prefix != expected
                || arg.is_empty()
                || !arg.bytes().all(|b| b.is_ascii_hexdigit() || b == b'n')
            {
                return None;
            }
            let mut normalized = existing;
            normalized["command"] = wanted["command"].clone();
            if wanted.get("stack_with_default").is_some() {
                normalized["stack_with_default"] = wanted["stack_with_default"].clone();
            }
            if normalized != wanted {
                return None;
            }
            if remove {
                doc.remove(key);
                Action::Remove
            } else {
                doc.insert(key.into(), &next);
                Action::Update
            }
        }
    } else if remove {
        return Some((Action::Same, vec![]));
    } else {
        doc.insert(key.into(), &next);
        Action::Install
    };
    let mut bytes = vec![];
    if raw.starts_with(b"\xef\xbb\xbf") {
        bytes.extend_from_slice(b"\xef\xbb\xbf");
    }
    serde_json::to_writer_pretty(&mut bytes, &doc).ok()?;
    Some((action, bytes))
}
fn codex(raw: &[u8], fields: &[(usize, bool)], remove: bool) -> Change {
    let mut doc = std::str::from_utf8(raw).ok()?.parse::<DocumentMut>().ok()?;
    let marker = "# FarDock · tui.status_line";
    let mut array = toml_edit::Array::new();
    for &(id, on) in fields {
        if on {
            array.push(super::super::statusline::CODEX_FIELDS[id]);
        }
    }
    if !doc.contains_key("tui") {
        doc["tui"] = Item::Table(Table::new());
    }
    let tui = doc["tui"].as_table_mut()?;
    let mut action = Action::Install;
    if let Some(old) = tui.get("status_line") {
        let arr = old.as_array()?;
        if arr.decor().suffix()?.as_str()?.trim() != marker {
            return None;
        }
        if remove {
            tui.remove("status_line");
            if tui.is_empty() {
                doc.remove("tui");
            }
            return Some((Action::Remove, doc.to_string().into_bytes()));
        }
        if arr
            .iter()
            .map(|v| v.as_str())
            .eq(array.iter().map(|v| v.as_str()))
        {
            return Some((Action::Same, vec![]));
        }
        action = Action::Update;
    } else if remove {
        return Some((Action::Same, vec![]));
    }
    array.decor_mut().set_suffix(format!(" {marker}"));
    tui.insert("status_line", toml_edit::value(array));
    Some((action, doc.to_string().into_bytes()))
}
fn kimi(raw: &[u8], exe: &str) -> Change {
    let mut doc = std::str::from_utf8(raw).ok()?.parse::<DocumentMut>().ok()?;
    if !doc.contains_key("hooks") {
        doc["hooks"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let hooks = doc["hooks"].as_array_of_tables_mut()?;
    let events = [
        "SessionStart",
        "TurnStarted",
        "PermissionRequest",
        "PermissionResult",
        "Stop",
        "Interrupt",
        "StopFailure",
    ];
    let mut found = vec![];
    for (i, row) in hooks.iter().enumerate() {
        let cmd = row.get("command")?.as_str()?;
        if !cmd.contains("--subagent-hook kimi ") {
            continue;
        }
        let event = row.get("event")?.as_str()?;
        if !events.contains(&event)
            || found.iter().any(|(_, e)| *e == event)
            || row.len() != 3
            || row.get("timeout")?.as_integer() != Some(5)
            || cmd != hook(exe, "kimi", event)
        {
            return None;
        }
        found.push((i, event));
    }
    let remove = !found.is_empty();
    let indices: Vec<_> = found.into_iter().map(|(i, _)| i).collect();
    if remove {
        for i in indices.into_iter().rev() {
            hooks.remove(i);
        }
        if hooks.is_empty() {
            doc.remove("hooks");
        }
    } else {
        for event in events {
            let mut row = Table::new();
            row["event"] = toml_edit::value(event);
            row["command"] = toml_edit::value(hook(exe, "kimi", event));
            row["timeout"] = toml_edit::value(5);
            hooks.push(row);
        }
    }
    Some((
        if remove {
            Action::Remove
        } else {
            Action::Install
        },
        doc.to_string().into_bytes(),
    ))
}
fn hook(exe: &str, source: &str, event: &str) -> String {
    format!("\"{exe}\" --subagent-hook {source} {event}")
}
fn hooks(tool: Tool, raw: &[u8], exe: &str) -> Change {
    match tool {
        Tool::Kimi => kimi(raw, exe),
        Tool::Agy => {
            let mut handlers = json!({});
            for name in ["SessionStart", "PreInvocation", "Stop"] {
                handlers[name] =
                    json!([{"type":"command","command":hook(exe,"agy",name),"timeout":5}]);
            }
            block(raw, "fardock-antigravity", handlers, false, false)
        }
        Tool::Grok | Tool::Pi => {
            let (content, empty) = if tool == Tool::Grok {
                let mut handlers = json!({});
                for name in [
                    "SessionStart",
                    "UserPromptSubmit",
                    "PermissionRequest",
                    "PostToolUse",
                    "Stop",
                ] {
                    handlers[name] = json!([{"hooks":[{"type":"command","command":hook(exe,"grok",name),"timeout":5}]}]);
                }
                (
                    serde_json::to_string_pretty(&json!({"hooks":handlers})).ok()?,
                    "{}",
                )
            } else {
                (
                    include_str!("pi.ts").replace("__BINARY__", &serde_json::to_string(exe).ok()?),
                    "export default function () {}\n",
                )
            };
            if raw == content.as_bytes() {
                Some((Action::Remove, empty.as_bytes().to_vec()))
            } else if raw.is_empty() || raw == empty.as_bytes() {
                Some((Action::Install, content.into_bytes()))
            } else {
                None
            }
        }
        _ => None,
    }
}
fn status(layout: &Profile, raw: &[u8], exe: &str, remove: bool) -> Change {
    match layout {
        Profile::Agy(v) => {
            let cmd = format!("\"{exe}\" --agy-statusline {}", v.encode());
            block(
                raw,
                "statusLine",
                json!({"type":"command","enabled":true,"stack_with_default":v.mode==2,"command":cmd}),
                true,
                remove || v.mode == 0,
            )
        }
        Profile::Claude(v) => {
            let mut a = Appearance::default();
            a.claude_status.clone_from(v);
            a.claude_status.enabled = true;
            let cmd = format!("\"{exe}\" --claude-statusline {}", a.claude_status_line()?);
            block(
                raw,
                "statusLine",
                json!({"type":"command","command":cmd,"padding":0}),
                true,
                remove,
            )
        }
        Profile::Codex(fields) => codex(raw, fields, remove),
    }
}
impl Review {
    pub fn prepare(
        tool: Tool,
        path: PathBuf,
        layout: Option<Profile>,
        remove: bool,
        distro: Option<String>,
    ) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let (bytes, exe) = if let Some(name) = distro.as_deref() {
            wsl::read(name, tool, &exe)?
        } else {
            (
                inspect_cli_config(&path).ok()?,
                exe.to_str()?.replace('\\', "/"),
            )
        };
        if !crate::terminal::safe_argument(&exe)
            || exe.contains(['$', char::from(96)])
            || bytes.as_ref().is_some_and(Vec::is_empty)
                && !matches!(tool, Tool::Kimi | Tool::Codex)
        {
            return None;
        }
        let before = bytes.map(Zeroizing::new);
        let raw = before.as_ref().map_or(&[][..], |b| b.as_slice());
        let (action, mut after) = if let Some(v) = &layout {
            status(v, raw, &exe, remove)?
        } else {
            hooks(tool, raw, &exe)?
        };
        if action == Action::Remove && after.is_empty() && matches!(tool, Tool::Kimi | Tool::Codex)
        {
            after.push(b'\n');
        }
        Some(Self {
            tool,
            path,
            layout,
            action,
            before,
            after: Zeroizing::new(after),
            distro,
        })
    }
    pub fn apply(self) -> bool {
        if self.action == Action::Same {
            return false;
        }
        let original = self.before.as_ref().map(|b| b.as_slice());
        if let Some(name) = self.distro.as_deref() {
            return wsl::apply(name, self.tool, original, &self.after);
        }
        let Some(stamp) = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
        else {
            return false;
        };
        let backup = self
            .path
            .with_added_extension(format!("fardock-{}.bak", stamp.as_nanos()));
        apply_cli_config(&self.path, original, &self.after, &backup).is_ok()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_cancel_changed_file_and_apply_are_isolated() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("hooks.json");
        let original = br#"{"other":{"value":12345678901234567890}}"#;
        std::fs::write(&file, original)?;
        let inspect = || Review::prepare(Tool::Agy, file.clone(), None, false, None).unwrap();
        drop(inspect());
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
        let plan = inspect();
        std::fs::write(&file, b"{}")?;
        assert!(!plan.apply());
        assert_eq!(std::fs::read(&file)?, b"{}");
        std::fs::write(&file, original)?;
        assert!(inspect().apply());
        assert_eq!(inspect().action, Action::Remove);
        assert!(inspect().apply());
        let restored = std::fs::read_to_string(&file)?;
        assert!(restored.contains("12345678901234567890"));
        assert!(!restored.contains("fardock-antigravity"));
        Ok(())
    }
    #[test]
    fn kimi_can_reinstall_after_last_group_is_removed() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("config.toml");
        for action in [Action::Install, Action::Remove, Action::Install] {
            let plan = Review::prepare(Tool::Kimi, file.clone(), None, false, None).unwrap();
            assert_eq!(plan.action, action);
            assert!(plan.apply());
        }
        Ok(())
    }
    #[test]
    fn hook_roundtrips_and_conflicts() {
        for tool in EXTRA {
            let (_, bytes) = hooks(tool, b"", "C:/Far Dock/test.exe").unwrap();
            assert!(hooks(tool, &bytes, "C:/elsewhere.exe").is_none());
            let (action, restored) = hooks(tool, &bytes, "C:/Far Dock/test.exe").unwrap();
            assert_eq!(action, Action::Remove);
            assert_eq!(
                hooks(tool, &restored, "C:/Far Dock/test.exe").unwrap().0,
                Action::Install
            );
        }
    }
    #[test]
    fn preserves_unrelated_values_and_rejects_foreign_commands() {
        let a = Appearance::default();
        for layout in [
            Profile::Claude(a.claude_status),
            Profile::Codex(a.status),
            Profile::Agy({
                let mut v = agy::Layout::default();
                v.mode = 2;
                v
            }),
        ] {
            let toml = matches!(layout, Profile::Codex(_));
            let initial = if toml { "x = 42\n" } else { r#"{"x":42}"# };
            let foreign = if toml {
                "[tui]\nstatus_line=['custom']"
            } else {
                r#"{"statusLine":{"command":"custom"}}"#
            };
            assert!(status(&layout, foreign.as_bytes(), "test", false).is_none());
            let (_, bytes) = status(&layout, initial.as_bytes(), "test", false).unwrap();
            assert_eq!(
                status(&layout, &bytes, "test", false).unwrap().0,
                Action::Same
            );
            let (act, restored) = status(&layout, &bytes, "test", true).unwrap();
            assert_eq!(act, Action::Remove);
            assert!(String::from_utf8(restored).unwrap().contains("42"));
        }
    }
}
