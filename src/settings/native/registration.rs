//! Inspect exact native registrations. Never infer ownership from an event name alone.
use crate::subagents::hook_compat;
mod compatibility;
use super::{HookModule as M, HookStatus as S, Tool, previous_hook_program};
use crate::subagents::setup::Fields;
use compatibility::Owner;
use serde_json::{Value, json, value::to_raw_value};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

pub(super) const STANDARD: &[M] = &[
    M::Start,
    M::Running,
    M::Attention,
    M::Stop,
    M::Failure,
    M::Subagent,
];
const PI: &[M] = &[M::Start, M::Running, M::Stop];
pub(super) fn modules(tool: Tool) -> &'static [M] {
    if matches!(tool, Tool::Pi | Tool::Agy | Tool::OpenCode) {
        PI
    } else {
        STANDARD
    }
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub module: Option<M>,
    pub remove: bool,
}

impl Selection {
    fn keep(self, m: M, present: bool) -> bool {
        if self.includes(m) {
            !self.remove
        } else {
            present
        }
    }
    fn includes(self, m: M) -> bool {
        self.module.is_none_or(|v| v == m)
    }
}

pub(super) struct Edit {
    pub items: Vec<(M, S)>,
    pub after: Vec<u8>,
    pub renamed: bool,
    /// Other installations whose callbacks this edit takes over.
    pub others: Vec<String>,
}
impl Edit {
    pub fn summary(&self) -> S {
        let mut states = self.items.iter().map(|v| v.1);
        if states.clone().all(|v| v == S::Installed) {
            S::Installed
        } else if states.all(|v| v == S::Absent) {
            S::Absent
        } else {
            S::Partial
        }
    }
}
fn command(exe: &str, source: &str, event: &str) -> String {
    format!(
        "{} --subagent-hook {source} {event}",
        super::quoted_program(exe)
    )
}
fn state(found: usize, expected: usize) -> S {
    if found == 0 {
        S::Absent
    } else if found == expected {
        S::Installed
    } else {
        S::Partial
    }
}
#[cfg(test)]
pub(super) fn plan(tool: Tool, raw: &[u8], exe: &str, selection: Selection) -> Option<Edit> {
    plan_for(tool, raw, exe, selection, None, false)
}

pub(super) fn plan_for(
    tool: Tool,
    raw: &[u8],
    exe: &str,
    selection: Selection,
    distro: Option<&str>,
    takeover: bool,
) -> Option<Edit> {
    if selection
        .module
        .is_some_and(|v| !modules(tool).contains(&v))
    {
        return None;
    }
    let owner = Owner::new(exe, takeover);
    let mut edit = match tool {
        Tool::Kimi => kimi(raw, &owner, selection),
        Tool::Agy => antigravity(raw, &owner, selection, distro),
        Tool::Grok => grok(raw, &owner, selection),
        Tool::Pi => pi(raw, &owner, selection),
        Tool::OpenCode => opencode(raw, &owner, selection),
        _ => None,
    }?;
    edit.others = owner.others();
    Some(edit)
}

const KIMI: &[(&str, M)] = &[
    ("SessionStart", M::Start),
    ("TurnStarted", M::Running),
    ("PermissionRequest", M::Attention),
    ("PermissionResult", M::Attention),
    ("Stop", M::Stop),
    ("Interrupt", M::Stop),
    ("StopFailure", M::Failure),
    ("SubagentStart", M::Subagent),
    ("SubagentStop", M::Subagent),
];
fn kimi(raw: &[u8], owner: &Owner, selection: Selection) -> Option<Edit> {
    let exe = owner.exe;
    let mut doc = std::str::from_utf8(raw).ok()?.parse::<DocumentMut>().ok()?;
    if !doc.contains_key("hooks") || doc.get("hooks")?.as_array().is_some_and(|a| a.is_empty()) {
        doc["hooks"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let list = doc["hooks"].as_array_of_tables_mut()?;
    let mut outdated = vec![];
    let mut owned = vec![];
    let mut surplus = vec![];
    for (index, row) in list.iter_mut().enumerate() {
        let cmd = row.get("command")?.as_str()?;
        let event = row.get("event")?.as_str()?;
        if !cmd.contains("--subagent-hook kimi ")
            && !(cmd.contains("__hook --source kimi ") && cmd.contains("--owner cli-manager-local"))
        {
            continue;
        }
        let &(native, module) = KIMI.iter().find(|v| v.0 == event)?;
        let repeated = owned.iter().any(|&(_, name, _)| name == native);
        if repeated && !owner.takeover
            || row.len() != 3
            || row.get("timeout")?.as_integer() != Some(5)
        {
            return None;
        }
        let wanted = command(exe, "kimi", native);
        if cmd != wanted {
            let callback = if native == "TurnStarted" {
                "UserPromptSubmit"
            } else {
                native
            };
            if !owner.verify(cmd, |program| {
                cmd == command(program, "kimi", native)
                    || cmd == hook_compat::original_command(program, "kimi", callback)
            }) {
                return None;
            }
            outdated.push(module);
            if selection.includes(module) && !selection.remove {
                row["command"] = toml_edit::value(wanted);
            }
        }
        if repeated {
            // Both editions registered this event. Keep the first verified entry.
            outdated.push(module);
            surplus.push(index);
        } else {
            owned.push((index, native, module));
        }
    }
    let items = STANDARD
        .iter()
        .map(|&m| {
            if outdated.contains(&m) {
                return (m, S::Partial);
            }
            let count = owned.iter().filter(|v| v.2 == m).count();
            (m, state(count, KIMI.iter().filter(|v| v.1 == m).count()))
        })
        .collect();
    if selection.remove {
        surplus.extend(
            owned
                .iter()
                .filter(|v| selection.includes(v.2))
                .map(|v| v.0),
        );
    }
    surplus.sort_unstable();
    for &index in surplus.iter().rev() {
        list.remove(index);
    }
    if !selection.remove {
        for &(event, m) in KIMI {
            if !selection.includes(m) || owned.iter().any(|v| v.1 == event) {
                continue;
            }
            let mut row = Table::new();
            row["event"] = toml_edit::value(event);
            row["command"] = toml_edit::value(command(exe, "kimi", event));
            row["timeout"] = toml_edit::value(5);
            list.push(row);
        }
    }
    if list.is_empty() {
        doc.remove("hooks");
    }
    let mut after = doc.to_string().into_bytes();
    if after.is_empty() {
        after.push(b'\n');
    }
    Some(Edit {
        items,
        after,
        renamed: outdated.into_iter().any(|m| selection.includes(m)),
        others: vec![],
    })
}

fn antigravity(
    raw: &[u8],
    program: &Owner,
    selection: Selection,
    distro: Option<&str>,
) -> Option<Edit> {
    let exe = program.exe;
    const OWNER: &str = "fardock-antigravity";
    let bytes = if raw.is_empty() {
        b"{}".as_slice()
    } else {
        raw
    };
    let mut root =
        serde_json::from_slice::<Fields>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .ok()?
            .0;
    let legacy_owner = "cli-manager-antigravity";
    let owner = if root.contains_key(legacy_owner) {
        if root.contains_key(OWNER) {
            return None;
        }
        legacy_owner
    } else {
        OWNER
    };
    let mut group = if let Some(value) = root.get(owner) {
        serde_json::from_str::<Fields>(value.get()).ok()?.0
    } else {
        Default::default()
    };
    let mut handlers = json!({});
    let mut items = Vec::new();
    let mut renamed = false;
    for (m, event) in [
        (M::Start, "SessionStart"),
        (M::Running, "PreInvocation"),
        (M::Stop, "Stop"),
    ] {
        let mut wanted = compatibility::agy_handler(exe, event, false, distro)?;
        let status = if let Some(line) = group.remove(event) {
            let [fields] = serde_json::from_str::<[Fields; 1]>(line.get()).ok()?;
            if fields.0.len() != 3 {
                return None;
            }
            let existing = serde_json::from_str::<Value>(line.get()).ok()?;
            if existing == wanted {
                S::Installed
            } else {
                let cmd = existing[0]["command"].as_str()?;
                if !program.verify(cmd, |program| {
                    existing
                        == json!([{"type":"command","command":command(program,"agy",event),"timeout":5}])
                        || compatibility::agy_handler(program, event, false, distro).as_ref()
                            == Some(&existing)
                        || (owner == legacy_owner
                            && compatibility::agy_handler(program, event, true, distro).as_ref()
                                == Some(&existing))
                }) {
                    return None;
                }
                if selection.includes(m) {
                    renamed = true;
                } else {
                    wanted = existing;
                }
                S::Partial
            }
        } else {
            S::Absent
        };
        items.push((m, status));
        if selection.keep(m, status != S::Absent) {
            handlers[event] = wanted;
        }
    }
    if !group.is_empty() {
        return None;
    }
    let next = to_raw_value(&handlers).ok()?;
    if handlers.as_object()?.is_empty() {
        root.remove(owner);
    } else {
        root.insert(owner.into(), &next);
    }
    let mut after = vec![];
    if raw.starts_with(b"\xef\xbb\xbf") {
        after.extend_from_slice(b"\xef\xbb\xbf");
    }
    serde_json::to_writer_pretty(&mut after, &root).ok()?;
    Some(Edit {
        items,
        after,
        renamed,
        others: vec![],
    })
}

const GROK: &[(M, &str, &str, &str)] = &[
    (M::Start, "SessionStart", "SessionStart", ""),
    (M::Running, "UserPromptSubmit", "UserPromptSubmit", ""),
    (
        M::Attention,
        "PreToolUse",
        "PermissionRequest",
        "Bash|Edit|Write|MultiEdit",
    ),
    (M::Stop, "Stop", "Stop", ""),
    (M::Failure, "StopFailure", "StopFailure", ""),
    (M::Subagent, "SubagentStart", "SubagentStart", ""),
    (M::Subagent, "SubagentStop", "SubagentStop", ""),
    (M::Subagent, "PreToolUse", "AgentToolStart", "Agent|Task"),
    (M::Subagent, "PostToolUse", "AgentToolStop", "Agent|Task"),
    (M::Subagent, "PreToolUse", "ToolStart", ""),
    (M::Subagent, "PostToolUse", "ToolStop", ""),
];

fn grok_handler(exe: &str, event: &str, matcher: &str) -> Value {
    let mut handler =
        json!({"hooks":[{"type":"command","command":command(exe,"grok",event),"timeout":15}]});
    if !matcher.is_empty() {
        handler["matcher"] = json!(matcher);
    }
    handler
}
fn grok(raw: &[u8], owner: &Owner, selection: Selection) -> Option<Edit> {
    let exe = owner.exe;
    let mut hooks = if raw.is_empty() || raw == b"{}" {
        json!({})
    } else {
        let root = serde_json::from_slice::<Fields>(raw).ok()?.0;
        if root.len() != 1 {
            return None;
        }
        let raw_hooks = root.get("hooks")?.get();
        for groups in serde_json::from_str::<Fields>(raw_hooks).ok()?.0.values() {
            for group in serde_json::from_str::<Vec<Fields>>(groups.get()).ok()? {
                serde_json::from_str::<[Fields; 1]>(group.0.get("hooks")?.get()).ok()?;
            }
        }
        serde_json::from_str::<Value>(raw_hooks).ok()?
    };
    let previous = previous_hook_program(exe);
    let mut renamed = false;
    let mut items = vec![];
    let mut output = json!({});
    for &module in STANDARD {
        let mut found = 0;
        let mut expected = 0;
        let mut outdated = false;
        for &(_, key, event, matcher) in GROK.iter().filter(|v| v.0 == module) {
            let mut wanted = grok_handler(exe, event, matcher);
            let mut present = false;
            if let Some(existing) = hooks.get_mut(key) {
                let entries = existing.as_array_mut()?;
                if let Some(idx) = entries.iter().position(|v| v == &wanted) {
                    entries.remove(idx);
                    found += 1;
                    present = true;
                } else if let Some(idx) = entries
                    .iter()
                    .position(|v| compatibility::grok_match(v, owner, event, matcher))
                {
                    let old = entries.remove(idx);
                    outdated = true;
                    present = true;
                    if !selection.includes(module) {
                        wanted = old;
                    }
                }
            }
            expected += 1;
            if selection.keep(module, present) {
                output
                    .as_object_mut()?
                    .entry(key)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()?
                    .push(wanted);
            }
        }
        let mut status = state(found, expected);
        // The previous bridge installed these two exact legacy callbacks without matchers.
        if module == M::Attention {
            for legacy in ["PermissionRequest", "PostToolUse"] {
                if let Some(entries) = hooks.get_mut(legacy) {
                    let list = entries.as_array_mut()?;
                    let mut old = grok_handler(exe, legacy, "");
                    old["hooks"][0]["timeout"] = json!(5);
                    let prior = previous.as_ref().map(|p| {
                        let mut old = grok_handler(p, legacy, "");
                        old["hooks"][0]["timeout"] = json!(5);
                        old
                    });
                    if let Some(i) = list
                        .iter()
                        .position(|v| v == &old || Some(v) == prior.as_ref())
                    {
                        let entry = list.remove(i);
                        outdated |= entry != old;
                        status = S::Partial;
                        if !selection.includes(module) {
                            output[legacy] = json!([entry]);
                        }
                    }
                }
            }
        }
        if outdated {
            status = S::Partial;
            renamed |= selection.includes(module);
        }
        items.push((module, status));
    }
    if hooks.as_object()?.iter().any(|(k, v)| {
        !v.as_array().is_some_and(Vec::is_empty)
            || !GROK.iter().any(|g| g.1 == k) && k != "PermissionRequest"
    }) {
        return None;
    }
    let after = if output.as_object()?.is_empty() {
        b"{}".to_vec()
    } else {
        serde_json::to_vec_pretty(&json!({"hooks":output})).ok()?
    };
    Some(Edit {
        items,
        after,
        renamed,
        others: vec![],
    })
}

pub(super) fn grok_isolation(raw: &[u8]) -> Option<(bool, Vec<u8>)> {
    let mut doc = std::str::from_utf8(raw).ok()?.parse::<DocumentMut>().ok()?;
    if !doc.contains_key("compat") {
        doc["compat"] = Item::Table(Table::new());
    }
    let compat = doc["compat"].as_table_mut()?;
    let mut isolated = true;
    for vendor in ["claude", "cursor"] {
        if !compat.contains_key(vendor) {
            compat[vendor] = Item::Table(Table::new());
        }
        let table = compat[vendor].as_table_mut()?;
        if let Some(v) = table.get("hooks")
            && !v.as_bool()?
        {
            continue;
        }
        isolated = false;
        table["hooks"] = toml_edit::value(false);
    }
    Some((isolated, doc.to_string().into_bytes()))
}

fn pi(raw: &[u8], owner: &Owner, selection: Selection) -> Option<Edit> {
    let exe = owner.exe;
    const EMPTY: &str = "export default function () {}\n";
    let literal = serde_json::to_string(exe).ok()?;
    let source = |mask: u8, binary: &str| {
        if mask == 0 {
            EMPTY.to_string()
        } else {
            include_str!("pi.ts")
                .replace("__MASK__", &mask.to_string())
                .replace("__BINARY__", binary)
        }
    };
    let mut prior = None;
    let (mut mask, old) = if raw.is_empty() || raw == EMPTY.as_bytes() {
        (0, false)
    } else {
        let normalized = std::str::from_utf8(raw).ok()?.replace("\r\n", "\n");
        let (mask, program, old) = compatibility::pi_template(&normalized)?;
        if let Some(program) = program
            && program != exe
        {
            if previous_hook_program(exe).as_deref() != Some(&program)
                && !hook_compat::missing_bundle(&program, exe)
                && !owner.accept(&program)
            {
                return None;
            }
            prior = Some(serde_json::to_string(&program).ok()?);
        }
        (mask, old)
    };
    let mut items = vec![];
    for (index, &module) in PI.iter().enumerate() {
        let flag = 1 << index;
        items.push((
            module,
            if (old || prior.is_some()) && mask & flag != 0 {
                S::Partial
            } else {
                state(usize::from(mask & flag != 0), 1)
            },
        ));
        if selection.includes(module) {
            if selection.remove {
                mask &= !flag;
            } else {
                mask |= flag;
            }
        }
    }
    Some(Edit {
        items,
        renamed: old || prior.is_some(),
        others: vec![],
        after: source(
            mask,
            if selection.remove {
                prior.as_deref().unwrap_or(&literal)
            } else {
                &literal
            },
        )
        .into_bytes(),
    })
}

fn opencode(raw: &[u8], owner: &Owner, selection: Selection) -> Option<Edit> {
    let exe = owner.exe;
    const EMPTY: &str = "export const FarDockSessionBridge = async () => ({});\n";
    let literal = serde_json::to_string(exe).ok()?;
    let source = |mask: u8, binary: &str| {
        if mask == 0 {
            EMPTY.to_string()
        } else {
            include_str!("opencode.js")
                .replace("__MASK__", &mask.to_string())
                .replace("__BINARY__", binary)
        }
    };
    let mut prior = None;
    let (mut mask, old) = if raw.is_empty() || raw == EMPTY.as_bytes() {
        (0, false)
    } else {
        let normalized = std::str::from_utf8(raw).ok()?.replace("\r\n", "\n");
        let (mask, program, old) = compatibility::opencode_template(&normalized)?;
        if let Some(program) = program
            && program != exe
        {
            if previous_hook_program(exe).as_deref() != Some(&program)
                && !hook_compat::missing_bundle(&program, exe)
                && !owner.accept(&program)
            {
                return None;
            }
            prior = Some(serde_json::to_string(&program).ok()?);
        }
        (mask, old)
    };
    let mut items = vec![];
    for (index, &module) in PI.iter().enumerate() {
        let flag = 1 << index;
        items.push((
            module,
            if (old || prior.is_some()) && mask & flag != 0 {
                S::Partial
            } else {
                state(usize::from(mask & flag != 0), 1)
            },
        ));
        if selection.includes(module) {
            if selection.remove {
                mask &= !flag;
            } else {
                mask |= flag;
            }
        }
    }
    Some(Edit {
        items,
        renamed: old || prior.is_some(),
        others: vec![],
        after: source(
            mask,
            if selection.remove {
                prior.as_deref().unwrap_or(&literal)
            } else {
                &literal
            },
        )
        .into_bytes(),
    })
}

#[cfg(test)]
mod tests;
