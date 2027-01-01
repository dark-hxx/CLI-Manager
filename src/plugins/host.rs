mod update;

use super::{
    Action, Item, Kind, Shortcut, Status,
    contributions::Operation,
    registry::{Preview, Registry, Store},
    runtime::Process,
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, path::Path};

pub(super) enum Invocation {
    Command(Shortcut),
    Panel {
        plugin: String,
        version: String,
        action: String,
        text: Option<String>,
    },
}

pub(crate) struct Host {
    presentation: Option<super::presentation::Presentation>,
    pub(super) store: Store,
    pub(super) source: super::MarketSource,
    pub(super) policy: super::store::Policy,
    pub(super) community: super::store::Policy,
    pub(super) signer_policies: HashMap<super::trust::Key, super::store::Policy>,
    pub(super) registry: Registry,
    running: HashMap<String, Process>,
    failures: HashMap<String, Status>,
    sampler: Option<sysinfo::System>,
    usage: HashMap<String, (u64, Option<f32>)>,
}

impl Host {
    pub fn open() -> Result<Self> {
        let mut store = Store::new(&crate::model::data_dir()?, Some(super::official_key()?));
        store.community = super::community_key()?;
        store.retired = super::trust::parse_key(super::trust::RETIRED_OFFICIAL)
            .ok()
            .filter(|key| store.trusted.as_ref() != Some(key));
        Self::load(store)
    }
    pub(super) fn load(mut store: Store) -> Result<Self> {
        store.local = store.load_trust()?;
        Ok(Self {
            presentation: None,
            registry: store.load()?,
            source: store.selected_source().unwrap_or_default(),
            policy: store.read_policy(None),
            community: store.community_policy(),
            signer_policies: store.signer_policies(),
            store,
            running: HashMap::new(),
            failures: HashMap::new(),
            sampler: None,
            usage: HashMap::new(),
        })
    }
    pub(super) fn apply_policy(
        &mut self,
        origin: super::trust::Origin,
        policy: super::store::Policy,
    ) {
        match origin {
            super::trust::Origin::User(key) => {
                self.signer_policies.insert(key, policy);
            }
            super::trust::Origin::Community => self.community = policy,
            _ => self.policy = policy,
        }
        let withdrawn: Vec<_> = self
            .running
            .keys()
            .filter(|id| {
                !self
                    .registry
                    .find(id)
                    .is_ok_and(|r| self.policy_for(r.origin).allow(&r.manifest).is_ok())
            })
            .cloned()
            .collect();
        self.running.retain(|id, _| !withdrawn.contains(id));
        self.sampler = None;
        self.usage.clear();
    }

    fn enforce_trust(&mut self) {
        let allowed = |id: &str| {
            self.registry
                .find(id)
                .is_ok_and(|r| r.enabled && self.store.local.allow(r.origin, &r.manifest).is_ok())
        };
        self.running.retain(|id, _| allowed(id));
        self.failures.retain(|id, _| allowed(id));
        self.sampler = None;
        self.usage.clear();
    }

    pub fn scan(&self, directory: &Path) -> Result<super::catalog::Catalog> {
        let mut catalog = self.store.scan(directory)?;
        catalog.entries.retain(|candidate| {
            if let Err(error) = self.policy_for(candidate.origin).allow(&candidate.manifest) {
                catalog
                    .warnings
                    .push(format!("{}: {error}", candidate.manifest.id));
                return false;
            }
            true
        });
        Ok(catalog)
    }

    pub fn sample(&mut self, visible: bool) -> bool {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        if !visible || self.running.is_empty() {
            self.sampler = None;
            return !std::mem::take(&mut self.usage).is_empty();
        }
        let pids: Vec<_> = self
            .running
            .values()
            .map(|p| Pid::from_u32(p.pid()))
            .collect();
        let sys = self.sampler.get_or_insert_with(System::new);
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .without_tasks(),
        );
        let old = std::mem::take(&mut self.usage);
        for (id, process) in &self.running {
            if let Some(stat) = sys.process(Pid::from_u32(process.pid())) {
                self.usage.insert(
                    id.clone(),
                    (
                        stat.memory(),
                        old.contains_key(id).then(|| stat.cpu_usage()),
                    ),
                );
            }
        }
        self.usage != old
    }
    pub fn inspect(&self, path: &Path) -> Result<Preview> {
        let preview = self.store.inspect(&self.registry, path)?;
        self.policy_for(preview.origin).allow(&preview)?;
        Ok(preview)
    }
    pub fn items(&self) -> Vec<Item> {
        self.registry
            .records
            .iter()
            .map(|record| {
                let id = &record.manifest.id;
                let status = if let Err(e) = self
                    .store
                    .local
                    .allow(record.origin, &record.manifest)
                    .and_then(|_| record.manifest.compatible())
                    .and_then(|_| self.policy_for(record.origin).allow(&record.manifest))
                {
                    Status::Blocked(e.to_string())
                } else if let Some(process) = self.running.get(id) {
                    Status::Running(process.pid())
                } else if let Some(error) = self.failures.get(id) {
                    error.clone()
                } else if record.enabled {
                    Status::Ready
                } else {
                    Status::Disabled
                };
                Item {
                    origin: record.origin,
                    manifest: record.manifest.clone(),
                    enabled: record.enabled,
                    values: record.settings(),
                    previous: record
                        .previous
                        .clone()
                        .filter(|m| self.store.local.allow(record.origin, m).is_ok()),
                    usage: self
                        .usage
                        .get(id)
                        .copied()
                        .filter(|_| self.running.contains_key(id)),
                    status,
                }
            })
            .collect()
    }
    pub(super) fn present(&mut self, next: super::presentation::Presentation) -> bool {
        if self.presentation.as_ref() == Some(&next) {
            return false;
        }
        self.presentation = Some(next);
        let before = self.running.len();
        self.running.retain(|id, process| {
            let result = self.registry.find(id).and_then(|record| {
                let m = &record.manifest;
                if m.requests(super::capabilities::PRESENTATION) {
                    let ctx = m.context(record.activity_granted(), self.presentation.as_ref())?;
                    process.sync_context(&ctx)?;
                }
                Ok(())
            });
            if let Err(e) = result {
                self.failures.insert(id.clone(), failure(&e));
                return false;
            }
            true
        });
        if self.running.len() == before {
            return false;
        }
        self.sampler = None;
        self.usage.clear();
        true
    }

    pub(super) fn send_activity(
        &mut self,
        state: &'static str,
        journal: &super::events::Journal,
    ) -> bool {
        let before = self.running.len();
        self.running.retain(|id, process| {
            let subscribed = self
                .registry
                .find(id)
                .is_ok_and(|r| r.enabled && r.activity_granted());
            let delivery = process.activity(subscribed.then_some(state)).and_then(|_| {
                if subscribed
                    && self
                        .registry
                        .find(id)?
                        .manifest
                        .requests(super::events::AGENT)
                {
                    process.events(id, state, journal)?;
                }
                Ok(())
            });
            if let Err(e) = delivery {
                self.failures.insert(id.clone(), failure(&e));
                return false;
            }
            true
        });
        if self.running.len() != before {
            self.sampler = None;
            self.usage.clear();
            return true;
        }
        false
    }

    pub fn poll(&mut self) -> bool {
        let before = self.running.len();
        self.running.retain(|id, process| {
            if !process.exited() {
                return true;
            }
            self.failures.insert(
                id.clone(),
                Status::Failed("插件意外退出或连接中断 / Plugin exited or disconnected".into()),
            );
            false
        });
        let exited = self.running.len() != before;
        if exited {
            self.sampler = None; // Release cached process handles, also when the last plugin exits.
            self.usage.clear();
        }
        exited
    }

    // Bound each monitor tick to one timeout, even if several plugins hang.
    pub(super) fn check_health(&mut self) -> bool {
        let Some((id, _)) = self
            .running
            .iter()
            .filter_map(|(id, p)| Some((id, p.probe_due()?)))
            .min_by_key(|(_, last)| *last)
        else {
            return false;
        };
        self.probe(&id.clone()).is_err()
    }

    pub(super) fn probe(&mut self, id: &str) -> Result<()> {
        let process = self
            .running
            .get_mut(id)
            .context("插件未运行 / Not running")?;
        if let Err(error) = process.ping() {
            self.running.remove(id);
            self.sampler = None;
            self.usage.clear();
            self.failures.insert(id.into(), failure(&error));
            return Err(error);
        }
        Ok(())
    }
    fn stop(&mut self, id: &str) -> Result<()> {
        if let Some(mut process) = self.running.remove(id) {
            let stopped = process.stop();
            self.sampler = None; // Release cached process handles, also when the last plugin exits.
            self.usage.clear();
            stopped?;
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
        self.policy_for(record.origin).allow(m)?;
        ensure!(
            !m.needs_grant(record.activity_granted()),
            "请先授权分享智能体状态 / Grant agent activity first"
        );
        let storage = self.store.storage(id)?;
        let executable = self.store.checked(m, record.origin)?;
        let mut process = Process::start_with_bridge(
            &executable,
            &storage,
            id,
            &m.version,
            m.requests(super::capabilities::REMOTE_BRIDGE),
        )?;
        if m.requests(super::capabilities::CONTEXT) {
            process
                .sync_context(&m.context(record.activity_granted(), self.presentation.as_ref())?)?;
        }
        process.ping()?;
        self.running.insert(id.to_owned(), process);
        self.failures.remove(id);
        Ok(())
    }
    pub(crate) fn open_remote_terminal(
        &mut self,
        id: &str,
        req: super::runtime::remote_terminal::TerminalOpenReq,
    ) -> Result<(
        super::runtime::remote_terminal::RemoteStream,
        super::runtime::remote_terminal::TerminalOpenResp,
    )> {
        let record = self.registry.find(id)?;
        ensure!(
            record.manifest.requests(super::capabilities::TERMINAL_V2),
            "插件未声明 terminal.provider.v2 / Plugin does not declare terminal.provider.v2"
        );
        self.running
            .get_mut(id)
            .context("请先启动 / Start plugin first")?
            .open_remote_terminal(req)
    }

    pub(crate) fn plugin_bridge(&self, id: &str) -> Option<&super::runtime::bridge::Bridge> {
        self.running.get(id).and_then(Process::bridge)
    }

    pub(super) fn remote_workspace_plugins(&self) -> Vec<(String, super::runtime::bridge::Bridge)> {
        self.running
            .iter()
            .filter_map(|(id, proc_)| {
                let rec = self.registry.find(id).ok()?;
                if rec.manifest.requests(super::capabilities::REMOTE_WORKSPACE) {
                    Some((id.clone(), proc_.bridge()?.clone()))
                } else {
                    None
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn execute(
        &mut self,
        shortcut: Shortcut,
        writable: bool,
    ) -> Result<super::services::Effect> {
        self.dispatch(
            Invocation::Command(shortcut),
            writable,
            None,
            Default::default(),
        )
    }

    pub(super) fn dispatch(
        &mut self,
        invocation: Invocation,
        writable: bool,
        project: Option<u64>,
        exchange: super::exchange::Exchange,
    ) -> Result<super::services::Effect> {
        use super::capabilities::{BINDING, PANEL};
        use super::services::Effect;
        ensure!(writable, "工作区只读 / Read-only workspace");
        self.poll();
        let (id, version) = match &invocation {
            Invocation::Command(cmd) => (&cmd.plugin, &cmd.version),
            Invocation::Panel {
                plugin, version, ..
            } => (plugin, version),
        };
        let record = self.registry.find(id)?;
        ensure!(
            record.enabled && &record.manifest.version == version,
            "插件不可用 / Plugin unavailable"
        );
        self.store.local.allow(record.origin, &record.manifest)?;
        self.store.trust_current()?;
        self.policy_for(record.origin).allow(&record.manifest)?;
        record.manifest.compatible()?;
        ensure!(
            self.store.load()? == self.registry,
            "请先刷新插件 / Refresh plugins first"
        );
        // Validate the actual mount and confirmation before launching any process.
        if let Invocation::Command(shortcut) = &invocation {
            let (cmd, lazy) = record.manifest.resolve(shortcut)?;
            ensure!(
                !cmd.confirm || shortcut.confirmed,
                "需确认插件命令 / Plugin command requires confirmation"
            );
            if lazy && !self.running.contains_key(id) {
                self.apply(Action::Start(id.clone()), None, writable)?;
            }
        }
        let record = self.registry.find(id)?;
        ensure!(
            !self.failures.contains_key(id)
                && (record.manifest.kind != Kind::Native || self.running.contains_key(id)),
            "插件不可用 / Plugin unavailable"
        );
        let binding = project.filter(|_| record.manifest.requests(BINDING));
        let mut polling = false;
        let mut confirmed = false;
        let command = match &invocation {
            Invocation::Command(shortcut) => {
                let (cmd, _) = record.manifest.resolve(shortcut)?;
                Some(cmd)
            }
            Invocation::Panel { action, text, .. } => {
                ensure!(
                    record.manifest.requests(PANEL),
                    "未声明面板能力 / Panel not declared"
                );
                confirmed = self
                    .running
                    .get(id)
                    .is_some_and(|p| p.confirmed_button(action));
                polling = self
                    .running
                    .get_mut(id)
                    .context("插件已停止 / Plugin stopped")?
                    .check_action(project, action, text.as_deref())?;
                None
            }
        };
        let settings = record.settings();
        let lang = self
            .presentation
            .as_ref()
            .map(|p| p.lang)
            .unwrap_or_default();
        let name = record.manifest.display_name(lang).to_owned();
        let text = match command.map(|cmd| &cmd.action).unwrap_or(&Operation::Native) {
            Operation::Notify(text) => record
                .manifest
                .localized(
                    lang,
                    &format!("notify.{}", command.context("Missing command")?.id),
                    text,
                )
                .to_owned(),
            Operation::Toggle(k) => {
                let command = command.context("Missing command")?;
                let value = !settings[k]
                    .as_bool()
                    .context("Expected a boolean setting")?;
                let title = record
                    .manifest
                    .localized(lang, &format!("command.{}", command.id), &command.title)
                    .to_owned();
                let key = k.clone();
                self.store.configure(&mut self.registry, id, &key, value)?;
                format!(
                    "{title} · {}",
                    if value {
                        lang.t("开", "ON")
                    } else {
                        lang.t("关", "OFF")
                    }
                )
            }
            Operation::View(_) => {
                anyhow::bail!("此命令由主程序处理 / This command is handled by the host")
            }
            Operation::Terminal => {
                let command = command.context("Missing command")?;
                ensure!(
                    project.is_some() || !record.manifest.requests(BINDING),
                    "请先选择项目 / Select a project first"
                );
                ensure!(
                    command.confirm && record.manifest.requests(super::capabilities::TERMINAL),
                    "请先授权此插件终端 / Confirm this plugin terminal first"
                );
                let storage = self.store.storage(id)?;
                let executable = self.store.checked(&record.manifest, record.origin)?;
                let size = crate::terminal::Size::INITIAL;
                let stream = self
                    .running
                    .get_mut(id)
                    .context("请先启动 / Start plugin first")?
                    .open_terminal(
                        &executable,
                        &storage,
                        &command.id,
                        size.cols,
                        size.rows,
                        binding,
                    )?;
                return Ok(super::services::Effect::Terminal(stream));
            }
            Operation::OpenPanel(_) | Operation::Native => {
                let process = self
                    .running
                    .get_mut(id)
                    .context("请先启动 / Start plugin first")?;
                let (method, mut params) = match &invocation {
                    Invocation::Command(cmd) => (
                        "executeCommand",
                        serde_json::json!({"command":cmd.command,"settings":settings}),
                    ),
                    Invocation::Panel { action, text, .. } => (
                        "panelAction",
                        serde_json::json!({"action":action,"text":text}),
                    ),
                };
                let mut exchange = exchange;
                let component = if let Invocation::Panel { action, .. } = &invocation
                    && super::exchange::authorize(
                        &record.manifest,
                        action,
                        confirmed && !polling,
                        &mut exchange,
                        &mut params,
                    )? {
                    Some(action)
                } else {
                    None
                };
                match process.invoke(method, params, binding).and_then(|reply| {
                    let reply = if let Some(action) = component {
                        #[cfg(windows)]
                        let reply = super::exchange::manage(process, action, &exchange, reply)?;
                        #[cfg(windows)]
                        if reply["service"] == "componentV2"
                            && matches!(
                                action.as_str(),
                                "component.start"
                                    | "component.restart"
                                    | "component.listen"
                                    | "component.upgrade"
                            )
                        {
                            let action = if action == "component.upgrade" {
                                "component.restart"
                            } else {
                                action.as_str()
                            };
                            let outcome = (|| -> Result<()> {
                                let exe = self.store.checked(&record.manifest, record.origin)?;
                                let storage = self.store.storage(id)?;
                                super::runtime::component::run(&exe, &storage, action, reply)
                            })();
                            if let Err(err) = &outcome
                                && let Some(progress) = &exchange.progress
                            {
                                progress.set_outcome(super::exchange::OpOutcome::Failed(
                                    err.to_string(),
                                ));
                            }
                            process.invoke(
                                "componentResult",
                                serde_json::json!({"error":outcome.err().map(|e|e.to_string())}),
                                None,
                            )?
                        } else {
                            reply
                        }
                        #[cfg(not(windows))]
                        super::exchange::manage(process, action, &exchange, reply)?
                    } else {
                        reply
                    };
                    let effect = super::services::decode(
                        reply,
                        record.manifest.requests(super::services::CAPABILITY),
                        || self.store.storage(id),
                    )?;
                    ensure!(
                        !matches!(&effect,Effect::Panel(spec) if spec.live.is_some())
                            || record.manifest.requests(super::capabilities::LIVE),
                        "未声明动态面板能力 / Live panel not declared"
                    );
                    ensure!(
                        !matches!(effect, Effect::Panel(_)) || record.manifest.requests(PANEL),
                        "未声明面板能力 / Panel not declared"
                    );
                    ensure!(
                        command.is_some()
                            || matches!(effect, Effect::Panel(_) | Effect::Message(_)),
                        "无效面板响应 / Invalid panel response"
                    );
                    ensure!(
                        !command.is_some_and(|c| matches!(c.action, Operation::OpenPanel(_)))
                            || matches!(effect, Effect::Panel(_)),
                        "面板命令未返回面板 / Panel command did not return a panel"
                    );
                    if let Effect::Panel(spec) = &effect {
                        let dashboard = spec.live.as_ref().is_some_and(|v| v.dashboard.is_some());
                        let inline = record.manifest.requests(super::capabilities::INLINE);
                        if let Some(live) = &spec.live {
                            ensure!(
                                !live.uses_rows()
                                    || record.manifest.requests(super::capabilities::ROWS),
                                "Dashboard rows not declared"
                            );
                            ensure!(
                                !live
                                    .controls
                                    .iter()
                                    .any(|c| matches!(c, super::services::Control::Path { .. }))
                                    || record.manifest.requests(super::capabilities::PATH_PICKER),
                                "Path picker not declared"
                            );
                            ensure!(
                                live.bound_projects.is_empty()
                                    || record.manifest.requests(super::capabilities::SELECTION),
                                "Workspace selection not declared"
                            );
                        }
                        ensure!(
                            !dashboard || record.manifest.requests(super::capabilities::DASHBOARD),
                            "Dashboard not declared"
                        );
                        ensure!(
                            !inline || dashboard,
                            "Inline panels cannot switch to a nested menu"
                        );
                        ensure!(
                            inline || !spec.live.as_ref().is_some_and(|v| v.busy),
                            "Inline progress not declared"
                        );
                    }
                    Ok(effect)
                }) {
                    Ok(super::services::Effect::Message(text)) => text,
                    Ok(service) => {
                        if let Effect::Panel(ref spec) = service {
                            process.show_panel(project, spec);
                        }
                        return Ok(service);
                    }
                    Err(e) => {
                        self.running.remove(id);
                        self.sampler = None;
                        self.usage.clear();
                        self.failures.insert(id.clone(), failure(&e));
                        return Err(e);
                    }
                }
            }
        };
        Ok(super::services::Effect::Message(format!("[{name}] {text}")))
    }

    /// 提供「远程主机」的插件要一直在后台运行，启用后直接启动，不必再点一次。
    /// 只限官方签名的版本和以前随主程序附带的旧版，其他原生插件仍由用户手动启动。
    fn starts_when_enabled(&self, id: &str) -> bool {
        use super::{bundled, capabilities::REMOTE_WORKSPACE, trust::Origin};
        self.registry.find(id).is_ok_and(|record| {
            let m = &record.manifest;
            let trusted = match record.origin {
                Origin::Official => true,
                Origin::Developer => bundled::formerly_bundled(m),
                _ => false,
            };
            trusted && m.kind == Kind::Native && m.requests(REMOTE_WORKSPACE)
        })
    }

    /// 主程序打开时恢复运行，见 [`Self::starts_when_enabled`]。
    /// 失败记在插件状态里，可在列表中重试，不影响其他插件。
    pub(super) fn start_enabled(&mut self) {
        let records = self.registry.records.iter().filter(|r| r.enabled);
        let ids: Vec<_> = records.map(|r| r.manifest.id.clone()).collect();
        for id in ids {
            if self.starts_when_enabled(&id) && !self.running.contains_key(&id) {
                let _ = self.apply(Action::Start(id), None, true);
            }
        }
    }

    fn check_settings(&self, id: &str) -> Result<()> {
        let record = self.registry.find(id)?;
        self.store.local.allow(record.origin, &record.manifest)?;
        self.store.trust_current()?;
        self.policy_for(record.origin).allow(&record.manifest)?;
        record.manifest.compatible()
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
            Action::Trust(change) => {
                let result = self.store.change_trust(change, &mut self.registry);
                self.signer_policies = self.store.signer_policies();
                self.enforce_trust();
                result?;
            }
            Action::Refresh => {
                let trust = self.store.load_trust();
                self.store.local = trust.as_ref().cloned().unwrap_or_default();
                self.signer_policies = self.store.signer_policies();
                self.enforce_trust();
                trust?;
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
                self.install_candidate(candidate)?;
            }
            Action::Rollback(id) => {
                ensure!(
                    !self.running.contains_key(&id),
                    "请先停止插件 / Stop before rollback"
                );
                if let Some(previous) = &self.registry.find(&id)?.previous {
                    self.policy_for(self.registry.find(&id)?.origin)
                        .allow(previous)?;
                }
                self.store.rollback(&mut self.registry, &id)?;
                self.failures.remove(&id);
            }
            Action::Restart(id) => {
                ensure!(
                    self.running.contains_key(&id) || self.failures.contains_key(&id),
                    "插件未运行 / Not running"
                );
                self.stop(&id)?;
                return self.apply(Action::Start(id), None, writable);
            }
            Action::SetField(id, key, value) => {
                self.check_settings(&id)?;
                self.store.set_field(&mut self.registry, &id, &key, value)?;
            }
            Action::ResetFields(id) => {
                self.check_settings(&id)?;
                self.store.reset_fields(&mut self.registry, &id)?;
            }
            Action::Configure(id, key, value) => {
                self.check_settings(&id)?;
                self.store.configure(&mut self.registry, &id, &key, value)?;
                if key == super::AGENT_ACTIVITY {
                    let m = &self.registry.find(&id)?.manifest;
                    if m.needs_grant(value) {
                        self.stop(&id)?;
                    } else if let Some(process) = self.running.get_mut(&id) {
                        let result = (|| -> Result<()> {
                            if !value {
                                process.activity(None)?;
                            }
                            if m.requests(super::capabilities::CONTEXT) {
                                process
                                    .sync_context(&m.context(value, self.presentation.as_ref())?)?;
                            }
                            Ok(())
                        })();
                        if let Err(err) = result {
                            self.running.remove(&id);
                            self.sampler = None;
                            self.usage.clear();
                            self.failures.insert(id.clone(), failure(&err));
                            return Err(err);
                        }
                    }
                }
            }
            Action::Enable(id) => {
                let record = self.registry.find(&id)?;
                self.policy_for(record.origin).allow(&record.manifest)?;
                self.store.enable(&mut self.registry, &id, true)?;
                self.failures.remove(&id);
                if self.starts_when_enabled(&id) && !self.running.contains_key(&id) {
                    return self.apply(Action::Start(id), None, writable);
                }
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
                        self.failures.insert(id, failure(&error));
                    }
                    return Err(error);
                }
            }
            Action::Stop(id) => self.stop(&id)?,
        }
        Ok(())
    }
}

fn failure(error: &anyhow::Error) -> Status {
    if error.is::<super::runtime::Unresponsive>() {
        Status::Unresponsive
    } else {
        Status::Failed(format!("{error:#}"))
    }
}
