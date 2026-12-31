use super::{Action, Item, Status, host::Host, registry::Preview};
use crate::{
    settings::Section,
    workspace::{Page, Workspace},
};
use anyhow::{Result, ensure};
use gpui::{AppContext, Context, PathPromptOptions, Task};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const RENAME_HOST: &str = "workspace.rename_host";

type SharedHost = Arc<Mutex<Host>>;

enum Pick {
    Package,
    Browse,
    Updates(Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckPhase {
    Checking,
    Checked,
    Retry,
}

struct UpdateCheck {
    target: Option<String>,
    phase: CheckPhase,
}

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) surface_epoch: u64,
    pub(crate) popup: Option<super::popup::Popup>,
    pub source: super::MarketSource,
    pub items: Vec<Item>,
    pub(super) events: super::events::Journal,
    pub trust: super::trust::LocalTrust,
    pub catalog: Option<super::catalog::Catalog>,
    check: Option<UpdateCheck>,
    pub preview: Option<Preview>,
    pub busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    pub error: Option<String>,
    pub confirm: Option<String>,
    host: Option<SharedHost>,
    remote_watched: std::collections::HashSet<String>,
    monitor: Option<Task<()>>,
    epoch: u64,
    last_sync: Option<std::time::Instant>,
}

enum Job {
    Inspect(PathBuf),
    Scan {
        directory: PathBuf,
        reveal: bool,
    },
    Online,
    Source(super::MarketSource, bool),
    Picture(Box<super::catalog::Candidate>),
    Candidate(Box<super::catalog::Candidate>),
    Apply(Action),
    Invoke(super::Shortcut),
    PanelAction {
        plugin: String,
        version: String,
        action: String,
        text: Option<String>,
        approved: Option<Box<super::exchange::Exchange>>,
    },
}

impl Panel {
    pub(crate) fn has_enabled_remote_workspace(&self) -> bool {
        self.items.iter().any(|item| {
            item.enabled
                && !matches!(item.status, Status::Disabled | Status::Blocked(_))
                && item
                    .manifest
                    .requests(super::capabilities::REMOTE_WORKSPACE)
        })
    }

    pub(crate) fn store_configured(&self) -> bool {
        !self.source.repository.is_empty()
            && self.source.key.as_deref().is_none_or(|key| {
                super::trust::parse_key(key).is_ok_and(|k| self.trust.keys.contains(&k))
            })
    }
    pub(crate) fn check_phase(&self, id: &str) -> Option<CheckPhase> {
        self.check
            .as_ref()
            .filter(|check| check.target.as_deref().is_none_or(|target| target == id))
            .map(|check| check.phase)
    }

    fn finish_check(&mut self, current: bool, succeeded: bool) {
        if !current {
            self.check = None;
        } else if let Some(check) = &mut self.check {
            check.phase = if succeeded && self.catalog.as_ref().is_some_and(|cat| !cat.offline) {
                CheckPhase::Checked
            } else {
                CheckPhase::Retry
            };
        }
    }

    /// 已经读过插件登记。在这之前列表为空，不代表没有安装。
    pub(crate) fn loaded(&self) -> bool {
        self.host.is_some()
    }

    pub(crate) fn shared_host(&self) -> Option<SharedHost> {
        self.host.clone()
    }

    pub(crate) fn needs_sync(&self) -> bool {
        match &self.catalog {
            None => true,
            Some(catalog) => {
                catalog.serial.is_some()
                    && self
                        .last_sync
                        .is_none_or(|last| last.elapsed() >= Duration::from_secs(300))
            }
        }
    }

    pub(crate) fn transferring(&self) -> bool {
        self.cancel.is_some()
    }

    pub(crate) fn cancelling(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Acquire))
    }

    pub(crate) fn cancel_transfer(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }

    pub(crate) fn leave(&mut self, cx: &mut Context<Workspace>) {
        self.popup = None;
        self.surface_epoch += 1;
        self.cancel_transfer();
        self.epoch += 1;
        self.check = None;
        self.confirm = None;
        self.discard_preview(cx);
    }

    fn discard_preview(&mut self, cx: &mut Context<Workspace>) {
        if let Some(staged) = self.preview.take() {
            cx.background_spawn(async move {
                drop(staged);
            })
            .detach();
        }
    }
}

impl Workspace {
    pub(crate) fn on_plugin_page(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Plugins && !self.restoring
    }

    pub(crate) fn plugin_cancel(&mut self, cx: &mut Context<Self>) {
        self.plugins.discard_preview(cx);
        self.plugins.error = None;
        cx.notify();
    }

    pub(crate) fn request_market_source(
        &mut self,
        source: super::MarketSource,
        save: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_plugin_job(Job::Source(source, save), cx);
    }

    pub(crate) fn plugin_online(&mut self, cx: &mut Context<Self>) {
        self.run_plugin_job(Job::Online, cx);
    }

    pub(crate) fn plugin_picture(
        &mut self,
        candidate: super::catalog::Candidate,
        cx: &mut Context<Self>,
    ) {
        self.run_plugin_job(Job::Picture(Box::new(candidate)), cx);
    }

    pub(crate) fn plugin_check_updates(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        let job = match &self.plugins.catalog {
            Some(cat) if cat.serial.is_none() => Job::Scan {
                directory: cat.directory.clone(),
                reveal: false,
            },
            _ if self.plugins.store_configured() => Job::Online,
            _ => return self.pick_plugin_path(Pick::Updates(target), cx),
        };
        self.start_plugin_check(job, target, cx);
    }

    fn start_plugin_check(&mut self, job: Job, target: Option<String>, cx: &mut Context<Self>) {
        if self.plugins.busy || self.picking {
            return;
        }
        self.run_plugin_job(job, cx);
        if self.plugins.busy {
            self.plugins.check = Some(UpdateCheck {
                target,
                phase: CheckPhase::Checking,
            });
        }
    }

    pub(crate) fn plugin_candidate(
        &mut self,
        candidate: super::catalog::Candidate,
        cx: &mut Context<Self>,
    ) {
        self.run_plugin_job(Job::Candidate(Box::new(candidate)), cx);
    }

    pub(crate) fn plugin_directory(&mut self, cx: &mut Context<Self>) {
        self.pick_plugin_path(Pick::Browse, cx);
    }
    pub(crate) fn plugin_import(&mut self, cx: &mut Context<Self>) {
        self.pick_plugin_path(Pick::Package, cx);
    }
    fn pick_plugin_path(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let folder = !matches!(pick, Pick::Package);
        if self.picking
            || self.plugins.busy
            || self.plugins.preview.is_some()
            || !self.provider_writable(cx)
        {
            return;
        }
        self.picking = true;
        self.plugins.confirm = None;
        let epoch = self.plugins.epoch;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                (if folder {
                    self.t("选择插件包目录", "Choose a package folder")
                } else {
                    self.t("选择 .fdplug 插件包", "Choose a .fdplug package")
                })
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let selected = rx.await;
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.on_plugin_page() || epoch != ui.plugins.epoch {
                    return;
                }
                match selected {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            match pick {
                                Pick::Package => ui.run_plugin_job(Job::Inspect(path), cx),
                                Pick::Browse => ui.run_plugin_job(
                                    Job::Scan {
                                        directory: path,
                                        reveal: true,
                                    },
                                    cx,
                                ),
                                Pick::Updates(target) => ui.start_plugin_check(
                                    Job::Scan {
                                        directory: path,
                                        reveal: false,
                                    },
                                    target,
                                    cx,
                                ),
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        ui.plugins.error =
                            Some(ui.t("选择文件失败", "Could not select file").into())
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn invoke_plugin(&mut self, shortcut: super::Shortcut, cx: &mut Context<Self>) {
        if self.plugins.busy || self.plugins.preview.is_some() {
            self.show(
                self.t("请先完成插件操作", "Finish the current plugin action first"),
                cx,
            );
            return;
        }
        let Some(item) = self.plugins.items.iter().find(|i| i.accepts(&shortcut)) else {
            self.show(self.t("插件入口已失效", "Plugin entry unavailable"), cx);
            return;
        };
        if let Ok((cmd, _)) = item.manifest.resolve(&shortcut)
            && let Some(key) = cmd.singleton()
            && self
                .plugins
                .popup
                .as_ref()
                .is_some_and(|popup| popup.reuses(item, self.project_id(), key))
        {
            return;
        }
        if !self.confirm_plugin_command(&shortcut, cx) {
            self.run_plugin_job(Job::Invoke(shortcut), cx);
        }
    }

    pub(super) fn invoke_panel_action(
        &mut self,
        plugin: String,
        version: String,
        action: String,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_plugin_job(
            Job::PanelAction {
                plugin,
                version,
                action,
                text,
                approved: None,
            },
            cx,
        );
    }

    pub(super) fn invoke_selection(
        &mut self,
        (plugin, version, _): (String, String, Status),
        action: String,
        approved: super::exchange::Exchange,
        cx: &mut Context<Self>,
    ) {
        self.run_plugin_job(
            Job::PanelAction {
                plugin,
                version,
                action,
                text: None,
                approved: Some(Box::new(approved)),
            },
            cx,
        );
    }

    pub(crate) fn plugin_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Action::Uninstall(id) = &action
            && self.plugins.confirm.as_ref() != Some(id)
        {
            return;
        }
        self.run_plugin_job(Job::Apply(action), cx);
    }

    fn run_plugin_job(&mut self, mut job: Job, cx: &mut Context<Self>) {
        if self.plugins.busy
            || self.restoring
            || self.plugins.preview.is_some() != matches!(job, Job::Apply(Action::Install))
        {
            return;
        }
        if !matches!(job, Job::Apply(Action::Refresh)) && !self.provider_writable(cx) {
            return;
        }
        // Keep the dashboard mounted during a command or refresh, without letting a
        // late response reopen it if the user closed it during the request.
        let refreshing = matches!(job, Job::PanelAction { .. }) && self.plugins.popup.is_some();
        if refreshing {
            let lang = self.lang();
            if let Some(popup) = &mut self.plugins.popup {
                popup.pending = true;
                if let Job::PanelAction { action, .. } = &job
                    && super::exchange::notice(action, lang).is_some()
                {
                    popup.progress = Some(
                        lang.t(
                            "正在处理 · 关闭不会取消操作",
                            "Working · Closing will not cancel",
                        )
                        .into(),
                    );
                }
            }
        } else {
            self.plugins.popup = None;
        }
        let singleton = if let Job::Invoke(cmd) = &job {
            self.plugins
                .items
                .iter()
                .find(|i| i.accepts(cmd))
                .and_then(|i| i.manifest.resolve(cmd).ok()?.0.singleton())
                .map(str::to_owned)
        } else {
            None
        };
        let owner = match &job {
            Job::Invoke(cmd) => Some((cmd.plugin.clone(), cmd.version.clone())),
            Job::PanelAction {
                plugin, version, ..
            } => Some((plugin.clone(), version.clone())),
            _ => None,
        };
        let invoking = owner.is_some();
        let surface_epoch = self.plugins.surface_epoch;
        let project = self.project_id();
        let mut exchange = match &mut job {
            Job::PanelAction {
                action, approved, ..
            } if super::exchange::notice(action, self.lang()).is_some() => {
                approved.take().map_or_else(
                    || super::exchange::Exchange::capture(&self.prefs, project, action),
                    |data| *data,
                )
            }
            _ => Default::default(),
        };
        if matches!(&job,Job::PanelAction{action,..} if action.starts_with("component.")) {
            let (tx, rx) = std::sync::mpsc::channel();
            exchange.progress = Some(tx);
            let started = std::time::Instant::now();
            cx.spawn(async move |weak, cx| {
                let mut stage = "check";
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    match rx.try_recv() {
                        Ok(s) => stage = s,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                        Err(_) => {}
                    }
                    let active = weak.update(cx, |ui, cx| {
                        let name = match stage {
                            "check_update" => ui.t("检查组件版本", "Checking for updates"),
                            "download" => ui.t("下载组件", "Downloading component"),
                            "install" => {
                                ui.t("校验并安装组件", "Verifying and installing component")
                            }
                            "uninstall" => {
                                ui.t("卸载组件 · 保留数据", "Removing component · Keeping data")
                            }
                            "update" => ui.t("校验并更新组件", "Verifying and updating component"),
                            "stop" => ui.t("停止服务", "Stopping service"),
                            "start" => ui.t("启动并检查监听", "Starting and checking listener"),
                            "restart" => {
                                ui.t("重启服务并核对会话", "Restarting and checking sessions")
                            }
                            _ => ui.t("核对配置与会话", "Checking settings and sessions"),
                        };
                        let Some(p) = ui.plugins.popup.as_mut().filter(|p| p.pending) else {
                            return false;
                        };
                        p.progress = Some(format!("{name} · {} s", started.elapsed().as_secs()));
                        cx.notify();
                        true
                    });
                    if !matches!(active, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        let installed = matches!(
            job,
            Job::Apply(Action::Install | Action::Rollback(_) | Action::Uninstall(_))
        );
        let rescan = matches!(job, Job::Scan { reveal: false, .. });
        let read_cache = matches!(job, Job::Apply(Action::Refresh))
            && self.on_plugin_page()
            && self.plugins.catalog.is_none()
            && self.workspace_writable();
        let syncing = matches!(job, Job::Online);
        let configuring = match &job {
            Job::Source(_, save) => Some(*save),
            _ => None,
        };
        let network = syncing
            || configuring.is_some()
            || matches!(job, Job::Picture(_))
            || matches!(&job,Job::Candidate(c) if c.online());
        let cancel = network.then(|| Arc::new(AtomicBool::new(false)));
        let reveal = matches!(job, Job::Scan { reveal: true, .. });
        let success = match &job {
            Job::Apply(Action::Trust(_)) => {
                Some(self.t("本地信任设置已更新", "Local trust settings updated"))
            }
            Job::Apply(Action::Rollback(_)) => Some(self.t(
                "已回退，需重新启用",
                "Rolled back. Enable the plugin to use it.",
            )),
            Job::Apply(Action::Install) => {
                let old = self.plugins.preview.as_ref().and_then(|pkg| {
                    self.plugins
                        .items
                        .iter()
                        .find(|it| it.manifest.id == pkg.id)
                });
                Some(match old {
                    None => self.t(
                        "插件已安装，需手动启用",
                        "Installed. Enable the plugin to use it.",
                    ),
                    Some(item)
                        if matches!(item.status, Status::Running(_))
                            && self
                                .plugins
                                .preview
                                .as_ref()
                                .is_some_and(|m| m.needs_grant(false)) =>
                    {
                        self.t(
                            "插件已更新，请重新授权并启动",
                            "Updated. Grant permission and start the plugin.",
                        )
                    }
                    Some(item) if matches!(item.status, Status::Running(_)) => {
                        self.t("插件已更新并重新启动", "Plugin updated and restarted")
                    }
                    Some(_) => self.t(
                        "插件已更新，保留原启用状态",
                        "Plugin updated. Enabled state retained.",
                    ),
                })
            }
            Job::Apply(Action::Uninstall(_)) => Some(self.t(
                "已卸载，插件数据已保留",
                "Uninstalled. Plugin data retained.",
            )),
            _ => None,
        };
        let writable = self.workspace_writable();
        let proxy = network.then(|| self.prefs.connections.market_proxy());
        let presentation = self.plugin_presentation();
        let state = &mut self.plugins;
        if rescan || syncing || reveal || installed || matches!(job, Job::Apply(Action::Trust(_))) {
            state.check = None;
        }
        state.busy = true;
        state.cancel = cancel.clone();
        state.error = None;
        state.confirm = None;
        state.monitor = None;
        let epoch = state.epoch;
        let existing = state.host.clone();
        let opening = existing.is_none();
        let preview = state.preview.take();
        let request = cx.background_spawn(async move {
            let host = match existing {
                Some(h) => h,
                None => Arc::new(Mutex::new(Host::open()?)),
            };
            let mut bundled = None;
            let mut service = host
                .lock()
                .map_err(|_| anyhow::anyhow!("插件服务不可用 / Plugin service unavailable"))?;
            service.present(presentation);
            if opening && writable {
                bundled = service.install_bundled().err();
            }
            let current = || {
                cancel
                    .as_ref()
                    .is_none_or(|flag| !flag.load(Ordering::Acquire))
            };
            let base = match &job {
                Job::Source(source, _) => source,
                _ => &service.source,
            }
            .releases();
            let get = |url: &str, limit: usize, active: &dyn Fn() -> bool| {
                let proxy = proxy
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Not a transfer"))?;
                crate::online::plugin_get(&base, proxy, url, limit, active)
            };
            let mut picture = None;
            let mut message = None;
            let mut catalog = None;
            let result = match job {
                Job::PanelAction {
                    plugin,
                    version,
                    action,
                    text,
                    ..
                } => service
                    .dispatch(
                        super::host::Invocation::Panel {
                            plugin,
                            version,
                            action,
                            text,
                        },
                        writable,
                        project,
                        exchange,
                    )
                    .map(|effect| {
                        message = Some(effect);
                        None
                    }),
                Job::Invoke(shortcut) => service
                    .dispatch(
                        super::host::Invocation::Command(shortcut),
                        writable,
                        project,
                        exchange,
                    )
                    .map(|text| {
                        message = Some(text);
                        None
                    }),
                Job::Source(source, save) => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service
                        .load_market(source, Some(save), &get, &current)
                        .map(|loaded| {
                            catalog = Some(loaded);
                            None
                        })
                }
                Job::Online => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service
                        .apply(Action::Refresh, None, writable)
                        .and_then(|_| service.sync_market(&get, &current))
                        .map(|result| {
                            catalog = Some(result);
                            None
                        })
                }
                Job::Picture(c) => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service.download(&c, &get, &current).map(|_| {
                        picture = Some(c.manifest);
                        None
                    })
                }
                Job::Scan {
                    directory: path, ..
                } => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service
                        .apply(Action::Refresh, None, writable)
                        .and_then(|_| service.scan(&path))
                        .map(|result| {
                            catalog = Some(result);
                            None
                        })
                }
                Job::Candidate(candidate) => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    if candidate.online() {
                        service.download(&candidate, &get, &current).map(Some)
                    } else {
                        service.inspect_candidate(&candidate).map(Some)
                    }
                }
                Job::Inspect(path) => {
                    ensure!(writable, "工作区只读 / Read-only workspace");
                    service.inspect(&path).map(Some)
                }
                Job::Apply(action) => service.apply(action, preview, writable).and_then(|()| {
                    if read_cache && !service.source.repository.is_empty() {
                        catalog = service.cached_market()?;
                    }
                    Ok(None)
                }),
            };
            let result = match (result, bundled) {
                (Ok(_), Some(error)) => {
                    Err(error.context("预装插件未能装好 / Bundled plugin not installed"))
                }
                (result, _) => result,
            };
            let items = service.items();
            let trust = service.store.local.clone();
            let source = service.source.clone();
            drop(service);
            Ok::<_, anyhow::Error>((
                host, items, trust, source, result, message, catalog, picture,
            ))
        });
        cx.spawn(async move |view, cx| {
            let response = request.await;
            let _ = view.update(cx, |ui, cx| {
                let cancelled = ui
                    .plugins
                    .cancel
                    .take()
                    .is_some_and(|flag| flag.load(Ordering::Acquire));
                let current = !cancelled && ui.on_plugin_page() && epoch == ui.plugins.epoch;
                ui.plugins.busy = false;
                let previous = ui.plugins.popup.take_if(|p| refreshing && p.pending);
                let present = !refreshing || previous.is_some();
                let mut count = 0;
                let result: Result<_> =
                    response.and_then(|(host, items, trust, source, result, message, catalog, picture)| {
                        if source != ui.plugins.source || ui.plugins.trust != trust {
                            ui.plugins.source = source;
                            ui.plugins.trust = trust;
                            ui.plugins.last_sync = None;
                            ui.plugins.catalog = None;
                            ui.plugins.check = None;
                            ui.market.clear_media();
                        }
                        if current && let Some(m) = picture {
                            ui.market_show_picture(m, cx);
                        }
                        if let Some(found) = &catalog {
                            count = found.latest().count();
                        }
                        if current && configuring != Some(false) && let Some(catalog) = catalog {
                            if configuring == Some(true) {
                                ui.plugins.check = None;
                            }
                            ui.market.clear_media();
                            if catalog.offline {
                                ui.show(
                                    ui.t(
                                        "插件目录刷新失败，当前显示的是缓存，请重试",
                                        "Catalog refresh failed. Showing cached plugins. Try again.",
                                    ),
                                    cx,
                                );
                            } else if (rescan || syncing)
                                && ui
                                    .plugins
                                    .check
                                    .as_ref()
                                    .is_none_or(|check| check.target.is_none())
                            {
                                let n = items
                                    .iter()
                                    .filter(|it| catalog.update_for(it).is_some())
                                    .count();
                                let notice = if !catalog.warnings.is_empty() {
                                    ui.t(
                                        "部分插件包已跳过，请在插件市场查看详情",
                                        "Some packages were skipped. See Marketplace.",
                                    )
                                } else if n == 0 {
                                    ui.t(
                                        "当前目录未找到可直接更新的插件",
                                        "No eligible updates in this catalog",
                                    )
                                } else {
                                    ui.t("有可用的插件更新", "Plugin updates available")
                                };
                                ui.show(notice, cx);
                            }
                            if (syncing || configuring == Some(true)) && !catalog.offline {
                                ui.plugins.last_sync = Some(std::time::Instant::now());
                            }
                            ui.plugins.catalog = Some(catalog);
                            if reveal {
                                ui.market.open_explore();
                            }
                        }
                        ui.plugins.host = Some(host);
                        ui.plugins.events.sync(&items);
                        ui.plugins.items = items;
                        if let (Some((id, version)), Some(effect)) = (owner, message)
                            && present
                            && surface_epoch == ui.plugins.surface_epoch
                            && (!matches!(
                                effect,
                                super::services::Effect::Terminal(_)
                                    | super::services::Effect::Panel(_)
                            ) || project == ui.project_id())
                        {
                            ui.plugin_effect(&id, &version, effect, singleton, cx);
                            if let (Some(popup), Some(old)) = (&mut ui.plugins.popup, previous) {
                                popup.resume_refresh(old);
                            }
                        }
                        result
                    });
                if let Some(save)=configuring {
                    if current {ui.finish_market_source(save,result.map(|_|count).map_err(|e| format!("{e:#}")),cx);}
                    ui.monitor_plugins(cx);
                    cx.notify();
                    return;
                }
                if rescan || syncing {
                    ui.plugins.finish_check(current, result.is_ok());
                }
                match result {
                    Ok(candidate) => {
                        if current && installed {
                            ui.market.open_installed();
                        }
                        ui.plugins.preview = candidate;
                        if !current {
                            ui.plugins.discard_preview(cx);
                        }
                        if let Some(text) = success {
                            ui.show(text, cx);
                        }
                    }
                    Err(_) if cancelled => {}
                    Err(error) => {
                        if current
                            && rescan
                            && let Some(cat) = &mut ui.plugins.catalog
                        {
                            // Retain the selected directory for Retry, never reuse stale packages.
                            cat.entries.clear();
                            cat.warnings.clear();
                        }
                        ui.plugins.error = Some(format!("{error:#}"));
                        if invoking {
                            ui.show(format!("{error:#}"), cx);
                        } else if !current {
                            ui.show(ui.t("插件操作失败", "Plugin operation failed"), cx);
                        }
                    }
                }
                ui.monitor_plugins(cx);
                ui.sync_remote_bridges(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn sync_remote_bridges(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let active: Vec<(String, super::remote_bridge::Bridge)> = host
            .lock()
            .ok()
            .map(|h| h.remote_workspace_plugins())
            .unwrap_or_default();
        let live_ids: std::collections::HashSet<String> =
            active.iter().map(|(id, _)| id.clone()).collect();
        let removed: Vec<String> = self
            .plugins
            .remote_watched
            .iter()
            .filter(|id| !live_ids.contains(*id))
            .cloned()
            .collect();
        for id in removed {
            self.plugins.remote_watched.remove(&id);
            self.remote.clear_plugin(&id);
        }
        for (plugin_id, bridge) in active {
            if !self.plugins.remote_watched.insert(plugin_id.clone()) {
                continue;
            }
            let rx = bridge.subscribe_events();
            let pid_init = plugin_id.clone();
            let b_init = bridge.clone();
            let init_hosts = cx.background_spawn(async move {
                let hosts = b_init
                    .call(
                        "workspace.list_hosts",
                        serde_json::json!({}),
                        Duration::from_secs(5),
                    )
                    .ok()?;
                serde_json::from_value::<Vec<crate::remote::RemoteHost>>(hosts["hosts"].clone())
                    .ok()
            });
            cx.spawn(async move |view, cx| {
                if let Some(hosts) = init_hosts.await {
                    let _ = view.update(cx, |ui, cx| {
                        ui.remote.set_hosts(&pid_init, hosts);
                        cx.notify();
                    });
                }
                while let Ok(ev) = rx.recv().await {
                    let _ =
                        view.update(cx, |ui, cx| {
                            if ev.event == "telemetry.hook" {
                                if let Ok(sig) = serde_json::from_value::<
                                    crate::remote::RemoteHookSignal,
                                >(ev.data.clone())
                                    && let Some(tab_id) = ui.tabs.iter().find_map(|t| {
                                        let r = t.remote.as_ref()?;
                                        (r.plugin_id == plugin_id
                                            && r.host_id == sig.host_id
                                            && r.session_id == sig.session_id)
                                            .then_some(t.id)
                                    })
                                {
                                    if let Some(tab) = ui.tabs.iter().find(|t| t.id == tab_id)
                                        && let Some(meta) = &tab.remote
                                        && let Ok(mut buf) = meta.log_buffer.write()
                                    {
                                        buf.set_parent_hint(sig.native_parent.clone());
                                    }
                                    ui.refresh_linked_estimate();
                                    cx.notify();
                                }
                            } else if ui.remote.apply_event(&plugin_id, &ev.event, &ev.data) {
                                ui.sync_remote_hosts(&plugin_id);
                                cx.notify();
                            }
                        });
                }
                let _ = view.update(cx, |ui, cx| {
                    ui.plugins.remote_watched.remove(&plugin_id);
                    ui.remote.clear_plugin(&plugin_id);
                    ui.sync_remote_hosts(&plugin_id);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(crate) fn remote_connect_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.connect_host",
            serde_json::json!({ "hostId": host_id }),
            cx,
        );
    }

    pub(crate) fn remote_disconnect_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.disconnect_host",
            serde_json::json!({ "hostId": host_id }),
            cx,
        );
    }

    /// 名称存在插件里，成功后由 `workspace.hosts_changed` 带回；留空恢复对方的电脑名。
    pub(crate) fn remote_rename_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            RENAME_HOST,
            serde_json::json!({ "hostId": host_id, "name": name }),
            cx,
        );
    }

    /// 主机列表变化后，让已打开的标签跟着换名，并收起已不存在的主机的改名框。
    fn sync_remote_hosts(&mut self, plugin_id: &str) {
        for tab in &mut self.tabs {
            let Some(meta) = tab.remote.as_mut().filter(|m| m.plugin_id == plugin_id) else {
                continue;
            };
            let Some(host) = self.remote.find_host(plugin_id, &meta.host_id) else {
                continue;
            };
            if host.label == meta.host_label {
                continue;
            }
            let title = |label: &str| format!("{} ({label})", meta.project_name);
            // 用户自己改过的标签名不动。
            if tab.title.as_deref() == Some(title(&meta.host_label).as_str()) {
                tab.title = Some(title(&host.label));
            }
            tab.shell_label = format!("{} · {}", host.label, meta.tool_name);
            meta.host_label = host.label.clone();
        }
        if self
            .tree_edit
            .as_ref()
            .and_then(|e| e.remote.as_ref())
            .is_some_and(|(pid, hid)| pid == plugin_id && self.remote.find_host(pid, hid).is_none())
        {
            self.tree_edit = None;
            self.preedit.clear();
        }
    }

    pub(crate) fn remote_terminate_session(
        &mut self,
        plugin_id: String,
        host_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.terminate_session",
            serde_json::json!({ "hostId": host_id, "sessionId": session_id }),
            cx,
        );
    }

    pub(crate) fn fetch_remote_git_branch(
        &mut self,
        tab_id: u64,
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let work = cx.background_spawn(async move {
            let bridge = host_arc
                .lock()
                .ok()
                .and_then(|h| h.plugin_bridge(&plugin_id).cloned())?;
            let resp = bridge
                .call(
                    "telemetry.git_branch",
                    serde_json::json!({
                        "hostId": host_id,
                        "remoteProjectId": remote_project_id,
                    }),
                    Duration::from_secs(10),
                )
                .ok()?;
            resp["branch"].as_str().map(str::to_owned)
        });
        cx.spawn(async move |view, cx| {
            let branch = work.await;
            let _ = view.update(cx, |ui, cx| {
                if let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Some(meta) = &mut tab.remote
                {
                    meta.git_branch = branch;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_remote_log_stream(
        &mut self,
        tab_id: u64,
        plugin_id: String,
        host_id: String,
        session_id: String,
        tool_name: String,
        log_buffer: std::sync::Arc<std::sync::RwLock<crate::remote::RemoteLogBuffer>>,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let buf_weak = std::sync::Arc::downgrade(&log_buffer);
        let (notify_tx, notify_rx) = async_channel::bounded::<()>(1);
        std::thread::Builder::new()
            .name(format!("remote-log-{tab_id}"))
            .spawn(move || {
                let Some(bridge) = host_arc
                    .lock()
                    .ok()
                    .and_then(|h| h.plugin_bridge(&plugin_id).cloned())
                else {
                    return;
                };
                let Ok((stream, resp)) = bridge.open_stream(
                    "telemetry.subscribe_log",
                    serde_json::json!({
                        "hostId": host_id,
                        "sessionId": session_id,
                        "tool": tool_name,
                    }),
                    super::remote_bridge::BULK_WINDOW,
                    Duration::from_secs(10),
                ) else {
                    return;
                };
                if resp["accepted"].as_bool() != Some(true) {
                    return;
                }
                while let Ok(item) = stream.recv() {
                    let Some(buf_arc) = buf_weak.upgrade() else {
                        break;
                    };
                    match item {
                        super::remote_bridge::StreamItem::Data { payload, .. } => {
                            let applied = buf_arc
                                .write()
                                .ok()
                                .is_some_and(|mut b| b.apply_frame(&payload));
                            if applied {
                                let _ = notify_tx.try_send(());
                            }
                        }
                        super::remote_bridge::StreamItem::Closed(_) => break,
                    }
                }
            })
            .ok();
        cx.spawn(async move |view, cx| {
            while notify_rx.recv().await.is_ok() {
                if view
                    .update(cx, |ui, cx| {
                        ui.refresh_linked_estimate();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn remote_upload_attachment(
        &self,
        plugin_id: &str,
        host_id: &str,
        session_id: &str,
        name: &str,
        bytes: &[u8],
    ) -> anyhow::Result<String> {
        anyhow::ensure!(
            bytes.len() <= crate::remote::REMOTE_IMAGE_MAX_BYTES,
            "attachment exceeds 20 MiB limit"
        );
        let host_arc = self
            .plugins
            .host
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Plugin host unavailable"))?;
        let bridge = host_arc
            .lock()
            .ok()
            .and_then(|h| h.plugin_bridge(plugin_id).cloned())
            .ok_or_else(|| anyhow::anyhow!("Plugin bridge unavailable"))?;
        let (stream, resp) = bridge.open_stream(
            "telemetry.upload_attachment",
            serde_json::json!({
                "hostId": host_id,
                "sessionId": session_id,
                "name": name,
            }),
            super::remote_bridge::BULK_WINDOW,
            Duration::from_secs(10),
        )?;
        anyhow::ensure!(
            resp["accepted"].as_bool() == Some(true),
            "upload stream rejected"
        );
        const CHUNK: usize = 512 * 1024;
        if bytes.is_empty() {
            stream.send_data(Vec::new(), super::remote_bridge::FLAG_END_STREAM)?;
        } else {
            let chunks: Vec<&[u8]> = bytes.chunks(CHUNK).collect();
            for (i, ch) in chunks.iter().enumerate() {
                let flag = if i + 1 == chunks.len() {
                    super::remote_bridge::FLAG_END_STREAM
                } else {
                    0
                };
                stream.send_data(ch.to_vec(), flag)?;
            }
        }
        match stream.recv()? {
            super::remote_bridge::StreamItem::Data { payload, .. } => {
                let v: serde_json::Value = serde_json::from_slice(&payload)?;
                if v["ok"].as_bool() == Some(true)
                    && let Some(path) = v["remotePath"].as_str()
                {
                    return Ok(path.to_owned());
                }
                anyhow::bail!(
                    "{}",
                    v["error"]["message"].as_str().unwrap_or("upload failed")
                )
            }
            super::remote_bridge::StreamItem::Closed(_) => {
                anyhow::bail!("upload stream closed before reply")
            }
        }
    }

    fn call_remote_rpc(
        &mut self,
        plugin_id: String,
        method: &'static str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let work = cx.background_spawn(async move {
            let bridge = host_arc
                .lock()
                .ok()
                .and_then(|h| h.plugin_bridge(&plugin_id).cloned())
                .ok_or_else(|| anyhow::anyhow!("Plugin bridge unavailable"))?;
            bridge.call(method, params, Duration::from_secs(10))
        });
        cx.spawn(async move |view, cx| {
            if let Err(err) = work.await {
                let _ = view.update(cx, |ui, cx| {
                    let message = format!("{err:#}");
                    // 旧版插件不认识改名请求。
                    let outdated =
                        method == RENAME_HOST && message.contains("unknown bridge method");
                    let message = if outdated {
                        ui.t(
                            "请先更新「局域网远程」插件，再修改主机名称",
                            "Update the LAN Remote plugin to rename hosts",
                        )
                        .to_owned()
                    } else {
                        message
                    };
                    ui.show(message, cx);
                });
            }
        })
        .detach();
    }

    fn plugin_presentation(&self) -> super::presentation::Presentation {
        super::presentation::Presentation {
            lang: self.lang(),
            theme: self.prefs.appearance.theme(self.prefs.light),
            font: self.interface_font().to_owned(),
            size: self.prefs.appearance.general.size,
        }
    }

    fn monitor_plugins(&mut self, cx: &mut Context<Self>) {
        if !self
            .plugins
            .items
            .iter()
            .any(|i| matches!(i.status, Status::Running(_)))
        {
            return;
        }
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        self.plugins.monitor = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok((visible, state, presentation, events)) = view.read_with(cx, |ui, _| {
                    let subscribed = ui.plugins.items.iter().any(|it| {
                        matches!(it.status, Status::Running(_))
                            && it
                                .values
                                .get(super::contributions::AGENT_ACTIVITY)
                                .and_then(serde_json::Value::as_bool)
                                == Some(true)
                    });
                    let state = if subscribed {
                        agent_state(
                            ui.tabs
                                .iter()
                                .filter(|t| t.live())
                                .filter_map(|t| ui.tab_hook_event(t.id)),
                        )
                    } else {
                        "idle"
                    };
                    let presentation = ui
                        .plugins
                        .items
                        .iter()
                        .any(|it| {
                            matches!(it.status, Status::Running(_))
                                && it.manifest.requests(super::capabilities::PRESENTATION)
                        })
                        .then(|| ui.plugin_presentation());
                    (
                        ui.on_plugin_page(),
                        state,
                        presentation,
                        ui.plugins.events.clone(),
                    )
                }) else {
                    break;
                };
                let service = host.clone();
                let changed = cx
                    .background_executor()
                    .spawn(async move {
                        let mut host = service.lock().ok()?;
                        let exited = host.poll();
                        let heartbeat = host.check_health();
                        let failed = presentation.is_some_and(|p| host.present(p));
                        let failed = host.send_activity(state, &events) || failed;
                        (host.sample(visible) || exited || heartbeat || failed)
                            .then(|| host.items())
                    })
                    .await;
                if let Some(items) = changed {
                    let running = items.iter().any(|i| matches!(i.status, Status::Running(_)));
                    if view
                        .update(cx, |ui, cx| {
                            ui.plugins.events.sync(&items);
                            ui.plugins.items = items;
                            ui.plugins.check_popup();
                            ui.sync_remote_bridges(cx);
                            cx.notify();
                        })
                        .is_err()
                        || !running
                    {
                        break;
                    }
                }
            }
        }));
    }
}

fn agent_state(events: impl Iterator<Item = crate::settings::Event>) -> &'static str {
    use crate::settings::Event;
    events
        .map(|event| match event {
            Event::Waiting => (4, "waiting"),
            Event::Failure => (3, "error"),
            Event::Running => (2, "working"),
            Event::Finished => (1, "success"),
            _ => (0, "idle"),
        })
        .max()
        .map_or("idle", |(_, state)| state)
}

#[test]
fn card_check_is_scoped_and_cached_or_cancelled_is_not_a_success() {
    let mut panel = Panel {
        catalog: Some(Default::default()),
        check: Some(UpdateCheck {
            target: Some("example.one".into()),
            phase: CheckPhase::Checking,
        }),
        ..Default::default()
    };
    assert_eq!(panel.check_phase("example.one"), Some(CheckPhase::Checking));
    assert_eq!(panel.check_phase("example.two"), None);
    panel.finish_check(true, true);
    assert_eq!(panel.check_phase("example.one"), Some(CheckPhase::Checked));
    assert_eq!(panel.check_phase("example.two"), None);
    panel.check.as_mut().unwrap().target = None;
    panel.finish_check(true, false);
    for id in ["example.one", "example.two"] {
        assert_eq!(panel.check_phase(id), Some(CheckPhase::Retry));
    }
    panel.finish_check(true, true);
    assert_eq!(panel.check_phase("example.two"), Some(CheckPhase::Checked));
    panel.catalog.as_mut().unwrap().offline = true;
    panel.finish_check(true, true);
    assert_eq!(panel.check_phase("example.two"), Some(CheckPhase::Retry));
    panel.finish_check(false, true);
    assert_eq!(panel.check_phase("example.two"), None);
}

#[test]
fn aggregate_agent_status_prioritizes_attention_and_excludes_details() {
    use crate::settings::Event::*;
    for (skip, expected) in ["waiting", "error", "working", "success", "idle"]
        .into_iter()
        .enumerate()
    {
        let events = [
            Waiting,
            Failure,
            Running,
            Finished,
            Interrupted,
            SessionStart,
        ];
        assert_eq!(agent_state(events.into_iter().skip(skip).rev()), expected);
    }
    assert_eq!(agent_state(std::iter::empty()), "idle");
}
