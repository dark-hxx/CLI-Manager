//! 原生目录下仅管理当前可执行文件的子代理和任务事件组。检查不写盘，写回前再次核对输入。
use super::{Workspace, bridge};
use crate::{
    extensions::{
        ConfigIssue as Issue, apply_cli_config, inspect_cli_config, local_drive_metadata,
    },
    model::Tool,
    session_history::native_source,
    settings::Section,
    workspace::{Confirm, Page},
};
use gpui::Context;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::{Value, value::RawValue};
use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

pub(crate) struct Plan {
    tasks: bool,
    tool: Tool,
    root: PathBuf,
    home: Option<PathBuf>,
    file: PathBuf,
    executable: PathBuf,
    backup: PathBuf,
    remove: bool,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Zeroizing<Vec<u8>>,
}

// 只解开需要改动的两层对象，保留其余 JSON 值（包括精度、嵌套顺序）。重复键拒绝覆写。
#[derive(Default)]
pub(crate) struct Fields<'a>(pub(crate) BTreeMap<String, &'a RawValue>);

impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Fields<'de>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object with unique keys")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = Fields::default();
                while let Some((k, v)) = map.next_entry()? {
                    if fields.0.insert(k, v).is_some() {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                }
                Ok(fields)
            }
        }
        d.deserialize_map(Read)
    }
}

#[cfg(test)]
fn edit(bytes: &[u8], executable: &Path) -> Result<(bool, Zeroizing<Vec<u8>>), Issue> {
    edit_groups(bytes, executable, false)
}
fn edit_groups(
    bytes: &[u8],
    executable: &Path,
    tasks: bool,
) -> Result<(bool, Zeroizing<Vec<u8>>), Issue> {
    let fragment = bridge::hook_config(executable, tasks).ok_or(Issue::Unsafe)?;
    let template: Value = serde_json::from_str(&fragment).map_err(|_| Issue::Format)?;
    let wanted = template["hooks"].as_object().ok_or(Issue::Format)?;
    let plain = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut document: Fields = serde_json::from_slice(plain).map_err(|_| Issue::Format)?;
    let mut hooks: Fields = match document.0.get("hooks") {
        Some(raw) => serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?,
        None => Fields::default(),
    };
    let mut events = Vec::new();
    for (key, entry) in wanted {
        let groups: Vec<&RawValue> = match hooks.0.get(key) {
            Some(raw) => serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?,
            None => Vec::new(),
        };
        let mut found = false;
        let mut kept = Vec::new();
        for group in groups {
            let value: Value = serde_json::from_str(group.get()).map_err(|_| Issue::Format)?;
            if !value["hooks"].is_array() {
                return Err(Issue::Format);
            }
            if value == entry[0] {
                found = true;
            } else {
                // 其他版本、不同路径或用户自定义的混合组不能按字符串模糊删除或再叠加。
                if value.to_string().contains("--subagent-hook") {
                    return Err(Issue::Changed);
                }
                kept.push(group);
            }
        }
        events.push((key, &entry[0], kept, found));
    }
    let remove = events.iter().all(|(_, _, _, found)| *found);
    let mut edits = Vec::new();
    for (key, entry, mut groups, _) in events {
        let own = serde_json::value::to_raw_value(entry).map_err(|_| Issue::Format)?;
        if !remove {
            groups.push(&own);
        }
        if groups.is_empty() {
            hooks.0.remove(key);
        } else {
            edits.push((
                key.clone(),
                serde_json::value::to_raw_value(&groups).map_err(|_| Issue::Format)?,
            ));
        }
    }
    for (name, raw) in &edits {
        hooks.0.insert(name.clone(), raw);
    }
    let raw = serde_json::value::to_raw_value(&hooks.0).map_err(|_| Issue::Format)?;
    if hooks.0.is_empty() {
        document.0.remove("hooks");
    } else {
        document.0.insert("hooks".into(), &raw);
    }
    let mut out =
        Zeroizing::new(serde_json::to_vec_pretty(&document.0).map_err(|_| Issue::Format)?);
    out.push(b'\n');
    if out.len() > 256 * 1024 {
        return Err(Issue::Limit);
    }
    Ok((remove, out))
}

impl Plan {
    fn check(tool: Tool, tasks: bool, root: PathBuf, home: Option<PathBuf>) -> Result<Self, Issue> {
        if !native_source(tool, &root, home.as_deref())
            || !local_drive_metadata(&root).is_some_and(|m| m.is_dir())
        {
            return Err(Issue::Unsafe);
        }
        let name = match tool {
            Tool::Codex => "hooks.json",
            Tool::Claude => "settings.json",
            _ => return Err(Issue::Unsafe),
        };
        let dir = root.parent().ok_or(Issue::Unsafe)?;
        let file = dir.join(name);
        let before = inspect_cli_config(&file)?.map(Zeroizing::new);
        let executable = std::env::current_exe()?;
        let (remove, after) = edit_groups(
            before.as_ref().map_or(b"{}", |v| v.as_slice()),
            &executable,
            tasks,
        )?;
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Issue::Io)?
            .as_nanos();
        let backup = dir.join(format!("{name}.fardock-{stamp}.bak"));
        Ok(Self {
            tasks,
            tool,
            root,
            home,
            file,
            executable,
            backup,
            remove,
            before,
            after,
        })
    }

    fn apply(self) -> Result<bool, Issue> {
        if !native_source(self.tool, &self.root, self.home.as_deref())
            || !local_drive_metadata(&self.root).is_some_and(|m| m.is_dir())
        {
            return Err(Issue::Unsafe);
        }
        apply_cli_config(
            &self.file,
            self.before.as_ref().map(|v| v.as_slice()),
            &self.after,
            &self.backup,
        )?;
        Ok(self.remove)
    }

    pub(crate) fn description(&self, ui: &Workspace) -> (&'static str, String, &'static str) {
        let (title, action, hint) = if self.remove {
            (
                ui.t("移除子代理 Hook？", "Remove subagent hooks?"),
                ui.t("移除", "Remove"),
                ui.t(
                    "已找到完整配置。仅移除这份 CLI-Manager 的三个事件组。",
                    "All three groups found. Only this CLI-Manager executable’s groups will be removed.",
                ),
            )
        } else {
            (
                ui.t("安装子代理 Hook？", "Install subagent hooks?"),
                ui.t("安装", "Install"),
                ui.t(
                    "合并三个事件。此用户的 CLI 会调用当前 CLI-Manager；不替你启用或信任 Hook。",
                    "Merge three events. Your CLI will invoke this CLI-Manager executable. Enable and review trust separately.",
                ),
            )
        };
        let (title, hint) = if !self.tasks {
            (title, hint)
        } else if self.remove {
            (
                ui.t("移除任务 Hook？", "Remove task hooks?"),
                ui.t(
                    "只移除本程序的四组任务事件，保留子代理设置。",
                    "Remove only this app's four task groups, keeping subagent settings.",
                ),
            )
        } else {
            (ui.t("安装任务 Hook？","Install task hooks?"),ui.t("将调用当前程序报告 UserPromptSubmit、PermissionRequest、PostToolUse、Stop。不自动授信，请先确认 CLI 版本支持。","Runs this executable for UserPromptSubmit, PermissionRequest, PostToolUse and Stop. Check CLI support. Trust is not granted."))
        };
        let save = if self.before.is_some() {
            ui.t(
                "原文件先备份到同目录，备份可能含敏感配置。",
                "A backup in the same folder may contain sensitive settings.",
            )
        } else {
            ui.t("将新建配置文件。", "Creates a new configuration file.")
        };
        (
            title,
            format!(
                "{} · {}\n{}\n{hint}\n{save}",
                self.tool.label(),
                self.file.display(),
                self.executable.display()
            ),
            action,
        )
    }
}

impl Workspace {
    fn setup_error(&mut self, issue: Issue, cx: &mut Context<Self>) {
        let message = match issue {
            Issue::Unsafe => self.t(
                "仅支持本机原生历史目录及普通文件，请检查路径",
                "Select a native local history folder; links are unsupported.",
            ),
            Issue::Changed => self.t(
                "发现不同的 CLI-Manager 配置或文件已变化，请复核",
                "Different CLI-Manager hooks or the file changed. Review manually.",
            ),
            Issue::Incomplete => self.t(
                "写回校验失败，请检查配置文件与同目录备份",
                "Verification failed. Inspect the file and its backup.",
            ),
            _ => self.t(
                "配置不可用：请检查 JSON、权限与大小（最多 256 KiB）",
                "Check JSON format, permissions and size (256 KiB max).",
            ),
        };
        self.show(message, cx);
    }

    pub(crate) fn refresh_hook_status(&mut self, cx: &mut Context<Self>) {
        self.refresh_extra_hooks(cx);
        self.refresh_primary_hooks(cx);
    }

    pub(crate) fn refresh_primary_hooks(&mut self, cx: &mut Context<Self>) {
        let sources = self.prefs.session_sources.clone();
        self.agents.bridge_revision += 1;
        let revision = self.agents.bridge_revision;
        self.agents.checking = true;
        self.agents.bridge_checks = Default::default();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    [Tool::Claude, Tool::Codex].map(|tool| {
                        [false, true].map(|tasks| {
                            let root = sources.get(tool)?;
                            let home = sources.hook_home(tool);
                            if !native_source(tool, root, home) {
                                return None;
                            }
                            Some(
                                Plan::check(tool, tasks, root.to_owned(), home.map(Path::to_owned))
                                    .map(|plan| plan.remove)
                                    .map_err(|_| ()),
                            )
                        })
                    })
                })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.agents.bridge_revision != revision {
                    return;
                }
                ui.agents.checking = false;
                ui.agents.bridge_checks = result;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn review_agent_hooks(&mut self, tool: Tool, tasks: bool, cx: &mut Context<Self>) {
        if self.agents.setup_busy || !self.provider_writable(cx) {
            return;
        }
        let Some(root) = self.prefs.session_sources.get(tool).map(Path::to_path_buf) else {
            self.open_history_sources(cx);
            return;
        };
        self.agents.setup_busy = true;
        let home = self
            .prefs
            .session_sources
            .hook_home(tool)
            .map(Path::to_path_buf);
        let request = self.request;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let selected = root.clone();
            let result = cx
                .background_executor()
                .spawn(async move { Plan::check(tool, tasks, root, home) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                ui.agents.setup_busy = false;
                cx.notify();
                if ui.page != Page::Settings
                    || ui.section != Section::Hooks
                    || ui.confirm.is_some()
                    || ui.request != request
                    || ui.prefs.session_sources.get(tool) != Some(&selected)
                {
                    return;
                }
                match result {
                    Ok(plan) => ui.ask(Confirm::AgentHooks(Box::new(plan)), cx),
                    Err(issue) => ui.setup_error(issue, cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn apply_agent_hooks(&mut self, plan: Plan, cx: &mut Context<Self>) {
        if self.agents.setup_busy
            || !self.provider_writable(cx)
            || self.prefs.session_sources.get(plan.tool) != Some(&plan.root)
            || self.prefs.session_sources.hook_home(plan.tool) != plan.home.as_deref()
        {
            return;
        }
        self.agents.setup_busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plan.apply() })
                .await;
            let _ = view.update(cx, |ui, cx| {
                ui.agents.setup_busy = false;
                ui.refresh_primary_hooks(cx);
                match result {
                    Ok(true) => ui.show(
                        ui.t(
                            "已移除所选 Hook，请重开 CLI",
                            "CLI-Manager hooks removed. Restart the CLI.",
                        ),
                        cx,
                    ),
                    Ok(false) => ui.show(
                        ui.t(
                            "已写入。请在 CLI 中核对启用与信任，再重开 CLI",
                            "Saved. Review enablement and trust, then restart the CLI.",
                        ),
                        cx,
                    ),
                    Err(issue) => ui.setup_error(issue, cx),
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_merge_and_removal_preserve_existing_values_and_other_clients() -> anyhow::Result<()> {
        let executable = std::env::current_dir()?.join("A B/远程工具/cli-manager.exe");
        let other = executable.with_file_name("foreign.exe");
        let input=br#"{"env":{"id":12345678901234567890123456},"hooks":{"SubagentStart":[{"matcher":"Custom","hooks":[{"type":"command","command":"existing"}]}],"Stop":[]}}"#;
        let (remove, installed) = edit(input, &executable).unwrap();
        assert!(!remove);
        assert!(std::str::from_utf8(&installed)?.contains("12345678901234567890123456"));
        let config: Value = serde_json::from_slice(&installed)?;
        assert!(
            config["hooks"]["SessionStart"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains("cli-manager.exe")
        );
        let legacy = executable.with_file_name("fardock.exe");
        let (_, previous) = edit(input, &legacy).unwrap();
        assert_eq!(edit(&previous, &executable).unwrap_err(), Issue::Changed);
        assert_eq!(
            config["hooks"]["SubagentStart"].as_array().unwrap().len(),
            2
        );
        assert_eq!(config["hooks"]["SessionStart"][0]["hooks"][0]["timeout"], 5);
        assert_eq!(edit(&installed, &other).unwrap_err(), Issue::Changed);
        let (remove, restored) = edit(&installed, &executable).unwrap();
        assert!(remove);
        assert_eq!(
            serde_json::from_slice::<Value>(&restored)?,
            serde_json::from_slice::<Value>(input)?
        );
        let (_, partial) = edit(b"{}", &executable).unwrap();
        let mut partial: Value = serde_json::from_slice(&partial)?;
        partial["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("SessionStart");
        let (remove, repaired) = edit(&serde_json::to_vec(&partial)?, &executable).unwrap();
        assert!(!remove);
        let repaired: Value = serde_json::from_slice(&repaired)?;
        assert_eq!(
            repaired["hooks"]["SubagentStart"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            repaired["hooks"]["SessionStart"].as_array().unwrap().len(),
            1
        );
        Ok(())
    }

    #[test]
    fn invalid_structure_or_duplicate_config_keys_are_not_rewritten() {
        let exe = std::env::current_exe().unwrap();
        for bad in [
            r#"{"hooks":{},"hooks":{}}"#,
            r#"{"hooks":{"Stop":[],"Stop":[]}}"#,
            r#"{"hooks":{"SessionStart":{}}}"#,
            r#"{"hooks":{"SubagentStop":[{}]}}"#,
            "null",
            "[]",
            "{}{}",
        ] {
            assert_eq!(edit(bad.as_bytes(), &exe).unwrap_err(), Issue::Format);
        }
    }

    #[cfg(windows)]
    #[test]
    fn stale_review_is_rejected_and_backup_is_byte_identical() -> anyhow::Result<()> {
        use std::fs;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings.json");
        let backup = dir.path().join("settings.json.bak");
        let original = b"{ \"name\": \"example\" }\n";
        let (_, after) = edit(original, &std::env::current_exe()?).unwrap();
        assert!(inspect_cli_config(&path).unwrap().is_none());
        apply_cli_config(&path, None, original, &backup).unwrap();
        assert!(apply_cli_config(&path, None, &after, &backup).is_err());
        assert!(apply_cli_config(&path, Some(b"{}"), &after, &backup).is_err());
        assert!(!backup.exists());
        assert_eq!(fs::read(&path)?, original);
        apply_cli_config(&path, Some(original), &after, &backup).unwrap();
        assert_eq!(fs::read(&backup)?, original);
        assert_eq!(fs::read(&path)?, *after);
        assert!(apply_cli_config(&path, Some(&after), original, &backup).is_err());
        assert_eq!(fs::read(&path)?, *after);
        Ok(())
    }
}

#[test]
fn task_groups_do_not_take_over_subagent_hooks() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let (_, base) = edit(b"{}", &exe).unwrap();
    let (remove, all) = edit_groups(&base, &exe, true).unwrap();
    assert!(!remove);
    let (remove, back) = edit_groups(&all, &exe, true).unwrap();
    assert!(remove);
    assert_eq!(
        serde_json::from_slice::<Value>(&back)?,
        serde_json::from_slice::<Value>(&base)?
    );
    Ok(())
}
