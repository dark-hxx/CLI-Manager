use super::{
    Action, Item, Kind, Shortcut, Status,
    contributions::Operation,
    registry::{Preview, Registry, Store},
    runtime::Process,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{collections::HashMap, path::Path};

// Only a key pinned by the host build is trusted. Never read a key from the
// plugin, its registry, the caller's runtime environment or a project directory.
fn trusted_key() -> Result<Option<[u8; 32]>> {
    let Some(value) = option_env!("CLI_MANAGER_PLUGIN_PUBLIC_KEY") else {
        return Ok(None);
    };
    let bytes = STANDARD
        .decode(value.trim())
        .context("Invalid plugin signing key")?;
    Ok(Some(bytes.try_into().map_err(|_| {
        anyhow::anyhow!("Invalid plugin public key length")
    })?))
}

pub(super) struct Host {
    store: Store,
    registry: Registry,
    running: HashMap<String, Process>,
    failures: HashMap<String, String>,
}

impl Host {
    pub fn open() -> Result<Self> {
        Self::load(Store::new(&crate::model::data_dir()?, trusted_key()?))
    }
    pub fn load(store: Store) -> Result<Self> {
        Ok(Self {
            registry: store.load()?,
            store,
            running: HashMap::new(),
            failures: HashMap::new(),
        })
    }
    pub fn inspect(&self, path: &Path) -> Result<Preview> {
        self.store.inspect(&self.registry, path)
    }
    pub fn items(&self) -> Vec<Item> {
        self.registry
            .records
            .iter()
            .map(|record| {
                let id = &record.manifest.id;
                let status = if let Some(process) = self.running.get(id) {
                    Status::Running(process.pid())
                } else if let Some(error) = self.failures.get(id) {
                    Status::Failed(error.clone())
                } else if record.enabled {
                    Status::Ready
                } else {
                    Status::Disabled
                };
                Item {
                    manifest: record.manifest.clone(),
                    enabled: record.enabled,
                    values: record.settings(),
                    status,
                }
            })
            .collect()
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        self.running.retain(|id, process| {
            if !process.exited() {
                return true;
            }
            self.failures.insert(
                id.clone(),
                "插件意外退出或 IPC 断开 / Unexpected exit or IPC disconnect".into(),
            );
            changed = true;
            false
        });
        changed
    }
    fn stop(&mut self, id: &str) -> Result<()> {
        if let Some(mut process) = self.running.remove(id) {
            process.stop()?;
        }
        self.failures.remove(id);
        Ok(())
    }
    fn start(&mut self, id: &str) -> Result<()> {
        ensure!(
            !self.running.contains_key(id),
            "插件已在运行 / Already running"
        );
        ensure!(
            self.running.len() < 16,
            "最多同时运行 16 个原生插件 / Native process limit reached"
        );
        let record = self.registry.find(id)?;
        ensure!(
            record.enabled && record.manifest.kind == Kind::Native,
            "仅可启动已启用的原生插件 / Enable the native plugin first"
        );
        ensure!(
            self.store.load()? == self.registry,
            "注册表已变更，请刷新 / Refresh the registry first"
        );
        let m = &record.manifest;
        let storage = self.store.storage(id)?;
        let executable = self.store.checked(m)?;
        let process = Process::start(&executable, &storage, id, &m.version)?;
        self.running.insert(id.to_owned(), process);
        self.failures.remove(id);
        Ok(())
    }
    pub fn invoke(&mut self, shortcut: Shortcut, writable: bool) -> Result<String> {
        ensure!(writable, "工作区只读 / Read-only workspace");
        self.poll();
        let id = &shortcut.plugin;
        let record = self.registry.find(id)?;
        ensure!(
            record.enabled
                && record.manifest.version == shortcut.version
                && !self.failures.contains_key(id)
                && (record.manifest.kind != Kind::Native || self.running.contains_key(id)),
            "插件不可用 / Plugin unavailable"
        );
        let command = record
            .manifest
            .contributes
            .commands
            .iter()
            .find(|c| c.id == shortcut.command)
            .context("命令已失效 / Command unavailable")?;
        ensure!(
            self.store.load()? == self.registry,
            "请先刷新插件 / Refresh plugins first"
        );
        let settings = record.settings();
        let name = record.manifest.name.clone();
        let text = match &command.action {
            Operation::Notify(text) => text.clone(),
            Operation::Toggle(k) => {
                let value = !settings[k];
                let title = command.title.clone();
                let key = k.clone();
                self.store.configure(&mut self.registry, id, &key, value)?;
                format!("{title} · {}", if value { "ON" } else { "OFF" })
            }
            Operation::Native => {
                let process = self
                    .running
                    .get_mut(id)
                    .context("请先启动 / Start plugin first")?;
                match process.invoke(&command.id, settings) {
                    Ok(text) => text,
                    Err(e) => {
                        self.running.remove(id);
                        self.failures.insert(id.clone(), format!("{e:#}"));
                        return Err(e);
                    }
                }
            }
        };
        Ok(format!("[{name}] {text}"))
    }

    pub fn apply(
        &mut self,
        action: Action,
        preview: Option<Preview>,
        writable: bool,
    ) -> Result<()> {
        ensure!(
            writable || matches!(action, Action::Refresh),
            "工作区只读 / Read-only workspace"
        );
        self.poll();
        match action {
            Action::Refresh => {
                let registry = self.store.load()?;
                // An external registry change must not silently retarget a running plugin.
                for id in self.running.keys() {
                    ensure!(
                        registry.find(id)? == self.registry.find(id)?,
                        "请先停止变更的插件 / Stop the modified plugin first"
                    );
                }
                self.registry = registry;
                self.failures.retain(|id, _| self.registry.find(id).is_ok());
            }
            Action::Install => {
                let candidate = preview.context("请重新选择插件包 / Select a package first")?;
                let id = candidate.id.clone();
                ensure!(
                    !self.running.contains_key(&id),
                    "更新前请停止插件 / Stop before updating"
                );
                self.store.install(&mut self.registry, candidate)?;
                self.failures.remove(&id);
            }
            Action::Configure(id, key, value) => {
                self.store.configure(&mut self.registry, &id, &key, value)?
            }
            Action::Enable(id) => {
                self.store.enable(&mut self.registry, &id, true)?;
                self.failures.remove(&id);
            }
            Action::Disable(id) => {
                self.stop(&id)?;
                self.store.enable(&mut self.registry, &id, false)?;
            }
            Action::Uninstall(id) => {
                self.stop(&id)?;
                self.store.uninstall(&mut self.registry, &id)?;
            }
            Action::Start(id) => {
                if let Err(error) = self.start(&id) {
                    if !self.running.contains_key(&id) && self.registry.find(&id).is_ok() {
                        self.failures.insert(id, format!("{error:#}"));
                    }
                    return Err(error);
                }
            }
            Action::Stop(id) => self.stop(&id)?,
            Action::Ping(id) => {
                let process = self
                    .running
                    .get_mut(&id)
                    .context("插件未运行 / Not running")?;
                if let Err(error) = process.ping() {
                    self.running.remove(&id);
                    self.failures.insert(id, format!("{error:#}"));
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}
