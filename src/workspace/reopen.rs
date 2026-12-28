//! 只在正常退出时保存仍然打开的标签。不是启动历史，也不重放终端输入。
use super::*;
use crate::layout::Desktop;
#[cfg(target_os = "macos")]
use crate::platform::recovery::{Handle, directory};
use crate::provider::platform::{protect, unprotect};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
};

const VERSION: u8 = 2;
const MAX_TABS: usize = 32;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedTab {
    id: u64,
    project: u64,
    tool: Option<Tool>,
    ssh: Option<String>,
    title: Option<String>,
    signature: Vec<u8>,
    #[serde(default)]
    run_startup: bool,
    source: Option<crate::subagents::Source>,
}

// v1 的项目布局和选中项目只在读取旧快照时使用。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySnapshot {
    version: u8,
    tabs: Vec<SavedTab>,
    layouts: HashMap<u64, crate::model::Layout>,
    selected: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    version: u8,
    tabs: Vec<SavedTab>,
    desktop: Desktop,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    loaded: Option<Handle>,
}

// 只比较启动上下文，不保存参数、环境或密钥的另一份副本。
pub(super) fn signature(prefs: &Settings, project: &Project, tool: Tool) -> Vec<u8> {
    let shell = if tool.is_shell() {
        tool
    } else {
        project.shell_or(prefs.shell)
    };
    let fields = (
        &project.path,
        project.tool,
        &project.args,
        &project.startup_cmd,
        &project.env,
        &project.ssh,
        prefs.connections.for_project(&project.proxy),
        (), // 旧版本地快照在此位置序列化为 null，保留原签名。
        prefs.common(tool),
        prefs.provider(project, tool),
        prefs.session_sources.home(tool),
        shell,
        prefs.custom_shell(shell),
    );
    serde_json::to_vec(&fields)
        .map(|b| Sha1::digest(b).to_vec())
        .unwrap_or_default()
}

impl SavedTab {
    fn matches(&self, prefs: &Settings) -> bool {
        let Some(project) = prefs.project(self.project) else {
            return false;
        };
        let Some(tool) = self.tool else {
            return false;
        };
        self.ssh.is_none()
            && project.ssh.is_none()
            && (!tool.is_shell() || prefs.shell_enabled(tool))
            && !self.signature.is_empty()
            && self.signature == signature(prefs, project, tool)
            && self.source.as_ref().is_none_or(|source| {
                source.tool == tool
                    && prefs
                        .session_sources
                        .root_in(tool, crate::wsl::place(project, prefs.shell).as_ref())
                        .is_some_and(|root| {
                            crate::session_history::same_directory(&root, &source.root)
                        })
                    && crate::session_history::same_directory(&project.path, &source.cwd)
            })
    }
}

impl Snapshot {
    fn capture_with_pending(ui: &Workspace) -> (Self, Vec<(u64, crate::subagents::Source)>) {
        let mut pending = Vec::new();
        let tabs = ui
            .tabs
            .iter()
            .filter(|t| t.live() && !t.is_plugin() && !t.signature.is_empty())
            .filter_map(|tab| {
                let live = ui
                    .agents
                    .live_source(tab.id)
                    // 续聊校验会拒绝这类会话，保留来源只会让标签无法重开。
                    .filter(|source| !crate::subagents::oversized_parent(source))
                    .cloned();
                if live.is_none()
                    && let Some(source) = ui.agents.pending_live_source(tab.id)
                {
                    pending.push((tab.id, source.clone()));
                }
                let source = live.or_else(|| tab.source.clone());
                // 不能将无法核实的续聊降级为执行项目的另一条启动命令。
                if tab.resumed && source.is_none() {
                    return None;
                }
                Some(SavedTab {
                    id: tab.id,
                    project: tab.project,
                    tool: Some(tab.tool),
                    ssh: None,
                    source,
                    title: tab.title.clone(),
                    signature: tab.signature.clone(),
                    run_startup: tab.run_startup,
                })
            })
            .collect();
        (Self::for_tabs(tabs, &ui.desktop), pending)
    }

    fn resolve_pending(&mut self, pending: Vec<(u64, crate::subagents::Source)>) {
        for (id, source) in pending {
            let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
                continue;
            };
            if let Some(located) = crate::subagents::locate_live(&source)
                && !crate::subagents::oversized_parent(&located)
            {
                tab.source = Some(located);
            }
        }
    }

    fn for_tabs(tabs: Vec<SavedTab>, desktop: &Desktop) -> Self {
        // 布局也只保留本次可重开的会话，不能留下已退出或未保存的标签引用。
        let ids = tabs.iter().map(|tab| (tab.id, tab.id)).collect();
        Self {
            version: VERSION,
            tabs,
            desktop: desktop.remap(&ids),
            #[cfg(target_os = "macos")]
            loaded: None,
        }
    }

    fn validate_tabs(tabs: &[SavedTab]) -> Result<()> {
        let mut ids = HashSet::new();
        ensure!(
            tabs.len() <= MAX_TABS
                && tabs
                    .iter()
                    .all(|t| t.id != 0 && t.project != 0 && ids.insert(t.id)),
            "Invalid snapshot tabs"
        );
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION
                && !self.tabs.is_empty()
                && self.desktop.groups.len() <= MAX_TABS,
            "Invalid snapshot"
        );
        Self::validate_tabs(&self.tabs)
    }

    fn decode(json: &str) -> Result<Self> {
        ensure!(
            json.len() <= MAX_BYTES && json.trim_start().starts_with('{'),
            "Invalid snapshot"
        );
        if let Ok(snapshot) = serde_json::from_str::<Self>(json) {
            snapshot.validate()?;
            return Ok(snapshot);
        }
        let old: LegacySnapshot = serde_json::from_str(json)?;
        ensure!(
            old.version == 1 && old.layouts.len() <= MAX_TABS,
            "Invalid legacy snapshot"
        );
        // v1 可能过滤掉全部续聊，仍需让启动流程消费这份空快照。
        Self::validate_tabs(&old.tabs)?;
        let pairs: Vec<_> = old.tabs.iter().map(|t| (t.id, t.project)).collect();
        let desktop = Desktop::from_legacy(&old.layouts, old.selected, &pairs);
        Ok(Self::for_tabs(old.tabs, &desktop))
    }

    fn load(path: &Path) -> Result<Option<Self>> {
        let meta = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        ensure!(
            meta.is_file() && !crate::files::is_link(&meta) && meta.len() <= MAX_BYTES as u64,
            "Invalid snapshot"
        );
        #[cfg(target_os = "macos")]
        let mut file = Handle::open(path, false)?;
        #[cfg(not(target_os = "macos"))]
        let mut file = fs::File::open(path)?;
        let reader: &mut fs::File = &mut file;
        let mut data = Vec::new();
        reader.take(MAX_BYTES as u64 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= MAX_BYTES, "Invalid snapshot");
        let snapshot = Self::decode(&unprotect(&data)?)?;
        #[cfg(target_os = "macos")]
        let snapshot = Self {
            loaded: Some(file),
            ..snapshot
        };
        Ok(Some(snapshot))
    }

    fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let json = serde_json::to_string(self)?;
        ensure!(json.len() <= MAX_BYTES, "Snapshot too large");
        let bytes = protect(&json)?;
        ensure!(bytes.len() <= MAX_BYTES, "Snapshot too large");
        let dir = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("No snapshot directory"))?;
        #[cfg(target_os = "macos")]
        {
            let parent = directory(dir)?;
            let tmp = dir.join(format!(".tabs-{}.tmp", uuid::Uuid::new_v4()));
            let mut file = Handle::open(&tmp, true)?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .and_then(|_| file.move_to(path, &parent))
                .inspect_err(|_| {
                    let _ = file.remove();
                })?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)?;
        }
        Ok(())
    }

    fn consume(&self, path: &Path) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            let _ = path;
            self.loaded
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Missing snapshot handle"))?
                .remove()?;
        }
        #[cfg(not(target_os = "macos"))]
        fs::remove_file(path)?;
        Ok(())
    }

    fn restore(self, ui: &mut Workspace, cx: &mut Context<Workspace>) {
        let total = self.tabs.len();
        let mut ids = HashMap::new();
        for saved in self.tabs {
            if ui.tabs.len() >= MAX_TABS {
                break;
            }
            if !saved.matches(&ui.prefs) {
                continue;
            }
            let Some(tool) = saved.tool else {
                continue;
            };
            let resumed = saved.source.is_some();
            let id = ui.insert_tab(
                saved.project,
                tool,
                saved.source,
                resumed,
                saved.run_startup,
            );
            let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            tab.title = saved.title;
            ids.insert(saved.id, id);
            ui.spawn_in_tab(id, None, true, cx);
        }
        if !ids.is_empty() {
            let tabs: Vec<_> = ui.tabs.iter().filter(|t| !t.parked).map(|t| t.id).collect();
            ui.desktop = self.desktop.remap(&ids);
            ui.desktop
                .ensure_tabs(&tabs, ui.prefs.appearance.splits.workspans);
            // 跨项目分屏或部分标签跳过时，项目跟随最终聚焦的会话。
            if let Some(id) = ui.desktop.focus()
                && let Some(project) = ui.tab(id).map(|t| t.project)
            {
                ui.prefs.last = Some(project);
                ui.focus_tab(id, cx);
            }
        }
        if total != ids.len() {
            ui.show(
                format!(
                    "{}: {}",
                    ui.t(
                        "已跳过配置变更或不可用的标签",
                        "Changed or unavailable tabs skipped"
                    ),
                    total - ids.len()
                ),
                cx,
            );
        }
    }
}

fn path() -> Result<PathBuf> {
    Ok(model::data_dir()?.join(if cfg!(target_os = "macos") {
        "open-tabs.sealed"
    } else {
        "open-tabs.dpapi"
    }))
}

impl Workspace {
    pub(crate) const CAN_REOPEN_TABS: bool = cfg!(any(windows, target_os = "macos"));

    fn finish_startup(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.initial_path.take() {
            self.open_path(path, cx);
            return;
        }
        self.reload_project(cx);
        self.offer_legacy_cli_manager_upgrade(cx);
    }

    fn offer_legacy_cli_manager_upgrade(&mut self, cx: &mut Context<Self>) {
        if !self.recovery_checked
            || self.confirm.is_some()
            || self.reopening.is_some()
            || self.storage_error.is_some()
            || !self.workspace_writable()
            || !self.prefs.projects.is_empty()
            || !self.prefs.folders.is_empty()
            || !self.prefs.order.is_empty()
        {
            return;
        }
        if let Some(directory) = crate::legacy_import::default_database() {
            self.confirm = Some(Confirm::LegacyImport(directory));
            cx.notify();
            return;
        }
        #[cfg(windows)]
        {
            let (Some(_install_dir), custom_data) = crate::platform::legacy_install::discover()
            else {
                return;
            };
            if let Some(directory) = custom_data {
                self.confirm = Some(Confirm::LegacyImport(directory));
            } else {
                self.confirm = Some(Confirm::LegacyImportChooseDirectory);
            }
            cx.notify();
        }
    }
    pub(super) fn begin_reopen(&mut self, cx: &mut Context<Self>) {
        self.recovery_checked = true;
        if Self::CAN_REOPEN_TABS && self.writer.is_some() {
            match path().and_then(|p| Snapshot::load(&p)) {
                Ok(Some(mut snapshot)) => {
                    snapshot.tabs.retain(|tab| {
                        tab.ssh.is_none()
                            && tab.tool.is_some()
                            && self
                                .prefs
                                .project(tab.project)
                                .is_none_or(|p| p.ssh.is_none())
                    });
                    let settings = &self.prefs.appearance.general;
                    let enabled = settings.restore_tabs && !snapshot.tabs.is_empty();
                    let auto = settings.auto_restore_tabs;
                    self.reopening = Some(snapshot);
                    if enabled && !auto {
                        self.confirm = Some(Confirm::Reopen);
                    } else {
                        self.resolve_reopen(enabled, cx);
                    }
                    return;
                }
                Err(_) => {
                    self.storage_error = Some(
                        self.t(
                            "无法读取上次终端快照",
                            "Could not read the previous terminal snapshot",
                        )
                        .into(),
                    )
                }
                _ => {}
            }
        }
        self.finish_startup(cx);
    }
    pub(crate) fn reopen_count(&self) -> usize {
        self.reopening.as_ref().map_or(0, |s| s.tabs.len())
    }
    pub(super) fn resolve_reopen(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.reopening.take() else {
            return;
        };
        // 先消费再启动，防止异常退出后重复执行同一组命令。
        if path().and_then(|p| snapshot.consume(&p)).is_err() {
            self.storage_error = Some(
                self.t(
                    "无法清除上次快照，未启动终端",
                    "Cannot clear previous snapshot. No terminals started.",
                )
                .into(),
            );
        } else if yes {
            snapshot.restore(self, cx);
        }
        self.finish_startup(cx);
        cx.notify();
    }
    pub(super) fn quit_with_snapshot(
        &mut self,
        window: &mut Window,
        maintenance: bool,
        cx: &mut Context<Self>,
    ) {
        let captured = (Self::CAN_REOPEN_TABS
            && self.writer.is_some()
            && self.prefs.appearance.general.restore_tabs)
            .then(|| Snapshot::capture_with_pending(self))
            .filter(|(s, _)| !s.tabs.is_empty());
        let Some((mut snapshot, pending)) = captured else {
            #[cfg(windows)]
            if maintenance {
                self.maintenance_close_approved
                    .store(true, Ordering::Release);
            }
            self.agents.shutdown();
            window.remove_window();
            return;
        };
        self.restoring = true;
        self.saving_tabs = true;
        let job = cx.background_spawn(async move {
            snapshot.resolve_pending(pending);
            snapshot.save(&path()?)
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = job.await;
            let _ = this.update_in(cx, |ui, w, cx| {
                ui.restoring = false;
                ui.saving_tabs = false;
                if saved.is_ok() {
                    #[cfg(windows)]
                    if maintenance {
                        ui.maintenance_close_approved.store(true, Ordering::Release);
                    }
                    ui.agents.shutdown();
                    w.remove_window();
                } else {
                    let message = ui.t(
                        "保存终端失败，已取消退出。可在通用设置中关闭会话恢复。",
                        "Could not save tabs. Quit cancelled. Disable session restore in General to skip.",
                    );
                    ui.show(message, cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(prefs: &Settings, project: u64) -> SavedTab {
        SavedTab {
            id: 4,
            run_startup: false,
            project,
            tool: Some(prefs.shell),
            ssh: None,
            title: Some("private terminal title".into()),
            signature: signature(prefs, prefs.project(project).unwrap(), prefs.shell),
            source: None,
        }
    }

    #[test]
    fn relaunch_requires_unchanged_project_and_known_target() {
        let mut prefs = Settings::default();
        let tmp = tempfile::tempdir().unwrap();
        let project = prefs.select(tmp.path().to_owned());
        let mut saved = tab(&prefs, project);
        assert!(saved.matches(&prefs));
        prefs.project_mut(project).unwrap().env = "TEST=changed".into();
        assert!(!saved.matches(&prefs));
        prefs.project_mut(project).unwrap().env.clear();
        assert!(saved.matches(&prefs));
        saved.tool = None;
        saved.ssh = Some("unknown".into());
        assert!(!saved.matches(&prefs));
        saved.tool = Some(prefs.shell);
        assert!(!saved.matches(&prefs));
        prefs.project_mut(project).unwrap().ssh = Some("demo".into());
        let saved = tab(&prefs, project);
        assert!(!saved.matches(&prefs));
        prefs.project_mut(project).unwrap().ssh = None;
        let saved = tab(&prefs, project);
        prefs.remove(project);
        assert!(!saved.matches(&prefs));
    }

    #[test]
    fn v1_selected_cross_project_split_is_migrated_to_v2() -> Result<()> {
        // 两个项目可各自保存同一个双槽分屏，焦点取自选中项目。
        let old = r#"{
            "version":1, "selected":22,
            "tabs":[
                {"id":8,"project":11,"tool":"Cmd","signature":[1]},
                {"id":4,"project":22,"tool":"Cmd","signature":[2],"run_startup":true}
            ],
            "layouts":{
                "11":{"vertical":true,"left":8,"right":4,"focus":8,"split_percent":35},
                "22":{"vertical":true,"left":8,"right":4,"focus":4,"split_percent":35}
            }
        }"#;
        let saved = Snapshot::decode(old)?;
        assert!(!saved.tabs[0].run_startup);
        assert!(saved.tabs[1].run_startup);
        assert_eq!(saved.desktop.tabs(), [8, 4]);
        assert_eq!(saved.desktop.focus(), Some(4));
        assert!(saved.desktop.current().unwrap().split());
        let v2 = serde_json::to_value(&saved)?;
        assert_eq!(v2["version"], 2);
        assert!(v2.get("layouts").is_none() && v2.get("selected").is_none());
        let restored = Snapshot::decode(&v2.to_string())?;
        assert_eq!(restored.desktop.focus(), Some(4));
        assert_eq!(restored.desktop.tabs(), [8, 4]);
        Ok(())
    }

    #[test]
    fn v2_filters_unsaved_tabs_and_remaps_only_reopened_ids() -> Result<()> {
        let mut prefs = Settings::default();
        let tmp = tempfile::tempdir()?;
        let project = prefs.select(tmp.path().to_owned());
        let mut other = tab(&prefs, project);
        other.id = 9;
        let mut desktop = Desktop::default();
        desktop.ensure_tabs(&[4, 6, 9], true);
        desktop.groups[0].name = "工作区".into();
        assert!(desktop.activate(4));
        let saved = Snapshot::for_tabs(vec![tab(&prefs, project), other], &desktop);
        let restored = Snapshot::decode(&serde_json::to_string(&saved)?)?;
        assert_eq!(restored.desktop.tabs(), [4, 9]);
        assert_eq!(restored.desktop.groups[0].name, "工作区");
        assert_eq!(restored.desktop.focus(), Some(4));
        assert_eq!(desktop.tabs(), [4, 6, 9]);

        // 旧 4 已跳过，新 4 属于原 9。未分配的 5 不能抢走焦点。
        let mut desktop = restored.desktop.remap(&HashMap::from([(9, 4)]));
        desktop.ensure_tabs(&[4, 5], false);
        assert_eq!(desktop.groups.len(), 1);
        assert!(desktop.groups[0].name.is_empty());
        assert_eq!(desktop.tabs(), [4, 5]);
        assert_eq!(desktop.focus(), Some(4));
        Ok(())
    }

    #[test]
    fn versions_require_their_own_layout_and_bounded_unique_tabs() -> Result<()> {
        use serde_json::json;
        let tabs: Vec<_> = (1..=MAX_TABS)
            .map(|id| json!({"id": id, "project": 1, "tool": "Cmd", "signature": [1]}))
            .collect();
        let v1 = json!({"version":1, "tabs":tabs, "layouts":{}});
        let v2 = json!({"version":2, "tabs":tabs, "desktop":Desktop::default()});
        for valid in [&v1, &v2] {
            assert_eq!(Snapshot::decode(&valid.to_string())?.tabs.len(), MAX_TABS);
            let mut invalid = valid.clone();
            for version in [0, 1, 2, 3] {
                invalid["version"] = json!(version);
                if invalid["version"] != valid["version"] {
                    assert!(Snapshot::decode(&invalid.to_string()).is_err());
                }
            }
            let mut invalid = valid.clone();
            invalid["tabs"][0]["id"] = json!(0);
            assert!(Snapshot::decode(&invalid.to_string()).is_err());
            invalid["tabs"][0]["id"] = json!(2);
            assert!(Snapshot::decode(&invalid.to_string()).is_err());
            invalid["tabs"] = json!(tabs);
            invalid["tabs"].as_array_mut().unwrap().push(json!({
                "id": MAX_TABS + 1, "project": 1, "tool": "Cmd", "signature": [1]
            }));
            assert!(Snapshot::decode(&invalid.to_string()).is_err());
        }
        let mut mixed = v2;
        mixed["layouts"] = json!({});
        assert!(Snapshot::decode(&mixed.to_string()).is_err());
        assert!(Snapshot::decode(r#"{"version":2,"tabs":[],"desktop":{"groups":[]}}"#).is_err());
        assert!(
            Snapshot::decode(r#"{"version":1,"tabs":[],"layouts":{}}"#)?
                .tabs
                .is_empty()
        );
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    #[test]
    fn snapshot_is_protected_bounded_and_rejects_duplicate_tabs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("test.dpapi");
        assert!(Snapshot::load(&file)?.is_none());
        let mut prefs = Settings::default();
        let project = prefs.select(tmp.path().to_owned());
        let old = serde_json::json!({
            "version": 1, "selected": project, "tabs": [tab(&prefs, project)],
            "layouts": {(project.to_string()): {"vertical":false, "left":4, "focus":4}}
        });
        fs::write(&file, protect(&old.to_string())?)?;
        let legacy = Snapshot::load(&file)?.unwrap();
        assert!(legacy.tabs[0].matches(&prefs));
        assert_eq!(legacy.desktop.focus(), Some(4));
        legacy.consume(&file)?;
        assert!(Snapshot::load(&file)?.is_none());

        let mut snapshot = Snapshot::for_tabs(vec![tab(&prefs, project)], &legacy.desktop);
        snapshot.save(&file)?;
        assert!(!String::from_utf8_lossy(&fs::read(&file)?).contains("private terminal title"));
        let restored = Snapshot::load(&file)?.unwrap();
        assert!(restored.tabs[0].matches(&prefs));
        assert_eq!(restored.desktop.focus(), Some(4));
        restored.consume(&file)?;
        assert!(Snapshot::load(&file)?.is_none());
        assert!(restored.consume(&file).is_err());
        #[cfg(target_os = "macos")]
        {
            snapshot.save(&file)?;
            let stale = Snapshot::load(&file)?.unwrap();
            fs::rename(&file, tmp.path().join("moved.sealed"))?;
            fs::write(&file, b"replacement")?;
            assert!(stale.consume(&file).is_err());
            assert!(snapshot.save(&file).is_err());
            assert_eq!(fs::read(&file)?, b"replacement");
            fs::remove_file(&file)?;
        }
        snapshot.tabs.push(tab(&prefs, project));
        assert!(snapshot.save(&file).is_err());
        assert!(!file.exists());
        fs::write(&file, protect(&serde_json::to_string(&snapshot)?)?)?;
        assert!(Snapshot::load(&file).is_err());
        fs::write(&file, b"corrupt")?;
        assert!(Snapshot::load(&file).is_err());
        fs::File::create(&file)?.set_len(MAX_BYTES as u64 + 1)?;
        assert!(Snapshot::load(&file).is_err());
        Ok(())
    }

    #[test]
    fn resolve_pending_locates_antigravity_transcript_before_saving_snapshot() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("antigravity-cli");
        let cwd = tmp.path().join("project");
        let id = "018f0012-aaaa-4000-8181-0123456789ab";
        let missing = "018f0012-aaaa-4000-8181-0123456789ac";
        let logs = root.join("brain").join(id).join(".system_generated/logs");
        fs::create_dir_all(&logs)?;
        fs::create_dir_all(&cwd)?;
        let transcript = logs.join("transcript.jsonl");
        fs::write(&transcript, "{}\n")?;

        let mut prefs = Settings::default();
        let project = prefs.select(cwd.clone());
        let sig = signature(&prefs, prefs.project(project).unwrap(), Tool::Agy);
        let mk_tab = |tab_id| SavedTab {
            id: tab_id,
            project,
            tool: Some(Tool::Agy),
            ssh: None,
            title: None,
            signature: sig.clone(),
            run_startup: false,
            source: None,
        };
        let mut desktop = Desktop::default();
        desktop.ensure_tabs(&[1, 2], false);
        let mut snapshot = Snapshot::for_tabs(vec![mk_tab(1), mk_tab(2)], &desktop);
        snapshot.resolve_pending(vec![
            (
                1,
                crate::subagents::Source {
                    tool: Tool::Agy,
                    root: root.clone(),
                    cwd: cwd.clone(),
                    parent: id.into(),
                    file: PathBuf::new(),
                },
            ),
            (
                2,
                crate::subagents::Source {
                    tool: Tool::Agy,
                    root,
                    cwd,
                    parent: missing.into(),
                    file: PathBuf::new(),
                },
            ),
        ]);
        let found = snapshot.tabs[0]
            .source
            .as_ref()
            .expect("resolved agy source");
        assert_eq!(found.parent, id);
        assert_eq!(found.file, transcript);
        assert!(snapshot.tabs[1].source.is_none());
        Ok(())
    }
}
