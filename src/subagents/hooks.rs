//! 对照原生命令和 matcher 检查；只合并/移除精确归属当前程序的组。
pub(crate) mod legacy;
pub(crate) mod platform;
#[cfg(test)]
mod migration_tests;
use super::setup::Fields;
use crate::{
    local_fs::ConfigIssue as Issue,
    model::Tool,
    settings::{HookModule as M, HookStatus as S},
};
use serde_json::{
    Value, json,
    value::{RawValue, to_raw_value},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use zeroize::Zeroizing;

pub(super) fn modules(tool: Tool) -> [M; 6] {
    use M::*;
    if tool == Tool::Codex {
        [Start, Running, Attention, Stop, Subagent, Feature]
    } else {
        [Start, Running, Attention, Stop, Failure, Subagent]
    }
}

pub(super) struct Analysis {
    pub state_keys: Vec<String>,
    pub items: [(M, S); 6],
    pub managed: bool,
    pub trusted: bool,
    pub renamed: bool,
    pub repeated: usize,
    pub others: Vec<String>,
    pub after: Zeroizing<Vec<u8>>,
}

struct Rule {
    module: M,
    event: &'static str,
    group: Value,
    source: &'static str,
    count: usize,
}
fn group(exe: &Path, source: &str) -> Result<Value, Issue> {
    platform::HookPlatform::primary_group(exe, source)
}

fn legacy_empty_source_module(event: &str) -> Option<M> {
    match event {
        "SessionStart" => Some(M::Start),
        "UserPromptSubmit" => Some(M::Running),
        "Notification" | "PermissionRequest" => Some(M::Attention),
        "PreToolUse" | "PostToolUse" | "SubagentStart" | "SubagentStop" => Some(M::Subagent),
        "Stop" => Some(M::Stop),
        "StopFailure" => Some(M::Failure),
        _ => None,
    }
}

fn rules(tool: Tool, exe: &Path) -> Result<Vec<Rule>, Issue> {
    use M::*;
    let definitions = if tool == Tool::Claude {
        legacy::CLAUDE
    } else {
        legacy::CALLBACKS
    };
    let mut out = Vec::new();
    for &(event, matcher, callback) in definitions {
        let module = match callback {
            "SessionStart" => Start,
            "UserPromptSubmit" => Running,
            "Notification" | "PermissionRequest" => Attention,
            "Stop" => Stop,
            "StopFailure" => Failure,
            _ => Subagent,
        };
        let source = match (tool, callback) {
            (Tool::Claude, "AgentToolStart") => " claude AgentToolStart",
            (Tool::Claude, "AgentToolStop") => " claude AgentToolStop",
            (Tool::Claude, "ToolStart") => " claude ToolStart",
            (Tool::Claude, "ToolStop") => " claude ToolStop",
            (Tool::Claude, _) => " claude",
            _ => " codex",
        };
        let mut template = group(exe, source)?;
        if !matcher.is_empty() {
            template["matcher"] = json!(matcher);
        }
        out.push(Rule {
            module,
            event,
            group: template,
            source,
            count: 0,
        });
    }
    Ok(out)
}

// 只对精确匹配过的命令计算信任值。键序和默认值遵循 Codex 的规范化格式。
pub(super) fn trust_hash(event: &str, group: &Value) -> String {
    let hook = &group["hooks"][0];
    let fields = BTreeMap::from([
        ("type", json!("command")),
        ("command", hook["command"].clone()),
        ("timeout", hook["timeout"].clone()),
        ("async", json!(false)),
    ]);
    let mut data = BTreeMap::from([("event_name", json!(event)), ("hooks", json!([fields]))]);
    if let Some(matcher) = group.get("matcher") {
        data.insert("matcher", matcher.clone());
    }
    format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(&data).expect("JSON fields"))
    )
}

#[cfg(test)]
fn trusted(config: &toml::Table, path: &Path, event: &str, idx: usize, entry: &Value) -> bool {
    let (name, key) = state_key(path, event, idx);
    trusted_key(config, &name, &key, entry)
}
pub(super) fn state_key(path: &Path, event: &str, idx: usize) -> (String, String) {
    let mut name = String::new();
    for c in event.chars() {
        if c.is_ascii_uppercase() && !name.is_empty() {
            name.push('_')
        }
        name.push(c.to_ascii_lowercase());
    }
    let key = format!("{}:{name}:{idx}:0", path.display());
    (name, key)
}
fn trusted_key(config: &toml::Table, name: &str, key: &str, entry: &Value) -> bool {
    let Some(state) = config
        .get("hooks")
        .and_then(|v| v.get("state"))
        .and_then(|v| v.get(key))
    else {
        return false;
    };
    state
        .get("enabled")
        .is_none_or(|e| e.as_bool() == Some(true))
        && state.get("trusted_hash").and_then(|h| h.as_str())
            == Some(trust_hash(name, entry).as_str())
}

pub(super) fn analyze(
    tool: Tool,
    exe: &Path,
    path: &Path,
    bytes: &[u8],
    config: &toml::Table,
    only: Option<M>,
    remove: bool,
) -> Result<Analysis, Issue> {
    analyze_with_takeover(tool, exe, path, bytes, config, only, remove, false)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_with_takeover(
    tool: Tool,
    exe: &Path,
    path: &Path,
    bytes: &[u8],
    config: &toml::Table,
    only: Option<M>,
    remove: bool,
    takeover: bool,
) -> Result<Analysis, Issue> {
    let mut rules = rules(tool, exe)?;
    let old = group(exe, "")?;
    let mut renamed = false;
    let mut others = BTreeSet::new();
    let mut doc =
        serde_json::from_slice::<Fields>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|_| Issue::Format)?
            .0;
    let mut hooks = doc
        .get("hooks")
        .map(|v| serde_json::from_str::<Fields>(v.get()))
        .transpose()
        .map_err(|_| Issue::Format)?
        .unwrap_or_default()
        .0;
    let mut edits = Vec::new();
    let mut managed = false;
    let mut state_keys = Vec::new();
    let mut all_trusted = tool == Tool::Codex;
    let mut outdated = Vec::new();
    let selected = |module| only.is_none_or(|m| m == module);
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "Notification",
        "PermissionRequest",
        "PreToolUse",
        "Stop",
        "StopFailure",
        "SubagentStart",
        "SubagentStop",
        "PostToolUse",
    ] {
        let existing = hooks
            .get(event)
            .map(|v| serde_json::from_str::<Vec<&RawValue>>(v.get()))
            .transpose()
            .map_err(|_| Issue::Format)?
            .unwrap_or_default();
        let mut keep = Vec::new();
        let mut changed = false;
        for (idx, raw) in existing.into_iter().enumerate() {
            let entry: Value = serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?;
            let commands = entry["hooks"].as_array().ok_or(Issue::Format)?;
            let gpui = commands.iter().any(|cmd| {
                cmd["command"]
                    .as_str()
                    .is_some_and(|s| s.contains("--subagent-hook"))
            });
            let original = commands.iter().any(|cmd| {
                cmd["command"].as_str().is_some_and(|s| {
                    s.contains(&format!("__hook --source {} --event ", tool.command()))
                })
            });
            if !gpui && !original {
                keep.push(raw.to_owned());
                continue;
            }
            // 不允许利用重复键把用户自有组误判为托管组。
            let parsed: Fields = serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?;
            serde_json::from_str::<Vec<Fields>>(parsed.0["hooks"].get())
                .map_err(|_| Issue::Format)?;
            let mut matched_other = None;
            if let Some(rule) = rules.iter_mut().find(|r| {
                if commands.len() != 1 || r.event != event {
                    return false;
                }
                if r.group == entry {
                    return true;
                }
                match legacy::matches_with(tool, r, &entry, exe, takeover) {
                    Some(other) => {
                        matched_other = other;
                        true
                    }
                    None => false,
                }
            }) {
                if let Some(other) = matched_other {
                    others.insert(other);
                }
                managed = true;
                rule.count += 1;
                if tool == Tool::Codex && rule.count > 1 {
                    renamed |= selected(rule.module);
                    all_trusted = false;
                }
                let legacy = rule.group != entry;
                if legacy {
                    renamed |= selected(rule.module);
                    outdated.push(rule.module);
                }
                if tool == Tool::Codex {
                    let (name, key) = state_key(path, event, idx);
                    all_trusted &= !legacy && trusted_key(config, &name, &key, &entry);
                    state_keys.push(key);
                }
                if selected(rule.module) && (remove || rule.count > 1) {
                    changed = true;
                } else if selected(rule.module) && legacy {
                    // 不把第三方命令挪到别的索引：Codex 按事件和序号保存审核记录。
                    keep.push(to_raw_value(&rule.group).map_err(|_| Issue::Format)?);
                    changed = true;
                } else {
                    keep.push(raw.to_owned())
                }
            } else if !gpui {
                // A third-party or mixed group is never ours based on a marker alone.
                keep.push(raw.to_owned());
            } else if entry == old
                || (takeover
                    && commands.len() == 1
                    && entry["hooks"][0]["command"]
                        .as_str()
                        .and_then(platform::HookPlatform::extract_command_exe)
                        .is_some_and(|(plat, other_exe)| {
                            plat.is_known_binary(&other_exe)
                                && platform::HookPlatform::primary_group(
                                    Path::new(&other_exe),
                                    "",
                                )
                                .is_ok_and(|g| {
                                    let matched = entry == g;
                                    if matched {
                                        others.insert(other_exe);
                                    }
                                    matched
                                })
                        }))
            {
                let module = legacy_empty_source_module(event).ok_or(Issue::Changed)?;
                managed = true;
                outdated.push(module);
                all_trusted = false;
                if selected(module) {
                    renamed |= entry != old;
                    changed = true;
                } else {
                    keep.push(raw.to_owned())
                }
            } else {
                return Err(Issue::Changed);
            }
        }
        if !remove {
            for rule in rules
                .iter()
                .filter(|r| r.event == event && r.count == 0 && selected(r.module))
            {
                keep.push(to_raw_value(&rule.group).map_err(|_| Issue::Format)?);
                changed = true;
            }
        }
        if changed {
            if keep.is_empty() {
                hooks.remove(event);
            } else {
                edits.push((event, to_raw_value(&keep).map_err(|_| Issue::Format)?));
            }
        }
    }
    let feature = config
        .get("features")
        .and_then(|v| v.get("hooks"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    let items = modules(tool).map(|module| {
        let mut relevant = rules.iter().filter(|r| r.module == module);
        let status = if module == M::Feature {
            if feature { S::Installed } else { S::Absent }
        } else if outdated.contains(&module) {
            S::Partial
        } else if relevant.clone().all(|r| r.count == 1) {
            S::Installed
        } else if relevant.any(|r| r.count > 0) {
            S::Partial
        } else {
            S::Absent
        };
        (module, status)
    });
    for (key, value) in &edits {
        hooks.insert((*key).to_owned(), value);
    }
    let value = to_raw_value(&hooks).map_err(|_| Issue::Format)?;
    if hooks.is_empty() {
        doc.remove("hooks");
    } else {
        doc.insert("hooks".into(), &value);
    }
    let mut after = Zeroizing::new(Vec::new());
    if bytes.starts_with(b"\xef\xbb\xbf") {
        after.extend_from_slice(&bytes[..3]);
    }
    serde_json::to_writer_pretty(&mut *after, &doc).map_err(|_| Issue::Format)?;
    after.push(b'\n');
    Ok(Analysis {
        repeated: rules.iter().map(|r| r.count.saturating_sub(1)).sum(),
        state_keys,
        items,
        managed,
        renamed,
        trusted: managed && all_trusted,
        others: others.into_iter().collect(),
        after,
    })
}

#[test]
fn codex_trust_uses_canonical_sha256() {
    let group = json!({"matcher":"","hooks":[{"type":"command","command":"/tmp/cli-manager __hook --source codex --event SessionStart","timeout":15}]});
    assert_eq!(
        trust_hash("session_start", &group),
        "sha256:9e6b7860465f1ee644164253a9e2aee2b124b234b836f5a68330eeb99929dfb4"
    );
}

#[test]
fn codex_trust_rejects_moved_entries_revocations_and_changed_commands() {
    let path = Path::new("/tmp/.codex/hooks.json");
    let group = group(Path::new("/mnt/f/My Tools/cli-manager.exe"), " codex").unwrap();
    let hash = trust_hash("session_start", &group);
    let config = |hash: &str, enabled: bool| {
        toml::from_str::<toml::Table>(&format!(
        "[hooks.state.'/tmp/.codex/hooks.json:session_start:2:0']\ntrusted_hash='{hash}'\nenabled={enabled}\n"
    )).unwrap()
    };
    assert!(trusted(
        &config(&hash, true),
        path,
        "SessionStart",
        2,
        &group
    ));
    assert!(!trusted(
        &config(&hash, true),
        path,
        "SessionStart",
        1,
        &group
    ));
    assert!(!trusted(
        &config(&hash, false),
        path,
        "SessionStart",
        2,
        &group
    ));
    assert!(!trusted(
        &config("sha256:stale", true),
        path,
        "SessionStart",
        2,
        &group
    ));
}

#[test]
fn legacy_upgrade_only_changes_the_selected_module() {
    let exe = std::env::current_exe().unwrap();
    let old = group(&exe, "").unwrap();
    let before = json!({"hooks":{"UserPromptSubmit":[old],"Stop":[old]}});
    let analysis = analyze(
        Tool::Claude,
        &exe,
        Path::new("settings.json"),
        &serde_json::to_vec(&before).unwrap(),
        &toml::Table::new(),
        Some(M::Running),
        false,
    )
    .unwrap();
    let after: Value = serde_json::from_slice(&analysis.after).unwrap();
    assert_eq!(after["hooks"]["Stop"][0], old);
    assert_eq!(
        after["hooks"]["UserPromptSubmit"][0],
        group(&exe, " claude").unwrap()
    );
    assert!(after["hooks"].get("Notification").is_none());
}

#[cfg(windows)]
#[test]
fn renamed_hook_repair_preserves_other_commands_and_review_indices() {
    crate::wsl::mounts::fixture();
    let cfg = toml::from_str("[features]\nhooks = true").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let old_win = temp.path().join("Old Install").join("cli-manager.exe");
    let old_wsl = crate::wsl::drive_to_linux(&old_win).unwrap();
    let new_win = temp.path().join("New Install").join("cli-manager.exe");
    let new_wsl = crate::wsl::drive_to_linux(&new_win).unwrap();
    for tool in [Tool::Codex, Tool::Claude] {
        for (old, current, is_wsl) in [
            (old_win.to_str().unwrap(), new_win.to_str().unwrap(), false),
            (old_wsl.as_str(), new_wsl.as_str(), true),
        ] {
            let inspect = |exe: &str, raw: &[u8], module, remove| {
                analyze(
                    tool,
                    Path::new(exe),
                    Path::new("hooks.json"),
                    raw,
                    &cfg,
                    module,
                    remove,
                )
            };
            let installed = inspect(old, b"{}", None, false).unwrap();
            let mut doc: Value = serde_json::from_slice(&installed.after).unwrap();
            let other = json!({"hooks":[{"command":"other __hook --event Stop","type":"command"}]});
            doc["hooks"]["Stop"]
                .as_array_mut()
                .unwrap()
                .push(other.clone());
            let raw = serde_json::to_vec(&doc).unwrap();
            let partial = inspect(current, &raw, Some(M::Stop), false).unwrap();
            assert!(partial.renamed && !partial.trusted);
            let one: Value = serde_json::from_slice(&partial.after).unwrap();
            assert_eq!(one["hooks"]["Stop"][1], other);
            assert_eq!(one["hooks"]["SessionStart"], doc["hooks"]["SessionStart"]);
            let repair = inspect(current, &partial.after, None, false).unwrap();
            assert!(repair.items.contains(&(M::Stop, S::Installed)));
            assert!(repair.items.contains(&(M::Start, S::Partial)));
            let done = inspect(current, &repair.after, None, false).unwrap();
            assert!(!done.renamed && !done.trusted);
            assert!(done.items.iter().all(|(_, status)| *status == S::Installed));
            assert_eq!(done.after, repair.after);
            let removed = inspect(current, &raw, None, true).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&removed.after).unwrap(),
                json!({"hooks":{"Stop":[other]}})
            );
            let cross = if is_wsl {
                r"C:\Other\cli-manager.exe"
            } else {
                "/mnt/c/Other/cli-manager.exe"
            };
            assert!(matches!(
                inspect(cross, &raw, None, false),
                Err(Issue::Changed)
            ));
            let legacy_fardock = old.replacen("cli-manager.exe", "fardock.exe", 1);
            let legacy_installed = inspect(&legacy_fardock, b"{}", None, false).unwrap();
            assert!(matches!(
                inspect(current, &legacy_installed.after, None, false),
                Err(Issue::Changed)
            ));
            doc["hooks"]["Stop"][0]["hooks"][0]["timeout"] = json!(8);
            for remove in [false, true] {
                assert!(matches!(
                    inspect(current, &serde_json::to_vec(&doc).unwrap(), None, remove),
                    Err(Issue::Changed)
                ));
            }
        }
    }
}
