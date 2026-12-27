//! Explicit previews only. No commands or destination file names come from a profile.
use super::*;
use super::{HookModule as M, HookStatus as S, registration::Selection};
use crate::{
    local_fs::{apply_cli_config, inspect_cli_config},
    subagents::setup::Fields,
};
use serde_json::{Value, json, value::to_raw_value};
use std::{path::Path, time::SystemTime};

#[derive(Clone)]
pub(super) struct Overview {
    pub path: PathBuf,
    pub status: S,
    pub items: Vec<(M, S)>,
    pub isolated: bool,
    pub renamed: bool,
    /// Set when `Conflict` can be repaired: the other installations being replaced.
    pub repair: Option<Vec<String>>,
}
struct Isolation {
    path: PathBuf,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Zeroizing<Vec<u8>>,
    changed: bool,
}
use toml_edit::{DocumentMut, Item, Table};
use zeroize::Zeroizing;

pub(crate) struct Review {
    pub(super) tool: Tool,
    pub(super) path: PathBuf,
    pub(super) requested: PathBuf,
    pub(super) distro: Option<String>,
    pub(super) action: Action,
    pub(super) renamed: bool,
    pub(super) module: Option<M>,
    /// Confirmed replacement of another installation's callbacks.
    pub(super) takeover: Option<Vec<String>>,
    /// Disable the duplicate original-edition file, keep the current one.
    pub(super) duplicate: bool,
    isolation: Option<Isolation>,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Zeroizing<Vec<u8>>,
    pub(super) layout: Option<Profile>,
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
    let marker = "# CLI-Manager · tui.status_line";
    let legacy_marker = "# FarDock · tui.status_line";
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
        let suffix = arr.decor().suffix()?.as_str()?.trim();
        if suffix != marker && suffix != legacy_marker {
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
fn status(layout: &Profile, raw: &[u8], exe: &str, remove: bool) -> Change {
    match layout {
        Profile::Agy(v) => {
            let cmd = format!("{} --agy-statusline {}", quoted_program(exe), v.encode());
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
            let cmd = format!(
                "{} --claude-statusline {}",
                quoted_program(exe),
                a.claude_status_line()?
            );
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
fn local_snapshot(path: &Path, create_parent: bool) -> Result<Option<Vec<u8>>, S> {
    let parent = path.parent().ok_or(S::Missing)?;
    if create_parent {
        let root = parent.parent().ok_or(S::Missing)?;
        let _held = crate::local_fs::lock_cli_directory(root).map_err(|_| S::Missing)?;
        if !parent.try_exists().map_err(|_| S::Error)? {
            return Ok(None);
        }
    } else if crate::local_fs::lock_cli_directory(parent).is_err() {
        return Err(S::Missing);
    }
    inspect_cli_config(path).map_err(|_| S::Error)
}

fn managed_parent(tool: Tool, path: &Path) -> bool {
    match tool {
        Tool::Pi => {
            path.ends_with("extensions/fardock.ts")
                || path.ends_with("extensions/cli-manager-hook.ts")
        }
        Tool::Grok => {
            path.ends_with("hooks/fardock.json") || path.ends_with("hooks/cli-manager.json")
        }
        Tool::Agy => path.ends_with("config/hooks.json"),
        Tool::OpenCode => {
            path.ends_with("plugins/fardock.js") || path.ends_with("plugins/cli-manager-hook.js")
        }
        _ => false,
    }
}

// Reuse the original file in place. Never leave two active extensions/sets of hooks.
fn alternate(tool: Tool) -> Option<(&'static str, &'static str)> {
    match tool {
        Tool::Pi => Some((
            "cli-manager-hook.ts",
            ".pi/agent/extensions/cli-manager-hook.ts",
        )),
        Tool::Grok => Some(("cli-manager.json", ".grok/hooks/cli-manager.json")),
        Tool::OpenCode => Some((
            "cli-manager-hook.js",
            ".config/opencode/plugins/cli-manager-hook.js",
        )),
        _ => None,
    }
}

fn target_for(tool: Tool, path: &Path) -> Option<&'static str> {
    if let Some((name, target)) = alternate(tool)
        && path.ends_with(name)
    {
        return Some(target);
    }
    wsl::hook_target(tool)
}

fn write(path: &Path, original: Option<&[u8]>, after: &[u8]) -> bool {
    let Ok(stamp) = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) else {
        return false;
    };
    let backup = path.with_added_extension(format!("fardock-{}.bak", stamp.as_nanos()));
    apply_cli_config(path, original, after, &backup).is_ok()
}

fn safe_exe(exe: &str) -> bool {
    if cfg!(target_os = "macos") {
        return Path::new(exe).is_absolute() && !exe.chars().any(char::is_control);
    }
    crate::terminal::safe_argument(exe) && !exe.contains(['$', char::from(96)])
}
fn local_program(path: &Path) -> Option<String> {
    let raw = path.to_str()?;
    Some(if cfg!(windows) {
        raw.replace('\\', "/")
    } else {
        raw.to_owned()
    })
}
fn bytes(raw: &Option<Zeroizing<Vec<u8>>>) -> Option<&[u8]> {
    raw.as_ref().map(|v| v.as_slice())
}
const GROK_CONFIG: &str = ".grok/config.toml";
impl Review {
    pub(super) fn prepare(
        tool: Tool,
        path: PathBuf,
        layout: Profile,
        remove: bool,
        distro: Option<String>,
    ) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let (original, exe) = if let Some(name) = distro.as_deref() {
            wsl::read(name, wsl::target(tool)?, &exe)?
        } else {
            (inspect_cli_config(&path).ok()?, local_program(&exe)?)
        };
        if !safe_exe(&exe) || original.as_ref().is_some_and(Vec::is_empty) && tool != Tool::Codex {
            return None;
        }
        let before = original.map(Zeroizing::new);
        let (action, mut after) =
            status(&layout, bytes(&before).unwrap_or_default(), &exe, remove)?;
        if action == Action::Remove && after.is_empty() && tool == Tool::Codex {
            after.push(b'\n');
        }
        Some(Self {
            tool,
            requested: path.clone(),
            path,
            distro,
            action,
            renamed: false,
            before,
            after: Zeroizing::new(after),
            layout: Some(layout),
            module: None,
            takeover: None,
            duplicate: false,
            isolation: None,
        })
    }

    pub(super) fn hook(
        tool: Tool,
        path: PathBuf,
        distro: Option<String>,
        selection: Selection,
    ) -> Result<(Overview, Self), S> {
        Self::plan_hook(tool, path, distro, selection, false)
    }

    /// Repair a conflict caused by verified callbacks of another CLI-Manager installation.
    pub(super) fn take_over(
        tool: Tool,
        path: PathBuf,
        distro: Option<String>,
    ) -> Result<(Overview, Self), S> {
        let selection = Selection {
            module: None,
            remove: false,
        };
        Self::plan_hook(tool, path, distro, selection, true)
    }

    /// Status shown on the card. A repairable conflict is still a conflict.
    pub(super) fn inspect(
        tool: Tool,
        path: PathBuf,
        distro: Option<String>,
    ) -> Result<Overview, S> {
        let selection = Selection {
            module: None,
            remove: false,
        };
        match Self::hook(tool, path.clone(), distro.clone(), selection) {
            Err(S::Conflict) => {
                let (mut info, plan) =
                    Self::take_over(tool, path, distro).map_err(|_| S::Conflict)?;
                info.status = S::Conflict;
                info.items.iter_mut().for_each(|v| v.1 = S::Conflict);
                info.repair = plan.takeover;
                Ok(info)
            }
            result => result.map(|v| v.0),
        }
    }

    fn plan_hook(
        tool: Tool,
        path: PathBuf,
        distro: Option<String>,
        selection: Selection,
        takeover: bool,
    ) -> Result<(Overview, Self), S> {
        let binary = std::env::current_exe().map_err(|_| S::Error)?;
        let snapshot = |file: &Path| -> Result<_, S> {
            if let Some(name) = distro.as_deref() {
                wsl::read(name, target_for(tool, file).ok_or(S::Unsupported)?, &binary)
                    .ok_or(S::Error)
            } else {
                Ok((
                    local_snapshot(file, managed_parent(tool, file))?,
                    local_program(&binary).ok_or(S::Error)?,
                ))
            }
        };
        let requested = path.clone();
        let mut path = path;
        let (mut original, exe) = snapshot(&path)?;
        let mut retire = None;
        if let Some((name, _)) = alternate(tool)
            && !path.ends_with(name)
        {
            let other = path.with_file_name(name);
            let (legacy, program) = snapshot(&other)?;
            if program != exe {
                return Err(S::Conflict);
            }
            let inactive = |bytes: &[u8]| {
                matches!(
                    (tool, bytes),
                    (Tool::Pi, b"export default function () {}\n") | (Tool::Grok, b"{}")
                )
            };
            if let Some(other_bytes) = legacy {
                if original.as_deref().is_none_or(inactive) {
                    path = other;
                    original = Some(other_bytes);
                } else if !inactive(&other_bytes) {
                    if !takeover {
                        return Err(S::Conflict);
                    }
                    // Keep the current file only if it is ours, then retire the duplicate.
                    let plan = |raw: &[u8], remove, takeover| {
                        let selection = Selection {
                            module: None,
                            remove,
                        };
                        registration::plan_for(
                            tool,
                            raw,
                            &exe,
                            selection,
                            distro.as_deref(),
                            takeover,
                        )
                        .ok_or(S::Conflict)
                    };
                    plan(original.as_deref().unwrap_or_default(), false, false)?;
                    let edit = plan(&other_bytes, true, true)?;
                    if !inactive(&edit.after) {
                        return Err(S::Conflict);
                    }
                    path = other;
                    original = Some(other_bytes);
                    retire = Some(edit);
                }
            }
        }
        if !safe_exe(&exe) {
            return Err(S::Unsupported);
        }
        if original.as_ref().is_some_and(Vec::is_empty) && tool != Tool::Kimi {
            return Err(S::Conflict);
        }
        let before = original.map(Zeroizing::new);
        let duplicate = retire.is_some();
        let edit = retire
            .or_else(|| {
                registration::plan_for(
                    tool,
                    bytes(&before).unwrap_or_default(),
                    &exe,
                    selection,
                    distro.as_deref(),
                    takeover,
                )
            })
            .ok_or(S::Conflict)?;
        let summary = edit.summary();
        let mut overview = Overview {
            path: path.clone(),
            status: summary,
            items: edit.items,
            isolated: false,
            renamed: edit.renamed,
            repair: None,
        };
        let mut isolation = None;
        if tool == Tool::Grok {
            let file = path
                .parent()
                .and_then(Path::parent)
                .ok_or(S::Missing)?
                .join("config.toml");
            let original = if let Some(name) = distro.as_deref() {
                wsl::read(name, GROK_CONFIG, &binary).ok_or(S::Error)?.0
            } else {
                local_snapshot(&file, false)?
            }
            .map(Zeroizing::new);
            let (isolated, after) =
                registration::grok_isolation(bytes(&original).unwrap_or_default())
                    .ok_or(S::Conflict)?;
            overview.isolated = isolated;
            if !isolated && summary == S::Installed {
                overview.status = S::Partial;
            }
            if !selection.remove {
                isolation = Some(Isolation {
                    path: file,
                    before: original,
                    after: Zeroizing::new(after),
                    changed: !isolated,
                });
            }
        }
        let selected = if let Some(module) = selection.module {
            overview
                .items
                .iter()
                .find(|v| v.0 == module)
                .ok_or(S::Unsupported)?
                .1
        } else {
            overview.status
        };
        let action = if duplicate {
            Action::Update
        } else if selection.remove {
            if selected == S::Absent {
                Action::Same
            } else {
                Action::Remove
            }
        } else if selected == S::Installed && !isolation.as_ref().is_some_and(|v| v.changed) {
            Action::Same
        } else if selected == S::Absent {
            Action::Install
        } else {
            Action::Update
        };
        Ok((
            overview,
            Self {
                tool,
                requested,
                path,
                distro,
                action,
                renamed: edit.renamed,
                layout: None,
                before,
                after: Zeroizing::new(edit.after),
                module: selection.module,
                takeover: takeover.then_some(edit.others),
                duplicate,
                isolation,
            },
        ))
    }

    pub(super) fn apply(self) -> bool {
        if self.action == Action::Same {
            return false;
        }
        let original = bytes(&self.before);
        let hook = self.layout.is_none();
        if hook {
            let Ok(program) = std::env::current_exe() else {
                return false;
            };
            if self.action != Action::Remove && crate::subagents::hook_compat::transient(&program) {
                return false;
            }
            // A second registration or the old bundle could have appeared during confirmation.
            let selection = Selection {
                module: self.module,
                remove: self.action == Action::Remove,
            };
            let Ok((_, fresh)) = Self::plan_hook(
                self.tool,
                self.requested.clone(),
                self.distro.clone(),
                selection,
                self.takeover.is_some(),
            ) else {
                return false;
            };
            if fresh.path != self.path
                || fresh.before != self.before
                || fresh.after != self.after
                || fresh.action != self.action
            {
                return false;
            }
        }
        let mut _held = None;
        if hook && self.distro.is_none() && managed_parent(self.tool, &self.path) {
            let Some(parent) = self.path.parent() else {
                return false;
            };
            let Some(root) = parent.parent() else {
                return false;
            };
            let Ok(lock) = crate::local_fs::lock_cli_directory(root) else {
                return false;
            };
            if original.is_none() && matches!(parent.try_exists(), Ok(false)) {
                #[cfg(target_os = "macos")]
                {
                    let (Some(dir), Some(name)) = (lock.last(), parent.file_name()) else {
                        return false;
                    };
                    if crate::platform::safe_fs::create_directory_at(dir, name).is_err() {
                        return false;
                    }
                }
                #[cfg(not(target_os = "macos"))]
                if std::fs::create_dir(parent).is_err() {
                    return false;
                }
            }
            _held = Some(lock);
        }
        if let Some(iso) = self.isolation {
            // Check both snapshots before applying. Write isolation first: if the JSON write
            // races, Grok must never run other vendors' hooks due to a partial installation.
            let Ok(exe) = std::env::current_exe() else {
                return false;
            };
            let read = |target: &str, path: &Path| match self.distro.as_deref() {
                Some(name) => wsl::read(name, target, &exe).map(|v| v.0),
                None => inspect_cli_config(path).ok(),
            };
            if read(
                target_for(self.tool, &self.path).expect("Grok hook path"),
                &self.path,
            )
            .as_ref()
            .map(|v| v.as_deref())
                != Some(original)
                || read(GROK_CONFIG, &iso.path).as_ref().map(|v| v.as_deref())
                    != Some(bytes(&iso.before))
            {
                return false;
            }
            if iso.changed {
                let ok = match self.distro.as_deref() {
                    Some(name) => wsl::apply(name, GROK_CONFIG, bytes(&iso.before), &iso.after),
                    None => write(&iso.path, bytes(&iso.before), &iso.after),
                };
                if !ok {
                    return false;
                }
            }
            if original == Some(self.after.as_slice()) {
                return true;
            }
        }
        if let Some(name) = self.distro.as_deref() {
            let target = if hook {
                target_for(self.tool, &self.path)
            } else {
                wsl::target(self.tool)
            };
            return target.is_some_and(|path| wsl::apply(name, path, original, &self.after));
        }
        write(&self.path, original, &self.after)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_native_hooks_use_literal_arguments_and_protect_foreign_entries() -> anyhow::Result<()> {
        let root = tempfile::tempdir_in("/tmp")?;
        let binary = "/Applications/Manager's $HOME \u{60}dir\u{60}/cli-manager";
        assert!(safe_exe(binary));
        assert!(!safe_exe("relative"));
        assert!(!safe_exe("/bad\npath"));
        assert_eq!(shlex::split(&quoted_program(binary)).unwrap(), [binary]);
        for (tool, relative) in EXTRA.into_iter().zip([
            "config.toml",
            "extensions/fardock.ts",
            "hooks/fardock.json",
            "config/hooks.json",
            "plugins/fardock.js",
        ]) {
            let base = root.path().join(tool.command());
            std::fs::create_dir(&base)?;
            let path = base.join(relative);
            let inspect = |remove| {
                Review::hook(
                    tool,
                    path.clone(),
                    None,
                    Selection {
                        module: None,
                        remove,
                    },
                )
                .unwrap()
            };
            let (first, plan) = inspect(false);
            assert_eq!(first.status, S::Absent);
            assert!(!path.exists());
            assert!(plan.apply());
            assert_eq!(inspect(false).0.status, S::Installed);
            let (_, plan) = inspect(true);
            assert!(plan.apply());
            assert_eq!(inspect(false).0.status, S::Absent);
            let (_, plan) = inspect(false);
            std::fs::write(&path, "changed")?;
            assert!(!plan.apply());
            assert_eq!(std::fs::read(&path)?, b"changed");
        }
        Ok(())
    }
    #[test]
    fn preview_cancel_changed_file_and_apply_are_isolated() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("hooks.json");
        let original = br#"{"other":{"value":12345678901234567890}}"#;
        std::fs::write(&file, original)?;
        let inspect = |remove| {
            Review::hook(
                Tool::Agy,
                file.clone(),
                None,
                Selection {
                    module: None,
                    remove,
                },
            )
            .unwrap()
            .1
        };
        drop(inspect(false));
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
        let plan = inspect(false);
        std::fs::write(&file, b"{}")?;
        assert!(!plan.apply());
        assert_eq!(std::fs::read(&file)?, b"{}");
        std::fs::write(&file, original)?;
        assert!(inspect(false).apply());
        assert_eq!(inspect(true).action, Action::Remove);
        assert!(inspect(true).apply());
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
            let plan = Review::hook(
                Tool::Kimi,
                file.clone(),
                None,
                Selection {
                    module: None,
                    remove: action == Action::Remove,
                },
            )
            .unwrap()
            .1;
            assert_eq!(plan.action, action);
            assert!(plan.apply());
        }
        Ok(())
    }
    #[test]
    fn hook_roundtrips_and_conflicts() {
        for tool in EXTRA {
            let edit = |raw: &[u8], remove| {
                registration::plan(
                    tool,
                    raw,
                    "C:/Far Dock/test.exe",
                    Selection {
                        module: None,
                        remove,
                    },
                )
                .unwrap()
            };
            let installed = edit(b"", false);
            assert_eq!(installed.summary(), S::Absent);
            assert!(
                registration::plan(
                    tool,
                    &installed.after,
                    "C:/elsewhere.exe",
                    Selection {
                        module: None,
                        remove: true
                    }
                )
                .is_none()
            );
            let removed = edit(&installed.after, true);
            assert_eq!(removed.summary(), S::Installed);
            assert_eq!(edit(&removed.after, false).summary(), S::Absent);
            for module in registration::modules(tool) {
                let partial = registration::plan(
                    tool,
                    &installed.after,
                    "C:/Far Dock/test.exe",
                    Selection {
                        module: Some(*module),
                        remove: true,
                    },
                )
                .unwrap();
                let repair = edit(&partial.after, false);
                assert_eq!(repair.summary(), S::Partial);
                assert_eq!(edit(&repair.after, false).summary(), S::Installed);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn renamed_hook_matches_only_previous_sibling_and_exact_templates() {
        for tool in EXTRA {
            let plan = |raw: &[u8], exe, module, remove| {
                registration::plan(tool, raw, exe, Selection { module, remove })
            };
            let exe = "C:/My CLI/cli-manager.exe";
            let old = plan(b"", "C:/My CLI/fardock.exe", None, false).unwrap();
            let fresh = plan(b"", exe, None, false).unwrap();
            let one = plan(&old.after, exe, Some(M::Start), false).unwrap();
            assert!(one.renamed && one.summary() == S::Partial);
            let rest = plan(&one.after, exe, None, false).unwrap();
            assert!(rest.items.contains(&(M::Start, S::Installed)));
            if !matches!(tool, Tool::Pi | Tool::OpenCode) {
                assert!(rest.items.contains(&(M::Stop, S::Partial)));
            }
            let fixed = plan(&rest.after, exe, None, false).unwrap();
            assert!(!fixed.renamed);
            assert_eq!(fixed.summary(), S::Installed);
            let expected = plan(&fresh.after, exe, None, false).unwrap();
            assert_eq!(fixed.after, expected.after);
            let removed = plan(&old.after, exe, None, true).unwrap();
            assert_eq!(
                plan(&removed.after, exe, None, false).unwrap().summary(),
                S::Absent
            );
            let modified = if tool == Tool::Agy {
                // The special-path launcher encodes the executable rather than interpolating it.
                std::str::from_utf8(&old.after).unwrap().replacen(
                    "-EncodedCommand ",
                    "-EncodedCommand X",
                    1,
                )
            } else {
                std::str::from_utf8(&old.after)
                    .unwrap()
                    .replacen("fardock.exe", "different.exe", 1)
            };
            assert_ne!(modified.as_bytes(), old.after);
            for remove in [false, true] {
                assert!(plan(&old.after, "C:/Other/cli-manager.exe", None, remove).is_none());
                assert!(plan(modified.as_bytes(), exe, None, remove).is_none());
            }
        }
    }
    #[test]
    fn kimi_repair_completes_only_selected_pair() {
        let initial = br#"# existing user callback
[[hooks]]
event = "Stop"
command = "user --source other"

[[hooks]]
event = "PermissionRequest"
command = '"fd.exe" --subagent-hook kimi PermissionRequest'
timeout = 5
"#;
        let selection = Selection {
            module: Some(M::Attention),
            remove: false,
        };
        let repair = registration::plan(Tool::Kimi, initial, "fd.exe", selection).unwrap();
        assert!(repair.items.contains(&(M::Attention, S::Partial)));
        let text = std::str::from_utf8(&repair.after).unwrap();
        assert!(text.contains("user --source other"));
        assert!(text.contains("PermissionResult"));
        assert!(!text.contains("TurnStarted"));
        let remove = registration::plan(
            Tool::Kimi,
            &repair.after,
            "fd.exe",
            Selection {
                remove: true,
                ..selection
            },
        )
        .unwrap();
        assert!(remove.items.contains(&(M::Attention, S::Installed)));
        let plain = std::str::from_utf8(&remove.after).unwrap();
        assert!(plain.contains("user --source other"));
        assert!(!plain.contains("Permission"));
    }
    #[test]
    fn agy_conflicting_owner_and_ambiguous_json_are_never_changed() {
        for raw in [
            r#"{"fardock-antigravity":{"Stop":[{"command":"other"}]}}"#,
            r#"{"fardock-antigravity":{},"fardock-antigravity":{}}"#,
            r#"{"fardock-antigravity":{"Other":[]}}"#,
        ] {
            for remove in [true, false] {
                assert!(
                    registration::plan(
                        Tool::Agy,
                        raw.as_bytes(),
                        "fd.exe",
                        Selection {
                            module: None,
                            remove
                        }
                    )
                    .is_none()
                );
            }
        }
    }
    #[test]
    fn original_filenames_are_previewed_rechecked_and_backed_up_in_place() -> anyhow::Result<()> {
        for (tool, name) in [
            (Tool::Pi, "extensions/fardock.ts"),
            (Tool::Grok, "hooks/fardock.json"),
        ] {
            let root = tempfile::tempdir()?;
            let requested = root.path().join(name);
            let file = requested.with_file_name(alternate(tool).unwrap().0);
            std::fs::create_dir(file.parent().unwrap())?;
            let exe = local_program(&std::env::current_exe()?).unwrap();
            let content = if tool == Tool::Pi {
                include_str!("pi_legacy.ts").replace("__BINARY__", &serde_json::to_string(&exe)?)
            } else {
                let cmd = crate::subagents::hook_compat::original_command(&exe, "grok", "Stop");
                json!({"hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":cmd,"timeout":15}]}]}}).to_string()
            };
            std::fs::write(&file, &content)?;
            let inspect = |remove| {
                Review::hook(
                    tool,
                    requested.clone(),
                    None,
                    Selection {
                        module: None,
                        remove,
                    },
                )
            };
            let (info, stale) = inspect(false).unwrap();
            assert!(info.renamed && info.path == file && !requested.exists());
            assert_eq!(std::fs::read_to_string(&file)?, content);
            std::fs::write(&requested, "foreign")?;
            assert!(!stale.apply());
            assert!(matches!(inspect(false), Err(S::Conflict)));
            assert_eq!(std::fs::read_to_string(&requested)?, "foreign");
            std::fs::remove_file(&requested)?;
            assert!(inspect(false).unwrap().1.apply());
            assert!(!requested.exists());
            assert_eq!(inspect(false).unwrap().0.status, S::Installed);
            let backup = std::fs::read_dir(file.parent().unwrap())?
                .flatten()
                .find(|e| e.path().extension().is_some_and(|s| s == "bak"))
                .unwrap();
            assert_eq!(std::fs::read_to_string(backup.path())?, content);
            assert!(inspect(true).unwrap().1.apply());
            assert_eq!(inspect(false).unwrap().0.status, S::Absent);
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn another_installation_is_replaced_only_after_takeover() -> anyhow::Result<()> {
        use crate::subagents::hook_compat::original_command;
        let old = r"D:\Program Files\Bob's CLI-Manager\cli-manager.exe";
        let row = |event: &str, cmd: &str| {
            format!("[[hooks]]\nevent = \"{event}\"\ncommand = \'\'\'{cmd}\'\'\'\ntimeout = 5\n\n")
        };
        let kimi = format!(
            "{}{}{}",
            row(
                "TurnStarted",
                &original_command(old, "kimi", "UserPromptSubmit")
            ),
            row("Stop", &original_command(old, "kimi", "Stop")),
            row("Stop", "user --source other"),
        );
        let grok = json!({"hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":original_command(old,"grok","Stop"),"timeout":15}]}]}}).to_string();
        let fresh = |tool| super::super::test_registration(tool, &old.replace('\\', "/"));
        for (tool, name, content, keep) in [
            (
                Tool::Kimi,
                "config.toml",
                kimi.into_bytes(),
                "user --source other",
            ),
            (Tool::Grok, "hooks/cli-manager.json", grok.into_bytes(), ""),
            (Tool::Kimi, "config.toml", fresh(Tool::Kimi), ""),
            (Tool::Grok, "hooks/fardock.json", fresh(Tool::Grok), ""),
            (Tool::Pi, "extensions/fardock.ts", fresh(Tool::Pi), ""),
            (Tool::Agy, "config/hooks.json", fresh(Tool::Agy), ""),
        ] {
            let root = tempfile::tempdir()?;
            let file = root.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(&file, &content)?;
            let requested = match tool {
                Tool::Grok => file.with_file_name("fardock.json"),
                _ => file.clone(),
            };
            let strict = |remove| {
                let selection = Selection {
                    module: None,
                    remove,
                };
                Review::hook(tool, requested.clone(), None, selection)
            };
            assert!(matches!(strict(false), Err(S::Conflict)));
            assert!(matches!(strict(true), Err(S::Conflict)));
            let info = Review::inspect(tool, requested.clone(), None).unwrap();
            assert_eq!(info.status, S::Conflict);
            assert_eq!(info.path, file);
            assert_eq!(info.repair.unwrap(), [old.replace('\\', "/")]);
            assert_eq!(std::fs::read(&file)?, content);

            let stale = Review::take_over(tool, requested.clone(), None).unwrap().1;
            let mut changed = content.clone();
            changed.push(b'\n');
            std::fs::write(&file, &changed)?;
            assert!(!stale.apply());
            assert_eq!(std::fs::read(&file)?, changed);
            std::fs::write(&file, &content)?;

            let plan = Review::take_over(tool, requested.clone(), None).unwrap().1;
            assert!(plan.apply());
            assert_eq!(strict(false).unwrap().0.status, S::Installed);
            let text = std::fs::read_to_string(&file)?;
            assert!(text.contains(keep) && !text.contains("Bob"));
            let backup = std::fs::read_dir(file.parent().unwrap())?
                .flatten()
                .find(|e| {
                    e.path().extension().is_some_and(|s| s == "bak")
                        && e.file_name()
                            .to_string_lossy()
                            .starts_with(&*file.file_name().unwrap().to_string_lossy())
                })
                .unwrap();
            assert_eq!(std::fs::read(backup.path())?, content);
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn takeover_retires_duplicates_but_never_unknown_entries() -> anyhow::Result<()> {
        use crate::subagents::hook_compat::original_command;
        let old = r"D:\Old\cli-manager.exe";
        let exe = local_program(&std::env::current_exe()?).unwrap();
        // Kimi keeps both editions in one file.
        let root = tempfile::tempdir()?;
        let file = root.path().join("config.toml");
        let mut both = super::super::test_registration(Tool::Kimi, &exe);
        both.extend_from_slice(
            format!(
                "\n[[hooks]]\nevent = \"Stop\"\ncommand = \'\'\'{}\'\'\'\ntimeout = 5\n",
                original_command(old, "kimi", "Stop")
            )
            .as_bytes(),
        );
        std::fs::write(&file, both)?;
        let plan = Review::take_over(Tool::Kimi, file.clone(), None).unwrap().1;
        assert!(plan.apply());
        let text = std::fs::read_to_string(&file)?;
        assert_eq!(text.matches("event = \"Stop\"").count(), 1);
        assert!(!text.contains("__hook"));

        // Pi and Grok keep them in two files. The current one must stay untouched.
        for (tool, name) in [
            (Tool::Pi, "extensions/fardock.ts"),
            (Tool::Grok, "hooks/fardock.json"),
        ] {
            let root = tempfile::tempdir()?;
            let file = root.path().join(name);
            let other = file.with_file_name(alternate(tool).unwrap().0);
            std::fs::create_dir(file.parent().unwrap())?;
            let current = super::super::test_registration(tool, &exe);
            std::fs::write(&file, &current)?;
            std::fs::write(
                &other,
                super::super::test_registration(tool, "D:/Old/cli-manager.exe"),
            )?;
            if tool == Tool::Grok {
                std::fs::write(root.path().join("config.toml"), "")?;
            }
            let info = Review::inspect(tool, file.clone(), None).unwrap();
            assert!(info.repair.is_some());
            let plan = Review::take_over(tool, file.clone(), None).unwrap().1;
            assert!(plan.duplicate && plan.path == other);
            assert!(plan.apply());
            assert_eq!(std::fs::read(&file)?, current);
            let info = Review::inspect(tool, file.clone(), None).unwrap();
            assert_eq!((info.status, info.path), (S::Installed, file.clone()));
            std::fs::write(&other, "foreign")?;
            assert!(matches!(
                Review::inspect(tool, file.clone(), None),
                Err(S::Conflict)
            ));
        }

        // Another program, extra arguments, relative or network paths are not ours.
        for cmd in [
            original_command(r"D:\Old\other.exe", "kimi", "Stop"),
            original_command(r"Old\cli-manager.exe", "kimi", "Stop"),
            original_command(r"\\host\share\cli-manager.exe", "kimi", "Stop"),
            original_command(old, "kimi", "Stop") + " extra",
            format!("evil & {}", original_command(old, "kimi", "Stop")),
        ] {
            let raw =
                format!("[[hooks]]\nevent = \"Stop\"\ncommand = \'\'\'{cmd}\'\'\'\ntimeout = 5\n");
            std::fs::write(&file, &raw)?;
            assert!(matches!(
                Review::inspect(Tool::Kimi, file.clone(), None),
                Err(S::Conflict)
            ));
        }
        Ok(())
    }

    #[test]
    fn grok_isolation_snapshot_and_preservation() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let hooks = dir.path().join("hooks/fardock.json");
        let config = dir.path().join("config.toml");
        let inspect = |remove| {
            Review::hook(
                Tool::Grok,
                hooks.clone(),
                None,
                Selection {
                    module: None,
                    remove,
                },
            )
            .unwrap()
        };
        let (_, stale) = inspect(false);
        assert!(!hooks.parent().unwrap().exists());
        std::fs::write(&config, "[compat.claude]\nhooks=true\nother = 42\n")?;
        assert!(!stale.apply());
        assert!(!hooks.exists());
        assert!(inspect(false).1.apply());
        let protected = std::fs::read_to_string(&config)?;
        assert!(protected.contains("other = 42"));
        assert_eq!(protected.matches("false").count(), 2);
        let (info, remove) = inspect(true);
        assert_eq!(info.status, S::Installed);
        assert!(info.isolated);
        assert!(remove.apply());
        assert_eq!(protected, std::fs::read_to_string(&config)?);
        assert_eq!(inspect(false).0.status, S::Absent);
        Ok(())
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

        // Legacy Antigravity statusLine args (c012345 / n012345) must upgrade cleanly to hex args.
        let mut agy_new = agy::Layout::default();
        agy_new.mode = 1;
        for legacy_arg in ["c012345", "n024"] {
            let legacy = json!({
                "x": 42,
                "statusLine": {
                    "type": "command",
                    "enabled": true,
                    "stack_with_default": false,
                    "command": format!("\"test\" --agy-statusline {legacy_arg}")
                }
            })
            .to_string();
            let (act, upgraded) = status(
                &Profile::Agy(agy_new.clone()),
                legacy.as_bytes(),
                "test",
                false,
            )
            .unwrap();
            assert_eq!(act, Action::Update);
            let parsed: Value = serde_json::from_slice(&upgraded).unwrap();
            assert_eq!(parsed["x"], 42);
            let cmd = parsed["statusLine"]["command"].as_str().unwrap();
            assert!(cmd.starts_with("\"test\" --agy-statusline "));
            let (act, removed) = status(
                &Profile::Agy(agy_new.clone()),
                legacy.as_bytes(),
                "test",
                true,
            )
            .unwrap();
            assert_eq!(act, Action::Remove);
            let removed_doc: Value = serde_json::from_slice(&removed).unwrap();
            assert!(removed_doc.get("statusLine").is_none() && removed_doc["x"] == 42);
        }
    }
}
