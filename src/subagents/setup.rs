//! Hook 目录独立于转录来源。只在确认后写回，CLI 的授信必须由用户在 CLI 内决定。
use super::{Workspace, hooks};
use crate::settings::native::wsl;
use crate::{
    local_fs::{
        ConfigIssue as Issue, apply_cli_config, inspect_cli_config, local_drive_metadata,
        local_path,
    },
    model::{Tool, cli_home},
    settings::{HookModule as M, HookStatus as S, Section},
    workspace::{Confirm, Page},
};
use gpui::Context;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

mod duplicates;

type Bytes = Zeroizing<Vec<u8>>;
struct FileChange {
    file: PathBuf,
    before: Option<Bytes>,
    after: Bytes,
}
pub(crate) struct Plan {
    tool: Tool,
    dir: PathBuf,
    remove: bool,
    module: Option<M>,
    takeover: bool,
    others: Vec<String>,
    changes: Vec<FileChange>,
    repair_source: Option<Bytes>,
    renamed: bool,
}
pub(super) struct Report {
    pub status: S,
    pub issue: Option<Issue>,
    pub items: [(M, S); 6],
    pub managed: bool,
    pub trusted: bool,
    pub scope: Option<PathBuf>,
    pub override_feature: bool,
    pub renamed: bool,
    pub repeated: usize,
    pub duplicates: bool,
    pub repair: Option<Vec<String>>,
    pub(super) others: Vec<String>,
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

// UNC 输入只用于标识发行版和核对 Home，绝不经 SMB 访问。
use crate::wsl::unc as wsl_dir;
pub(super) fn allowed_dir(dir: &Path) -> bool {
    local_path(dir) || wsl_dir(dir).is_some()
}
struct Target {
    wsl: Option<(String, String)>,
    exe: PathBuf,
}
impl Target {
    fn new(_tool: Tool, dir: &Path) -> Result<Self, Issue> {
        let exe = std::env::current_exe()?;
        if let Some((distro, path)) = wsl_dir(dir) {
            if !wsl::valid(&distro)
                || !path.starts_with('/')
                || path.len() <= 1
                || path.starts_with("//")
                || path.chars().any(char::is_control)
            {
                return Err(Issue::Unsafe);
            }
            return Ok(Self {
                wsl: Some((distro, path)),
                exe,
            });
        }
        if !local_path(dir) || !local_drive_metadata(dir).is_some_and(|m| m.is_dir()) {
            return Err(Issue::Unsafe);
        }
        Ok(Self { wsl: None, exe })
    }
    fn wsl_file(file: &Path) -> Result<&str, Issue> {
        let name = file
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Issue::Unsafe)?;
        (matches!(name, "hooks.json" | "settings.json" | "config.toml")
            || (name.ends_with(".config.toml")
                && !name.contains(['/', '\\'])
                && !name.chars().any(char::is_control)))
        .then_some(name)
        .ok_or(Issue::Unsafe)
    }
    fn read(&self, file: &Path) -> Result<(Option<Bytes>, PathBuf), Issue> {
        if let Some((name, base_dir)) = &self.wsl {
            let (before, exe) =
                wsl::read_in(name, base_dir, Self::wsl_file(file)?, &self.exe).ok_or(Issue::Io)?;
            return Ok((before.map(Zeroizing::new), exe.into()));
        }
        Ok((
            inspect_cli_config(file)?.map(Zeroizing::new),
            self.exe.clone(),
        ))
    }
}
fn toml(bytes: &[u8]) -> Result<toml::Table, Issue> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|_| Issue::Format)?;
    toml::from_str(text).map_err(|_| Issue::Format)
}
fn overlay(base: &mut toml::Table, updates: toml::Table) {
    for (name, entry) in updates {
        if let (Some(toml::Value::Table(map)), toml::Value::Table(table)) =
            (base.get_mut(&name), &entry)
        {
            overlay(map, table.clone());
        } else {
            base.insert(name, entry);
        }
    }
}
fn set_feature(bytes: &[u8], enabled: bool) -> Result<Bytes, Issue> {
    use toml_edit::{DocumentMut, Item, Table, value};
    let plain = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut doc = std::str::from_utf8(plain)
        .map_err(|_| Issue::Format)?
        .parse::<DocumentMut>()
        .map_err(|_| Issue::Format)?;
    let features = doc
        .entry("features")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or(Issue::Format)?;
    if features.get("hooks").is_some_and(|v| !v.is_bool()) {
        return Err(Issue::Format);
    }
    features.insert("hooks", value(enabled));
    let mut next = Zeroizing::new(bytes[..bytes.len() - plain.len()].to_vec());
    next.extend_from_slice(doc.to_string().as_bytes());
    toml(&next)?;
    Ok(next)
}
pub(super) fn file_name(tool: Tool) -> &'static str {
    if tool == Tool::Claude {
        "settings.json"
    } else {
        "hooks.json"
    }
}
fn feature(config: &toml::Table) -> Result<Option<bool>, Issue> {
    let Some(table) = config.get("features") else {
        return Ok(None);
    };
    table
        .as_table()
        .ok_or(Issue::Format)?
        .get("hooks")
        .map(|v| v.as_bool().ok_or(Issue::Format))
        .transpose()
}
impl Plan {
    fn prepare(
        tool: Tool,
        dir: PathBuf,
        profile: Option<PathBuf>,
        module: Option<M>,
        remove: bool,
    ) -> Result<(Report, Self), Issue> {
        Self::prepare_with(tool, dir, profile, module, remove, false)
    }

    fn prepare_with(
        tool: Tool,
        dir: PathBuf,
        profile: Option<PathBuf>,
        module: Option<M>,
        remove: bool,
        takeover: bool,
    ) -> Result<(Report, Self), Issue> {
        if !matches!(tool, Tool::Claude | Tool::Codex) {
            return Err(Issue::Unsafe);
        }
        let target = Target::new(tool, &dir)?;
        let file = dir.join(file_name(tool));
        let (before, exe) = target.read(&file)?;
        let identity = target
            .wsl
            .as_ref()
            .map(|(_, path)| PathBuf::from(format!("{path}/{}", file_name(tool))));
        let identity = identity.as_ref().unwrap_or(&file);
        let mut repair = None;
        let config_path = dir.join("config.toml");
        let mut config = toml::Table::new();
        let mut config_bytes = None;
        let mut scope = None;
        let mut override_feature = false;
        let mut global_on = false;
        if tool == Tool::Codex {
            config_bytes = target.read(&config_path)?.0;
            if let Some(bytes) = &config_bytes {
                config = match toml(bytes) {
                    Ok(config) => config,
                    Err(Issue::Format) if !remove && module.is_none() => {
                        let source = before.as_ref().ok_or(Issue::Format)?;
                        let after = duplicates::repair(bytes, source, &exe, identity)?;
                        let parsed = toml(&after)?;
                        repair = Some(after);
                        parsed
                    }
                    Err(issue) => return Err(issue),
                };
            }
            global_on = feature(&config)? == Some(true);
            scope = Some(config_path.clone());
            if let Some(path) = profile.filter(|path| {
                path.parent().is_some_and(|parent| {
                    parent == dir
                        || (cfg!(target_os = "macos")
                            && crate::session_history::same_directory(parent, &dir))
                })
            }) {
                let Some(name) = path
                    .file_name()
                    .and_then(|p| p.to_str())
                    .and_then(|s| s.strip_suffix(".config.toml"))
                else {
                    return Err(Issue::Unsafe);
                };
                if name.is_empty()
                    || name.len() > 128
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                {
                    return Err(Issue::Unsafe);
                }
                let profile = toml(&target.read(&path)?.0.ok_or(Issue::Io)?)?;
                override_feature = feature(&profile)?.is_some();
                overlay(&mut config, profile);
                scope = Some(path);
            }
        }
        let result = hooks::analyze_with_takeover(
            tool,
            &exe,
            identity,
            before.as_ref().map_or(b"{}", |v| v.as_slice()),
            &config,
            module,
            remove,
            takeover,
        )?;
        let mut changes = Vec::new();
        let install_needed = result.items.iter().any(|&(key, state)| {
            key != M::Feature && module.is_none_or(|m| m == key) && state != S::Installed
        });
        let removable = module.map_or(result.managed, |selected| {
            selected != M::Feature
                && result
                    .items
                    .iter()
                    .any(|&(key, status)| key == selected && status != S::Absent)
        });
        let duplicates = repair.is_some();
        let mut repair_source = None;
        if let Some(after) = repair {
            // Repair the review file alone. Never install commands or enable hooks alongside it.
            repair_source = before;
            changes.push(FileChange {
                file: config_path.clone(),
                before: config_bytes.take(),
                after,
            });
        } else if (remove && removable) || (!remove && install_needed) {
            changes.push(FileChange {
                file,
                before,
                after: result.after,
            });
        }
        if tool == Tool::Codex
            && !duplicates
            && !override_feature
            && (module == Some(M::Feature) || (module.is_none() && !remove))
            && global_on == remove
        {
            let after = set_feature(config_bytes.as_ref().map_or(&[], |v| v.as_slice()), !remove)?;
            changes.push(FileChange {
                file: config_path,
                before: config_bytes,
                after,
            });
        }
        let status = if duplicates {
            S::Partial
        } else if result.items.iter().all(|(_, s)| *s == S::Installed) {
            if tool == Tool::Codex && !result.trusted {
                S::Pending
            } else {
                S::Installed
            }
        } else if result.managed {
            S::Partial
        } else {
            S::Absent
        };
        let report = Report {
            status,
            issue: None,
            items: result.items,
            managed: result.managed,
            trusted: result.trusted,
            scope,
            override_feature,
            renamed: result.renamed && !duplicates,
            repeated: result.repeated,
            duplicates,
            repair: None,
            others: result.others.clone(),
        };
        Ok((
            report,
            Self {
                tool,
                dir,
                module,
                remove,
                takeover,
                others: result.others,
                changes,
                repair_source,
                renamed: result.renamed,
            },
        ))
    }
    fn apply(self) -> Result<bool, Issue> {
        let target = Target::new(self.tool, &self.dir)?;
        if let Some(source) = &self.repair_source {
            let file = self.dir.join("hooks.json");
            let (actual, exe) = target.read(&file)?;
            let change = &self.changes[0];
            let identity = target
                .wsl
                .as_ref()
                .map(|(_, path)| PathBuf::from(format!("{path}/hooks.json")));
            if actual.as_ref() != Some(source)
                || duplicates::repair(
                    change.before.as_ref().ok_or(Issue::Changed)?,
                    source,
                    &exe,
                    identity.as_ref().unwrap_or(&file),
                )? != change.after
            {
                return Err(Issue::Changed);
            }
        }
        for change in &self.changes {
            let (before, program) = target.read(&change.file)?;
            if before != change.before {
                return Err(Issue::Changed);
            }
            if change.file.ends_with(file_name(self.tool)) {
                // Check the command destination again after confirmation. The old
                // bundle may have reappeared or this copy may itself have moved.
                if !self.remove && hooks::legacy::transient(&program) {
                    return Err(Issue::Unsafe);
                }
                let identity = target
                    .wsl
                    .as_ref()
                    .map(|(_, path)| PathBuf::from(format!("{path}/{}", file_name(self.tool))));
                let fresh = hooks::analyze_with_takeover(
                    self.tool,
                    &program,
                    identity.as_ref().unwrap_or(&change.file),
                    before.as_deref().map_or(b"{}".as_slice(), Vec::as_slice),
                    &toml::Table::new(),
                    self.module,
                    self.remove,
                    self.takeover,
                )?;
                if fresh.after != change.after {
                    return Err(Issue::Changed);
                }
            }
            if change.after.len() > 256 * 1024 {
                return Err(Issue::Limit);
            }
        }
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Issue::Io)?
            .as_nanos();
        for (index, c) in self.changes.iter().enumerate() {
            if let Some((distro, base_dir)) = &target.wsl {
                if !wsl::apply_in(
                    distro,
                    base_dir,
                    Target::wsl_file(&c.file)?,
                    c.before.as_ref().map(|b| b.as_slice()),
                    &c.after,
                ) {
                    return Err(Issue::Incomplete);
                }
                continue;
            }
            let name = c
                .file
                .file_name()
                .ok_or(Issue::Unsafe)?
                .to_str()
                .ok_or(Issue::Unsafe)?;
            let backup = self.dir.join(format!("{name}.cli-manager-{stamp}.bak"));
            apply_cli_config(
                &c.file,
                c.before.as_ref().map(|v| v.as_slice()),
                &c.after,
                &backup,
            )
            .map_err(|e| if index == 0 { e } else { Issue::Incomplete })?;
        }
        Ok(self.remove)
    }
    pub(crate) fn description(&self, ui: &Workspace) -> (&'static str, String, &'static str) {
        if self.repair_source.is_some() {
            let note=ui.t(
                "仅对本程序的重复记录保留最后一条（含禁用决定）。不安装命令、不启用功能、不授信。",
                "Keep only the last review for each duplicated app hook, including disabled decisions. No installation, enablement or new trust.",
            );
            let backup = ui.t(
                "原文件先备份至同目录，可能含敏感信息。",
                "Same-folder backups may contain sensitive settings.",
            );
            return (
                ui.t(
                    "修复重复的 Codex 审核记录？",
                    "Repair duplicate Codex reviews?",
                ),
                format!("{}\n{note}\n{backup}", self.changes[0].file.display()),
                ui.t("修复", "Repair"),
            );
        }
        let take_over = self.takeover && !self.others.is_empty();
        let title = if self.remove && self.renamed {
            ui.t(
                "移除 Hook（含已识别的旧版命令）？",
                "Remove hooks including recognized legacy commands?",
            )
        } else if self.remove {
            ui.t("移除 Hook？", "Remove hooks?")
        } else if take_over {
            ui.t("修复 Hook 冲突并接管配置？", "Repair hook conflict and take over?")
        } else if self.renamed {
            ui.t(
                "将旧版 Hook 迁至当前 CLI-Manager？",
                "Migrate old hooks to this CLI-Manager?",
            )
        } else {
            ui.t("安装或补全 Hook？", "Install or repair hooks?")
        };
        let action = if self.remove {
            ui.t("移除", "Remove")
        } else if take_over {
            ui.t("修复冲突", "Repair conflict")
        } else if self.renamed {
            ui.t("修复", "Repair")
        } else {
            ui.t("安装", "Install")
        };
        let module = match self.module {
            None => ui.t("全部事件", "All events"),
            Some(M::Start) => "SessionStart",
            Some(M::Running) => "UserPromptSubmit",
            Some(M::Attention) => ui.t("审批与提问", "Approval and questions"),
            Some(M::Stop) => "Stop",
            Some(M::Failure) => "StopFailure",
            Some(M::Subagent) => ui.t("子 Agent 与工具事件", "Subagent and tool events"),
            Some(M::Feature) => "features.hooks",
        };
        let files = self
            .changes
            .iter()
            .map(|c| c.file.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let note = if self.module == Some(M::Feature) {
            ui.t(
                "影响该目录下所有 Codex Hook，包括其他程序。不会更改信任。",
                "Affects all Codex hooks in this folder, including other apps. Trust won't change.",
            )
        } else if self.remove {
            ui.t(
                "仅移除当前程序的命令，保留其他 Hook 与全局功能开关。",
                "Only remove this app’s commands. Keep other hooks and global feature switches.",
            )
        } else if self.changes.iter().any(|c| c.file.ends_with("config.toml")) {
            ui.t(
                "启用所有 Codex Hook，包括其他程序。不会自动授信。",
                "Enables all Codex hooks, including other apps. Trust is not granted.",
            )
        } else {
            ui.t(
                "CLI 将调用当前 CLI-Manager。不自动授信。",
                "Your CLI will invoke this CLI-Manager executable. Trust is not granted.",
            )
        };
        let migration: String = if take_over {
            let list = self.others.join(", ");
            format!(
                "{}{list}{}",
                ui.t(
                    "将接管并替换为当前 CLI-Manager（原安装：",
                    "Take over hooks from another installation (",
                ),
                ui.t("），超时设为 15 秒。\n", ") with a 15-second timeout.\n")
            )
        } else if self.renamed && self.tool == Tool::Claude && !self.remove {
            ui.t(
                "将匹配的旧命令更新为当前程序，超时设为 15 秒。\n",
                "Update matching callbacks to this executable with a 15-second timeout.\n",
            )
            .to_owned()
        } else if self.renamed && self.tool == Tool::Codex && !self.remove {
            ui.t(
                "将匹配的旧命令更新为当前程序，合并重复注册，超时设为 15 秒。请在 Codex /hooks 中重新核对。\n",
                "Update matching callbacks to this executable, merge duplicates and set a 15-second timeout. Review in Codex /hooks.\n",
            )
            .to_owned()
        } else {
            String::new()
        };
        let backup = ui.t(
            "原文件先备份至同目录，可能含敏感信息。",
            "Same-folder backups may contain sensitive settings.",
        );
        (
            title,
            format!(
                "{} · {module}\n{files}\n{migration}{note}\n{backup}",
                self.tool.label()
            ),
            action,
        )
    }
}
impl Report {
    fn failed(tool: Tool, issue: Issue) -> Self {
        let status = match issue {
            Issue::Unsafe => S::Missing,
            Issue::Changed => S::Conflict,
            _ => S::Error,
        };
        Self {
            status,
            issue: Some(issue),
            items: hooks::modules(tool).map(|m| (m, status)),
            managed: false,
            trusted: false,
            scope: None,
            override_feature: false,
            renamed: false,
            repeated: 0,
            duplicates: false,
            repair: None,
            others: Vec::new(),
        }
    }
}

impl Workspace {
    pub(crate) fn primary_hook_status(&self, i: usize) -> S {
        if self.agents.checking || self.agents.setup_busy {
            return S::Checking;
        }
        self.agents.primary[i]
            .as_ref()
            .map_or(S::Missing, |r| r.status)
    }
    pub(super) fn primary_dir(&self, tool: Tool) -> Option<PathBuf> {
        let sources = &self.prefs.session_sources;
        self.prefs.appearance.notifications.primary_dirs[usize::from(tool == Tool::Codex)]
            .clone()
            .or_else(|| {
                cli_home::config_dir(tool, sources.hook_home(tool).or_else(|| sources.home(tool)))
            })
    }
    fn hook_profile(&self) -> Option<PathBuf> {
        self.tab(self.current()?.focus?)?
            .session()
            .filter(|s| !s.done())?
            .codex_profile
            .clone()
    }
    pub(crate) fn refresh_hook_status(&mut self, cx: &mut Context<Self>) {
        self.refresh_extra_hooks(cx);
        self.refresh_primary_hooks(cx);
    }
    pub(crate) fn refresh_primary_hooks(&mut self, cx: &mut Context<Self>) {
        let dirs = [Tool::Claude, Tool::Codex].map(|tool| (tool, self.primary_dir(tool)));
        let profile = self.hook_profile();
        self.agents.bridge_revision += 1;
        let revision = self.agents.bridge_revision;
        self.agents.checking = true;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let reports = dirs.map(|(tool, dir)| {
                        dir.map(|path| {
                            match Plan::prepare(tool, path.clone(), profile.clone(), None, false) {
                                Ok((report, _)) => report,
                                Err(Issue::Changed) => {
                                    let mut report = Report::failed(tool, Issue::Changed);
                                    if let Ok((taken, _)) = Plan::prepare_with(
                                        tool,
                                        path,
                                        profile.clone(),
                                        None,
                                        false,
                                        true,
                                    ) && !taken.others.is_empty()
                                    {
                                        report.repair = Some(taken.others);
                                    }
                                    report
                                }
                                Err(issue) => Report::failed(tool, issue),
                            }
                        })
                    });
                    (
                        reports,
                        [Tool::Claude, Tool::Codex].map(super::bridge::diagnostic::latest),
                    )
                })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.agents.bridge_revision != revision {
                    return;
                }
                ui.agents.checking = false;
                ui.agents.primary = result.0;
                ui.agents.primary_callbacks = result.1;
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn review_primary_module(&mut self, tool: Tool, module: M, cx: &mut Context<Self>) {
        let i = usize::from(tool == Tool::Codex);
        let Some(report) = &self.agents.primary[i] else {
            return;
        };
        if report.duplicates {
            self.show(
                self.t("请先修复重复审核记录", "Repair duplicate reviews first."),
                cx,
            );
            return;
        }
        if module == M::Feature && report.override_feature {
            self.show(
                self.t(
                    "当前 profile 覆盖了开关，请在该 profile 中修改",
                    "Change this override in the active profile.",
                ),
                cx,
            );
            return;
        }
        if let Some((_, status)) = report.items.iter().find(|(m, _)| *m == module) {
            self.review_primary(tool, Some(module), *status == S::Installed, cx);
        }
    }
    pub(crate) fn review_primary_takeover(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.review_primary_with(tool, None, false, true, cx);
    }
    pub(super) fn review_primary(
        &mut self,
        tool: Tool,
        module: Option<M>,
        remove: bool,
        cx: &mut Context<Self>,
    ) {
        self.review_primary_with(tool, module, remove, false, cx);
    }
    fn review_primary_with(
        &mut self,
        tool: Tool,
        module: Option<M>,
        remove: bool,
        takeover: bool,
        cx: &mut Context<Self>,
    ) {
        if self.agents.setup_busy || self.agents.checking || !self.provider_writable(cx) {
            return;
        }
        let Some(dir) = self.primary_dir(tool) else {
            return;
        };
        if !remove
            && module != Some(M::Feature)
            && std::env::current_exe().is_ok_and(|path| hooks::legacy::transient(&path))
        {
            self.show(
                self.t(
                    "请先将 CLI-Manager 拖到「应用程序」并从那里重新打开，再安装或修复 Hook。",
                    "Move CLI-Manager to Applications and reopen it there before installing or repairing hooks.",
                ),
                cx,
            );
            return;
        }
        let profile = self.hook_profile();
        let repairing = self.agents.primary[usize::from(tool == Tool::Codex)]
            .as_ref()
            .is_some_and(|r| r.duplicates);
        let request = self.request;
        self.agents.setup_busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let selected = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { Plan::prepare_with(tool, dir, profile, module, remove, takeover) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                ui.agents.setup_busy = false;
                cx.notify();
                if ui.page != Page::Settings
                    || ui.section != Section::Hooks
                    || ui.confirm.is_some()
                    || ui.request != request
                    || ui.primary_dir(tool) != Some(selected)
                {
                    return;
                }
                match result {
                    Ok((report, _)) if report.duplicates != repairing => {
                        ui.refresh_primary_hooks(cx);
                        ui.setup_error(Issue::Changed, cx);
                    }
                    Ok((_, plan)) if !plan.changes.is_empty() => {
                        ui.ask(Confirm::AgentHooks(Box::new(plan)), cx)
                    }
                    Ok(_) => {
                        ui.refresh_primary_hooks(cx);
                        ui.show(ui.t("未发现需要变更的配置", "No changes required"), cx);
                    }
                    Err(issue) => ui.setup_error(issue, cx),
                }
            });
        })
        .detach();
    }
    pub(super) fn hook_issue_label(&self, issue: Issue) -> &'static str {
        match issue {
            Issue::Unsafe => self.t(
                "请核对配置目录，不能使用链接或网络共享",
                "Select a local CLI folder; links are unsupported.",
            ),
            Issue::Changed => self.t(
                "发现不同的 CLI-Manager 配置或文件已变化，请复核",
                "Different CLI-Manager hooks or the file changed. Review manually.",
            ),
            Issue::Incomplete => self.t(
                "写回校验失败，请检查配置文件与同目录备份",
                "Verification failed. Inspect the file and its backup.",
            ),
            Issue::Busy => self.t(
                "配置文件正被占用，请待其他程序写入完成后刷新状态。",
                "Configuration file in use. Refresh after the other writer finishes.",
            ),
            Issue::Permission => self.t(
                "访问被拒绝，请检查当前账户对配置目录和文件的权限。",
                "Access denied. Check your permissions for the configuration folder and files.",
            ),
            Issue::Format => self.t(
                "配置格式不正确，请检查 JSON 或 TOML 的语法、字段类型和重复键。",
                "Invalid configuration. Check JSON or TOML syntax, field types and duplicate keys.",
            ),
            Issue::Limit => self.t(
                "配置文件超出限制：托管 Codex profile 为 4 MiB，其他配置为 256 KiB。",
                "File too large: managed Codex profiles allow 4 MiB, other configuration files 256 KiB.",
            ),
            Issue::Io => self.t(
                "无法访问配置，请核对目录及当前会话的配置文件是否仍然存在，然后刷新状态。",
                "Cannot access configuration. Check the folder and active profile, then refresh.",
            ),
        }
    }

    fn setup_error(&mut self, issue: Issue, cx: &mut Context<Self>) {
        self.show(self.hook_issue_label(issue), cx);
    }

    pub(crate) fn apply_agent_hooks(&mut self, plan: Plan, cx: &mut Context<Self>) {
        if self.agents.setup_busy
            || !self.provider_writable(cx)
            || self.primary_dir(plan.tool).as_ref() != Some(&plan.dir)
        {
            return;
        }
        let repairing = plan.repair_source.is_some();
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
                    Ok(false) if repairing => ui.show(
                        ui.t(
                            "重复记录已修复。请在 Codex /hooks 核对审核决定。",
                            "Duplicates repaired. Check decisions in Codex /hooks.",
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
    use serde_json::Value;

    #[cfg(windows)]
    #[test]
    fn codex_repairs_missing_windows_install_only_after_recheck() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("hooks.json");
        let old = root
            .path()
            .join("Bob's CLI Manager")
            .join("cli-manager.exe");
        let plan =
            || Plan::prepare(Tool::Codex, root.path().to_owned(), None, None, false).unwrap();
        let (_, initial) = plan();
        let mut doc: Value = serde_json::from_slice(&initial.changes[0].after)?;
        for &(event, matcher, callback) in hooks::legacy::CALLBACKS {
            let command = hooks::legacy::original_command(old.to_str().unwrap(), "codex", callback);
            let group = serde_json::json!({"matcher":matcher,"hooks":[{"command":command,"timeout":15,"type":"command"}]});
            doc["hooks"][event].as_array_mut().unwrap().insert(0, group);
        }
        let other = serde_json::json!({"hooks":[{"command":"other","type":"command"}]});
        doc["hooks"]["PostToolUse"]
            .as_array_mut()
            .unwrap()
            .insert(0, other.clone());
        let mut custom = doc["hooks"]["Stop"][0].clone();
        custom["hooks"][0]["timeout"] = 17.into();
        doc["hooks"]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(custom.clone());
        let before = serde_json::to_vec(&doc)?;
        std::fs::write(&file, &before)?;
        let (report, pending) = plan();
        assert!(report.renamed && !report.trusted && report.status == S::Partial);
        assert_eq!(report.repeated, 9);
        assert_eq!(std::fs::read(&file)?, before);
        std::fs::create_dir(old.parent().unwrap())?;
        std::fs::write(&old, b"restored")?;
        assert!(!plan().0.renamed);
        assert!(matches!(pending.apply(), Err(Issue::Changed)));
        std::fs::remove_file(old)?;
        plan().1.apply().unwrap();
        let after: Value = serde_json::from_slice(&std::fs::read(file)?)?;
        assert_eq!(after["hooks"]["PostToolUse"][0], other);
        assert_eq!(after["hooks"]["Stop"][1], custom);
        assert_eq!(
            after.to_string().matches("__hook --source codex").count(),
            1
        );
        assert_eq!(
            after.to_string().matches("--subagent-hook codex").count(),
            9
        );
        assert!(plan().1.changes.is_empty());
        Ok(())
    }

    #[test]
    fn codex_repair_needs_confirmation_and_backs_up_only_the_changed_file() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("hooks.json");
        let config = root.path().join("config.toml");
        let trust = b"[features]\nhooks=true\n[hooks.state.custom]\nenabled=false\n";
        std::fs::write(&config, trust)?;
        let plan = || {
            Plan::prepare(
                Tool::Codex,
                root.path().to_owned(),
                None,
                Some(M::Stop),
                false,
            )
            .unwrap()
        };
        let (_, initial) = plan();
        let mut doc: Value = serde_json::from_slice(&initial.changes[0].after)?;
        doc["hooks"]["Stop"][0]["hooks"][0]["timeout"] = serde_json::json!(5);
        let before = serde_json::to_vec(&doc)?;
        std::fs::write(&file, &before)?;
        let (report, stale) = plan();
        assert!(report.renamed && !report.trusted);
        assert_eq!(std::fs::read(&file)?, before);
        std::fs::write(&file, b"{}")?;
        assert!(matches!(stale.apply(), Err(Issue::Changed)));
        std::fs::write(&file, &before)?;
        plan().1.apply().unwrap();
        let backups = std::fs::read_dir(root.path())?
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().ends_with(".bak"))
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(backups[0].path())?, before);
        assert_eq!(std::fs::read(config)?, trust);
        assert_eq!(std::fs::read(file)?, *initial.changes[0].after);
        assert!(plan().1.changes.is_empty());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn hook_check_preserves_error_kind_and_recovers_after_unlock() -> anyhow::Result<()> {
        use std::{fs, io};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hooks.json");
        let check = || {
            Plan::prepare(Tool::Codex, dir.path().to_owned(), None, None, false)
                .map(|(report, _)| report)
                .unwrap_or_else(|issue| Report::failed(Tool::Codex, issue))
        };
        let writer = fs::File::create(&path)?;
        assert_eq!(check().issue, Some(Issue::Busy));
        drop(writer);
        assert_eq!(check().issue, Some(Issue::Format));
        fs::write(&path, "{}")?;
        assert_eq!(check().status, S::Absent);
        assert_eq!(fs::read_to_string(path)?, "{}");
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(Issue::from(denied), Issue::Permission);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires local Codex; isolated CLI Home, no model submission"]
    fn live_codex_profile_allows_hook_install_and_removal() -> anyhow::Result<()> {
        use crate::{
            model::{Language, Provider, Settings},
            provider::{KeyAction, LaunchProvider, Managed},
            terminal::{Runtime, Session},
        };
        use std::{
            fs, thread,
            time::{Duration, Instant},
        };

        let temp = tempfile::tempdir()?;
        let dir = temp.path().join(".codex");
        let cwd = temp.path().join("project");
        fs::create_dir(&dir)?;
        fs::create_dir(&cwd)?;
        let base = format!(
            "check_for_update_on_startup=false\n[features]\nhooks=true\n[projects.'{}']\ntrust_level='trusted'\n",
            cwd.display()
        );
        fs::write(dir.join("config.toml"), &base)?;
        let mut prefs = Settings::default();
        prefs.providers.push(Provider {
            id: 1,
            tool: Tool::Codex,
            name: "Isolated".into(),
            target: String::new(),
            managed: Some(Managed {
                model: "gpt-5.4".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                document: "[features]\nhooks=true\napi_key_model_discovery=false".into(),
                ..Managed::new(Tool::Codex)
            }),
        });
        prefs
            .change_key(
                1,
                KeyAction::Save {
                    id: None,
                    label: "QA",
                    secret: "synthetic",
                },
            )
            .unwrap();
        let provider = LaunchProvider::capture(&prefs.providers[0], &prefs);
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            home: Some(temp.path().to_owned()),
            lang: Language::English,
            custom_shell: None,
            agent_key: None,
            connections: Default::default(),
            history: 1000,
            status: None,
        };
        let (session, _) =
            Session::spawn_project(&cwd, Tool::Codex, Some(provider), "", "", runtime)?;
        let profile = session.codex_profile.clone().unwrap();
        let inspect = |remove| {
            Plan::prepare(
                Tool::Codex,
                dir.clone(),
                Some(profile.clone()),
                None,
                remove,
            )
            .unwrap()
        };
        assert_eq!(inspect(false).0.status, S::Absent);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !session.done() && !session.text().contains("gpt-5.4") && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(80));
        }
        assert!(!session.done() && session.text().contains("gpt-5.4"));
        let before = fs::read(&profile)?;
        let (report, plan) = inspect(false);
        assert_eq!(report.scope.as_ref(), Some(&profile));
        assert!(report.override_feature);
        assert_eq!(report.status, S::Absent);
        assert!(!plan.apply().unwrap());
        let (report, plan) = inspect(true);
        assert_eq!(report.status, S::Pending);
        assert!(plan.apply().unwrap());
        assert_eq!(inspect(false).0.status, S::Absent);
        assert_eq!(fs::read(&profile)?, before);
        assert_eq!(fs::read_to_string(dir.join("config.toml"))?, base);
        assert!(!session.done());
        drop(session);
        let mut env = std::collections::HashMap::new();
        let mut next = LaunchProvider::capture(&prefs.providers[0], &prefs).prepare(
            Tool::Codex,
            &[],
            &mut env,
        )?;
        next.materialize(Some(temp.path()), &cwd, Language::English)?;
        assert_eq!(
            profile,
            dir.join(format!("{}.config.toml", next.target.unwrap()))
        );
        // Codex 自己可能记录屏幕阅读器检测结果，重建时只保留审核决定。
        let updated = toml(&fs::read(&profile)?).unwrap();
        assert_eq!(updated["features"], toml(&before).unwrap()["features"]);
        assert_eq!(inspect(false).0.status, S::Absent);
        Ok(())
    }

    #[test]
    fn codex_profile_diagnostics_and_scoped_updates_do_not_grant_trust() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let path = dir.join("config.toml");
        let profile = dir.join("sample.config.toml");
        std::fs::write(&path, b"# keep\n[features]\nhooks = false\nother = true\n")?;
        let inspect = |module, remove, profile| {
            Plan::prepare(Tool::Codex, dir.to_owned(), profile, module, remove).unwrap()
        };
        let (before, plan) = inspect(None, false, None);
        assert_eq!(before.status, S::Absent);
        assert_eq!(plan.changes.len(), 2);
        assert!(!plan.apply().unwrap());
        let config = std::fs::read_to_string(&path)?;
        assert!(
            config.contains("# keep")
                && config.contains("other = true")
                && !config.contains("trusted_hash")
        );
        assert_eq!(inspect(None, false, None).0.status, S::Pending);
        std::fs::write(&profile, "[features]\nhooks=false")?;
        let (report, _) = inspect(None, false, Some(profile.clone()));
        assert!(report.override_feature);
        assert_eq!(report.status, S::Partial);
        assert_eq!(report.scope, Some(profile));
        let hooks = dir.join("hooks.json");
        let before: Value = serde_json::from_slice(&std::fs::read(&hooks)?)?;
        assert_eq!(before["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        assert!(inspect(Some(M::Attention), true, None).1.apply().unwrap());
        let after: Value = serde_json::from_slice(&std::fs::read(&hooks)?)?;
        assert_eq!(after["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
        assert_eq!(inspect(None, false, None).0.status, S::Partial);
        assert!(inspect(None, true, None).1.apply().unwrap());
        assert_eq!(std::fs::read_to_string(path)?, config);
        assert_eq!(inspect(None, false, None).0.status, S::Absent);
        Ok(())
    }
    #[test]
    fn claude_upgrade_precision_backup_stale_and_conflict() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let path = dir.join("settings.json");
        let inspect = |remove| Plan::prepare(Tool::Claude, dir.to_owned(), None, None, remove);
        let before=br#"{"env":{"id":12345678901234567890123456},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"other"}]}]}}"#;
        std::fs::write(&path, before)?;
        let (_, stale) = inspect(false).unwrap();
        std::fs::write(&path, "{}")?;
        assert_eq!(stale.apply().unwrap_err(), Issue::Changed);
        std::fs::write(&path, before)?;
        assert!(!inspect(false).unwrap().1.apply().unwrap());
        assert_eq!(inspect(false).unwrap().0.status, S::Installed);
        assert!(std::fs::read_to_string(&path)?.contains("12345678901234567890123456"));
        assert!(
            std::fs::read_dir(dir)?
                .flatten()
                .any(|f| std::fs::read(f.path()).is_ok_and(|v| v == before))
        );
        let installed = std::fs::read_to_string(&path)?;
        assert!(installed.contains("StopFailure") && installed.contains("AskUserQuestion"));
        assert!(inspect(true).unwrap().1.apply().unwrap());
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&path)?)?,
            serde_json::from_slice::<Value>(before)?
        );
        std::fs::write(
            &path,
            installed.replace("--subagent-hook claude", "--subagent-hook unknown"),
        )?;
        assert!(matches!(inspect(false), Err(Issue::Changed)));
        for bad in [
            r#"{"hooks":{},"hooks":{}}"#,
            r#"{"hooks":{"Stop":[],"Stop":[]}}"#,
            r#"{"hooks":{"SubagentStop":[{}]}}"#,
            "null",
            "[]",
            "{}{}",
        ] {
            std::fs::write(&path, bad)?;
            assert!(matches!(inspect(false), Err(Issue::Format)));
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn conflict_requires_explicit_takeover_and_lists_other_installs() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let other_dir = tempfile::tempdir()?;
        let other_exe = other_dir.path().join("cli-manager.exe");
        std::fs::write(&other_exe, b"other")?;

        let cmd = format!(
            "powershell.exe -NoLogo -NoProfile -NonInteractive -Command \"& '{}' --subagent-hook codex\"",
            other_exe.to_str().unwrap().replace('\'', "''")
        );
        let conflict = serde_json::json!({
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": cmd, "timeout": 15}]}]
            }
        });
        std::fs::write(dir.path().join("hooks.json"), serde_json::to_vec(&conflict)?)?;

        assert!(matches!(
            Plan::prepare(Tool::Codex, dir.path().to_owned(), None, None, false),
            Err(Issue::Changed)
        ));
        let (report, plan) =
            Plan::prepare_with(Tool::Codex, dir.path().to_owned(), None, None, false, true)
                .unwrap();
        assert_eq!(
            report.others,
            vec![other_exe.to_str().unwrap().to_owned()]
        );
        assert!(report.renamed);
        assert!(!plan.apply().unwrap());
        let (clean, _) = Plan::prepare(Tool::Codex, dir.path().to_owned(), None, None, false).unwrap();
        assert_eq!(clean.status, S::Pending);
        Ok(())
    }
}
