//! 只在正常退出时保存仍然打开的标签。不是启动历史，也不重放终端输入。
use super::*;
#[cfg(target_os = "macos")]
use crate::platform::recovery::{Handle, directory};
use crate::provider::platform::{protect, unprotect};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{fs, io::Write};

#[derive(Serialize, Deserialize)]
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

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    version: u8,
    tabs: Vec<SavedTab>,
    layouts: HashMap<u64, Layout>,
    selected: Option<u64>,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    loaded: Option<Handle>,
}

// 只比较启动上下文，不保存参数、环境或密钥的另一份副本。
pub(super) fn signature(
    prefs: &Settings,
    project: &Project,
    tool: Tool,
    host: Option<&crate::connections::Host>,
) -> Vec<u8> {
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
        host,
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
        let tool = match (self.tool, self.ssh.as_deref()) {
            (Some(tool), None) if !tool.is_shell() || prefs.shell_enabled(tool) => tool,
            (None, Some(name)) if prefs.connections.host(name).is_some() => Tool::Ssh,
            _ => return false,
        };
        !self.signature.is_empty()
            && self.signature
                == signature(
                    prefs,
                    project,
                    tool,
                    self.ssh.as_deref().and_then(|n| prefs.connections.host(n)),
                )
            && self.source.as_ref().is_none_or(|source| {
                source.tool == tool
                    && prefs.session_sources.get(tool) == Some(source.root.as_path())
                    && crate::session_history::same_directory(&project.path, &source.cwd)
            })
    }
}

impl Snapshot {
    fn capture(ui: &Workspace) -> Self {
        let tabs: Vec<_> = ui
            .tabs
            .iter()
            .filter(|t| t.live())
            .filter_map(|tab| {
                let source = ui
                    .agents
                    .live_source(tab.id)
                    .cloned()
                    .or_else(|| tab.source.clone());
                // 不能将无法核实的续聊降级为执行项目的另一条启动命令。
                if tab.resumed && source.is_none() {
                    return None;
                }
                Some(SavedTab {
                    id: tab.id,
                    project: tab.project,
                    tool: (tab.tool != Tool::Ssh).then_some(tab.tool),
                    ssh: tab.ssh.as_ref().map(|v| v.name.clone()),
                    source,
                    title: tab.title.clone(),
                    signature: tab.signature.clone(),
                    run_startup: tab.run_startup,
                })
            })
            .collect();
        Self {
            version: 1,
            layouts: ui
                .layouts
                .iter()
                .filter(|(owner, _)| tabs.iter().any(|t| t.project == **owner))
                .map(|(&owner, &layout)| (owner, layout))
                .collect(),
            tabs,
            selected: ui.project_id(),
            #[cfg(target_os = "macos")]
            loaded: None,
        }
    }

    fn load(path: &Path) -> Result<Option<Self>> {
        let meta = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        ensure!(
            meta.is_file() && !crate::files::is_link(&meta) && meta.len() <= 2 * 1024 * 1024,
            "Invalid snapshot"
        );
        #[cfg(target_os = "macos")]
        let snapshot: Self = {
            use std::io::Read;
            let mut file = Handle::open(path, false)?;
            let mut data = Vec::new();
            let reader: &mut fs::File = &mut file;
            reader.take(2 * 1024 * 1024 + 1).read_to_end(&mut data)?;
            ensure!(data.len() <= 2 * 1024 * 1024, "Invalid snapshot");
            let mut decoded: Self = serde_json::from_str(&unprotect(&data)?)?;
            decoded.loaded = Some(file);
            decoded
        };
        #[cfg(not(target_os = "macos"))]
        let snapshot: Self = serde_json::from_str(&unprotect(&fs::read(path)?)?)?;
        let mut ids = HashSet::new();
        ensure!(
            snapshot.version == 1
                && snapshot.tabs.len() <= 32
                && snapshot.tabs.iter().all(|t| ids.insert(t.id)),
            "Invalid snapshot"
        );
        Ok(Some(snapshot))
    }

    fn save(&self, path: &Path) -> Result<()> {
        let bytes = protect(&serde_json::to_string(self)?)?;
        ensure!(bytes.len() <= 2 * 1024 * 1024, "Snapshot too large");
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
            if !saved.matches(&ui.prefs) {
                continue;
            }
            let tool = saved.tool.unwrap_or(Tool::Ssh);
            let host = saved
                .ssh
                .as_deref()
                .and_then(|n| ui.prefs.connections.host(n))
                .cloned();
            let resumed = saved.source.is_some();
            let id = ui.insert_tab(
                saved.project,
                tool,
                host,
                saved.source,
                resumed,
                saved.run_startup,
            );
            ui.tabs.last_mut().unwrap().title = saved.title;
            ui.layouts.entry(saved.project).or_default().activate(id);
            ids.insert(saved.id, id);
            ui.spawn_in_tab(saved.project, tool, id, None, cx);
        }
        for (project, mut layout) in self.layouts {
            let remap = |slot: Option<u64>| slot.and_then(|id| ids.get(&id).copied());
            layout.left = remap(layout.left);
            layout.right = remap(layout.right);
            if layout.left.is_none() {
                layout.left = layout.right.take()
            }
            let owns = |id: &u64| ui.tab(*id).is_some_and(|t| t.project == project);
            layout.focus = remap(layout.focus)
                .filter(|id| layout.visible(*id) && owns(id))
                .or_else(|| layout.left.filter(owns))
                .or_else(|| layout.right.filter(owns));
            if layout.focus.is_some() {
                ui.layouts.insert(project, layout);
            }
        }
        if let Some(project) = self
            .selected
            .filter(|id| ui.layouts.contains_key(id))
            .or_else(|| ui.tabs.first().map(|t| t.project))
        {
            ui.prefs.last = Some(project);
            if let Some(id) = ui.active() {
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
        } else {
            self.reload_project(cx);
        }
    }
    pub(super) fn begin_reopen(&mut self, cx: &mut Context<Self>) {
        if Self::CAN_REOPEN_TABS && self.writer.is_some() {
            match path().and_then(|p| Snapshot::load(&p)) {
                Ok(Some(snapshot)) => {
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
    pub(super) fn quit_with_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !Self::CAN_REOPEN_TABS
            || self.writer.is_none()
            || !self.prefs.appearance.general.restore_tabs
            || !self.tabs.iter().any(Tab::live)
        {
            self.agents.shutdown();
            window.remove_window();
            return;
        }
        let snapshot = Snapshot::capture(self);
        self.restoring = true;
        self.saving_tabs = true;
        let job = cx.background_spawn(async move { snapshot.save(&path()?) });
        cx.spawn_in(window, async move |this, cx| {
            let saved = job.await;
            let _ = this.update_in(cx, |ui, w, cx| {
                ui.restoring = false;
                ui.saving_tabs = false;
                if saved.is_ok() {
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
            signature: signature(prefs, prefs.project(project).unwrap(), prefs.shell, None),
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
        let host: crate::connections::Host = serde_json::from_str(
            r#"{"name":"demo","group":"","host":"localhost","username":"test","port":22}"#,
        )
        .unwrap();
        saved.ssh = Some(host.name.clone());
        saved.signature = signature(
            &prefs,
            prefs.project(project).unwrap(),
            Tool::Ssh,
            Some(&host),
        );
        prefs.connections.hosts.push(host);
        assert!(saved.matches(&prefs));
        prefs.connections.hosts.clear();
        assert!(!saved.matches(&prefs));
        let saved = tab(&prefs, project);
        prefs.remove(project);
        assert!(!saved.matches(&prefs));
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
        let mut snapshot = Snapshot {
            version: 1,
            selected: Some(project),
            tabs: vec![tab(&prefs, project)],
            #[cfg(target_os = "macos")]
            loaded: None,
            layouts: HashMap::from([(
                project,
                Layout {
                    left: Some(4),
                    focus: Some(4),
                    ..Default::default()
                },
            )]),
        };
        snapshot.save(&file)?;
        assert!(!String::from_utf8_lossy(&fs::read(&file)?).contains("private terminal title"));
        let restored = Snapshot::load(&file)?.unwrap();
        assert!(restored.tabs[0].matches(&prefs));
        assert_eq!(restored.layouts[&project].focus, Some(4));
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
        snapshot.save(&file)?;
        assert!(Snapshot::load(&file).is_err());
        fs::write(&file, b"corrupt")?;
        assert!(Snapshot::load(&file).is_err());
        fs::File::create(&file)?.set_len(2 * 1024 * 1024 + 1)?;
        assert!(Snapshot::load(&file).is_err());
        Ok(())
    }
}
