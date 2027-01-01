mod core;
mod dashboard;
mod devices;
mod lan;
mod local;
mod management;
mod panel;
mod projects;
#[cfg(windows)]
mod sources;
mod sync;
#[cfg(windows)]
mod updates;

use anyhow::{Context, Result, ensure};
use clim_plugin_sdk::{self as sdk, Panel, PanelAction, Plugin, Reply};
use core::{Client, address};
use serde_json::json;
use std::io;

#[derive(Clone)]
struct View(Panel, sdk::Live, sdk::DashboardDetails);

impl View {
    fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self(
            Panel {
                title: title.into(),
                body: body.into(),
                actions: vec![],
                qr: None,
            },
            sdk::Live::default(),
            sdk::DashboardDetails::default(),
        )
    }
    fn choice(
        mut self,
        id: &str,
        label: &str,
        selected: &str,
        options: Vec<(String, String)>,
    ) -> Self {
        self.1.controls.push(sdk::Control::Choice {
            id: id.into(),
            label: label.into(),
            selected: selected.into(),
            options: options
                .into_iter()
                .map(|(value, label)| sdk::Choice {
                    value,
                    label,
                    detail: None,
                })
                .collect(),
        });
        self
    }
    fn path(mut self, id: &str, label: &str, extension: Option<&str>) -> Self {
        self.1.controls.push(sdk::Control::Path {
            id: id.into(),
            label: label.into(),
            directory: extension.is_none(),
            extension: extension.unwrap_or_default().into(),
        });
        self
    }
    fn input(mut self, id: &str, label: &str, placeholder: &str) -> Self {
        self.1.controls.push(sdk::Control::Input {
            id: id.into(),
            label: label.into(),
            placeholder: placeholder.into(),
            value: String::new(),
            note: String::new(),
            icon: None,
            beside: None,
            masked: false,
        });
        self
    }
    fn poll(mut self, id: impl Into<String>) -> Self {
        self.1.poll = Some(id.into());
        self
    }
    fn expires(mut self, ms: u64) -> Self {
        self.1.expires_at = Some(ms);
        self
    }
    fn push(
        mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        confirm: bool,
        paste: bool,
    ) -> Self {
        self.0.actions.push(PanelAction {
            id: id.into(),
            label: label.into(),
            confirm,
            paste,
            icon: None,
            danger: false,
        });
        self
    }
    fn action(self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.push(id, label, false, false)
    }
    fn confirm(self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.push(id, label, true, false)
    }
    fn paste(self, id: &str, label: &str) -> Self {
        self.push(id, label, true, true)
    }
    fn qr(mut self, payload: impl Into<String>) -> Self {
        self.0.qr = Some(payload.into());
        self
    }
}

fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if out.len() + c.len_utf8() > max - 3 {
            out.push('…');
            break;
        }
        if c.is_control()
            || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            out.push(' ')
        } else {
            out.push(c)
        }
    }
    out
}

#[derive(Default)]
struct App {
    english: bool,
    devices: devices::Devices,
    #[cfg(windows)]
    maintenance: Option<local::deployment::Pending>,
    #[cfg(windows)]
    sources: sources::Sources,
    #[cfg(windows)]
    updates: updates::Updates,
    #[cfg(windows)]
    service_pending: bool,
    rows: bool,
    combined: bool,
    version_details: bool,
    last_board: Option<View>,
    device_page: usize,
    network: lan::Network,
    sync: sync::Sync,
    #[cfg(windows)]
    start: Option<management::Start>,
    project: Option<u64>,
    folder_preview: Option<(String, String)>,
    choices: projects::Choices,
    base: Option<String>,
    detected: Option<local::LocalCore>,
    offered: Vec<(String, bool)>,
}

impl App {
    fn handle(&mut self, id: &str, text: Option<String>) -> Result<View> {
        if self.sync.busy() {
            let progress = self.sync.progress(self.english)?;
            return self.sync_feedback(progress);
        }
        #[cfg(windows)]
        if id.starts_with("feed.") {
            return self.update_action(id, text.as_deref());
        }
        #[cfg(windows)]
        if id.starts_with("source.") {
            if matches!(id, "source.edit" | "source.local" | "source.zip") {
                self.updates.clear();
            }
            let message = match self.sources.edit(id, text.as_deref()) {
                Ok((zh, en)) => {
                    if id == "source.save" {
                        self.updates = updates::Updates::load(&self.sources.active);
                        self.updates.manual = true;
                    }
                    self.t(zh, en).to_owned()
                }
                Err(e) => e.to_string(),
            };
            if self.sources.editing
                && let Some(board) = self.source_feedback(&message)
            {
                return Ok(board);
            }
            return self.notice(&message);
        }
        if id == "logout" {
            Client::forget()?;
            *self = Self {
                english: self.english,
                rows: self.rows,
                combined: self.combined,
                project: self.project,
                #[cfg(windows)]
                sources: std::mem::take(&mut self.sources),
                #[cfg(windows)]
                updates: std::mem::take(&mut self.updates),
                ..Default::default()
            };
            return Ok(self.detect());
        }
        let saved = Client::load()
            .context("无法读取本机连接；请核对 Windows 账户，或清除记录后重新连接。")?;
        #[cfg(windows)]
        let id = match id {
            "start.adapter" => {
                self.start
                    .as_mut()
                    .context("请刷新 / Refresh")?
                    .select(text.as_deref().context("请选择网卡 / Select adapter")?)?;
                "home"
            }
            "start.refresh" => "home",
            _ => id,
        };
        match id {
            "detect" => return Ok(self.detect()),
            "manual" => return Ok(self.manual()),
            "base" => {
                self.base = Some(address(text.as_deref().context("请复制地址")?)?);
                self.detected = None;
                return Ok(self.manual());
            }
            "token" => {
                let c = Client::login(
                    self.base.clone().context("请先选择地址")?,
                    text.context("请复制令牌")?,
                )?;
                return self.dashboard(&c, None);
            }
            "authorize" => {
                let core = self.detected.take().context("请重新检测本机内核")?;
                let c = core.connect().map_err(|e| {
                    anyhow::anyhow!("{e}。请到内核设备列表核对并撤销多余的 CLI-Manager 授权。")
                })?;
                return self.dashboard(&c, None);
            }
            _ => {}
        }
        let Some(mut c) = saved else {
            return Ok(if self.base.is_some() && self.detected.is_none() {
                self.manual()
            } else {
                self.detect()
            });
        };
        #[cfg(windows)]
        if id == "component.stop" {
            let core = self.detected.take().context("请重新检测 / Check again")?;
            local::Operation::stop(core, &c)?;
            self.devices = Default::default();
            self.network = Default::default();
            return Ok(View::new(
                self.t("网络连接", "Network"),
                self.t(
                    "内核已停止，启动后可重新连接。授权、绑定和历史已保留。",
                    "Start Core to reconnect. Authorizations, bindings and history are retained.",
                ),
            ));
        }
        if matches!(id, "workspace.sync" | "workspace.all") {
            let progress =
                self.sync
                    .start(&c, self.project, id == "workspace.all", self.english)?;
            return self.sync_feedback(progress);
        }
        if id == "board.version" || id == "board.network" {
            match id {
                "board.version" => self.version_details = !self.version_details,
                _ => self.network.editing = !self.network.editing,
            }
            return self.dashboard(&c, None);
        }
        if matches!(id, "bind.edit" | "unbind" | "bind.apply") {
            self.folder_preview = None;
        }
        if matches!(id, "lan.refresh" | "lan.adapter" | "lan.forget") {
            ensure!(
                self.devices.address().is_none(),
                "请先完成或取消配对 / Finish or cancel pairing first"
            );
            if id == "lan.adapter" {
                self.network
                    .select(text.as_deref().context("请选择网卡 / Choose an adapter")?)?;
            } else if id == "lan.forget" {
                c.mobile = None;
                c.save()?;
                self.network.forget_https();
            }
            return self.dashboard(&c, None);
        }
        if matches!(id, "phone" | "mobile") || id.starts_with("lan.") || id.starts_with("device.") {
            if id == "device.list" || id.starts_with("device.page.") {
                self.device_page = id
                    .strip_prefix("device.page.")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                return self.dashboard(&c, None);
            }
            let next = self
                .network
                .show(&mut c, &mut self.devices, self.english, id, text)?;
            if id.starts_with("device.revoke.") {
                return self.notice(self.t("已撤销该设备的访问权限。", "Device access revoked."));
            }
            return self.dashboard(&c, Some(next));
        }
        match id {
            "home" => match c.info() {
                Ok(info) => self.online(&c, info, None),
                Err(err) => Ok(self.connection_problem(&c, err)),
            },
            "add.local" => {
                let path = text.context("Missing folder")?;
                ensure!(
                    c.base.starts_with("http://127.0.0.1:")
                        && path.len() <= 512
                        && std::path::Path::new(&path).is_absolute(),
                    "请选择本机项目目录（路径不超过 512 字节） / Choose a local project folder (512 bytes max)"
                );
                self.folder_preview = Some((c.base.clone(), path));
                self.dashboard(&c, None)
            }
            "add.cancel" => {
                self.folder_preview = None;
                self.dashboard(&c, None)
            }
            "add" | "add.confirm" => {
                ensure!(
                    (id == "add.confirm") == c.base.starts_with("http://127.0.0.1:"),
                    "连接已变更，请刷新 / Connection changed. Refresh first."
                );
                let path = if id == "add.confirm" {
                    let (_, path) = self
                        .folder_preview
                        .take()
                        .filter(|(base, _)| *base == c.base)
                        .context("请重新选择目录 / Choose the folder again")?;
                    path
                } else {
                    text.context("请复制目标目录")?
                };
                let name = path
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("");
                ensure!(!name.is_empty(), "请输入完整目录");
                c.post("/projects", json!({"path":path,"name":name}))?;
                self.notice(self.t(
                    "目录已添加，请在项目下拉框选择绑定。",
                    "Directory added. Select it in the project dropdown.",
                ))
            }
            _ => {
                let local = self
                    .project
                    .context("请选择本地项目 / Select a local project")?;
                let message = self.choices.bind(&mut c, local, id, text.as_deref())?;
                if let Some(message) = message {
                    self.notice(&message)
                } else {
                    self.dashboard(&c, None)
                }
            }
        }
    }

    fn reply(&mut self, id: &str, text: Option<String>) -> Reply {
        self.choices.english = self.english;
        let result = self.handle(id, text);
        self.render(id, result)
    }

    fn render(&mut self, id: &str, result: Result<View>) -> Reply {
        let mut view = result.unwrap_or_else(|err| {
            let message = clean(&err.to_string(), 290);
            if id != "home"
                && !matches!(id, "base" | "token" | "authorize")
                && let Ok(board) = self.notice(&message)
            {
                return board;
            }
            let mut v = match id {
                "base" | "token" => self.manual(),
                "authorize" => self.detect(),
                _ => View::new(self.t("无法读取连接", "Connection unavailable"), "")
                    .action("home", self.t("重试", "Retry"))
                    .confirm(
                        "logout",
                        self.t("清除本机连接与项目绑定", "Forget connection and bindings"),
                    ),
            };
            v.0.body = format!("{message}\n{}", clean(&v.0.body, 480));
            v
        });
        if view.1.dashboard.is_none() {
            view = self.disconnected_board(view);
        } else {
            #[cfg(windows)]
            {
                self.start = None;
            }
        }
        if !self.rows
            && let Some(board) = &mut view.1.dashboard
        {
            for section in &mut board.sections {
                section.details = None;
            }
        }
        if !view.1.busy {
            self.last_board = Some(view.clone());
        }
        self.offered = view
            .0
            .actions
            .iter()
            .map(|a| (a.id.clone(), a.paste))
            .collect();
        for control in &view.1.controls {
            use sdk::Control;
            match control {
                Control::Section { .. } => {}
                Control::Toggle { id, .. } => self.offered.push((id.clone(), false)),
                Control::Choice { id, .. }
                | Control::Input { id, .. }
                | Control::Path { id, .. } => self.offered.push((id.clone(), true)),
            }
        }
        if let Some(id) = &view.1.poll {
            self.offered.push((id.clone(), false));
        }
        if view.1.busy {
            self.offered
                .retain(|(id, _)| Some(id) == view.1.poll.as_ref());
        }
        Reply::LivePanel(view.0, view.1)
    }

    fn open(&mut self, binding: Option<u64>) -> io::Result<Reply> {
        self.folder_preview = None;
        self.project = binding;
        #[cfg(windows)]
        {
            self.start = None;
            self.maintenance = None;
            self.sources = sources::Sources::load();
            self.updates = updates::Updates::load(&self.sources.active);
        }
        self.version_details = false;
        self.network = Default::default();
        self.device_page = 0;
        self.choices = Default::default();
        self.last_board = None;
        Ok(self.reply("home", None))
    }
}

impl Plugin for App {
    fn exchange(&mut self, rows: Vec<sdk::ProjectRef>) -> io::Result<()> {
        self.sync.shared = rows;
        Ok(())
    }
    #[cfg(windows)]
    fn release_file(
        &mut self,
        file: std::result::Result<std::path::PathBuf, String>,
    ) -> io::Result<Reply> {
        let Some(pending) = self.maintenance.take() else {
            return Ok("Stale operation".into());
        };
        let file = file.map_err(anyhow::Error::msg);
        let upgrade = self.updates.pending_restart.take();
        let result = if pending.checking() {
            let message = self.updates.finish_check(
                file.and_then(|path| pending.index(&path, local::installation().is_none())),
            );
            self.notice(&message)
        } else {
            let installing = pending.installing();
            let mut done = file.and_then(|path| pending.finish(Some(&path), self.english));
            if installing
                && let Ok(message) = &mut done
                && self
                    .updates
                    .remember_install(std::path::Path::new("."))
                    .is_err()
            {
                message.push_str(self.t(
                    " 未能保存更新来源，请在下次检测前核对。",
                    " Could not save the update source. Verify it before the next check.",
                ));
            }
            if let Some(expected) = upgrade
                && done.is_ok()
            {
                self.updates.clear();
                let result = self.after_download(expected);
                return Ok(match result {
                    Ok(request) => request,
                    Err(e) => self.render("component.done", Err(e)),
                });
            }
            self.package_done(done)
        };
        Ok(self.render("component.done", result))
    }
    fn context(&mut self, ctx: sdk::HostContext) -> io::Result<()> {
        self.rows = ctx.supports("ui.panel.rows.v1");
        self.combined = ctx.supports("component.upgrade.v1");
        self.english = ctx.presentation.is_some_and(|p| p.locale == "en-US");
        Ok(())
    }

    fn command(&mut self, _: &str, _: &sdk::Fields) -> io::Result<Reply> {
        self.open(None)
    }
    fn bound_command(&mut self, _: &str, _: &sdk::Fields, id: u64) -> io::Result<Reply> {
        self.open(Some(id))
    }
    #[cfg(windows)]
    fn component_result(&mut self, error: Option<String>) -> io::Result<Reply> {
        if !std::mem::take(&mut self.service_pending) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.devices = Default::default();
        self.network = Default::default();
        let switch = self.updates.switch.take();
        if error.is_none() && switch.is_some() {
            local::deployment::Switch::forget_stage();
            self.updates.staged = None;
            self.updates.clear();
        }
        self.updates.previous = local::deployment::Switch::previous();
        self.updates.rollback = false;
        let result = match error {
            None if switch.is_some() => self.notice(self.t(
                "已切换版本，内核健康检查通过。",
                "Switched and verified Core health.",
            )),
            Some(e) => Err(anyhow::anyhow!("{e}")),
            None => self.handle("home", None),
        };
        Ok(self.render("component.done", result))
    }
    fn panel_action(
        &mut self,
        action: &str,
        text: Option<String>,
        binding: Option<u64>,
    ) -> io::Result<Reply> {
        if self.project != binding
            || !self
                .offered
                .iter()
                .any(|(id, paste)| id == action && *paste == text.is_some())
        {
            return Ok("操作已失效，请重新打开面板 / Reopen the panel".into());
        }
        #[cfg(windows)]
        if matches!(
            action,
            "component.check"
                | "component.install"
                | "component.update"
                | "component.uninstall"
                | "component.upgrade"
        ) {
            self.offered.clear();
            if action == "component.update"
                && let Some(plan) = self.updates.switch.take()
            {
                let result = self.package_done(plan.apply_offline().map(|_| {
                    self.t("已切换，请启动内核。", "Switched. Start Core.")
                        .to_owned()
                }));
                return Ok(self.render("component.done", result));
            }
            let source = if action == "component.check" {
                local::deployment::Source {
                    repository: self.updates.repo().into(),
                    ..Default::default()
                }
            } else if action == "component.uninstall" {
                local::deployment::Source::default()
            } else if let Some(target) = &self.updates.target {
                target.clone()
            } else if self.updates.manual {
                self.sources.active.clone()
            } else {
                return Ok(self.render(
                    action,
                    Err(anyhow::anyhow!(
                        "请重新检测版本或手动选择安装包 / Check again or select a package"
                    )),
                ));
            };
            let upgrade = if action == "component.upgrade" {
                let installed = local::installation().unwrap_or_default();
                match self.updates.upgrade_plan(&installed) {
                    Ok(plan) => Some(plan),
                    Err(e) => return Ok(self.render(action, Err(e))),
                }
            } else {
                None
            };
            let operation =
                if upgrade.is_some() || (action == "component.install" && self.updates.stage) {
                    "stage"
                } else {
                    action
                };
            let pending = match local::deployment::Pending::prepare(operation, source) {
                Ok(p) => p,
                Err(e) => return Ok(self.render(action, Err(e))),
            };
            if action == "component.uninstall" {
                let result = self.package_done(pending.finish(None, self.english));
                return Ok(self.render("component.done", result));
            }
            return Ok(match pending.request() {
                Ok(Some(request)) => {
                    self.updates.pending_restart = upgrade;
                    self.maintenance = Some(pending);
                    request
                }
                Ok(None) if upgrade.is_some() => {
                    self.render(action, Err(anyhow::anyhow!("Expected a GitHub release")))
                }
                Ok(None) => {
                    let result = self.package_done(pending.direct(self.english));
                    self.render("component.done", result)
                }
                Err(err) => self.render(action, Err(err)),
            });
        }
        #[cfg(windows)]
        if matches!(
            action,
            "component.start" | "component.restart" | "component.listen"
        ) {
            self.offered.clear();
            return Ok(match self.service_request(action) {
                Ok(request) => request,
                Err(e) => self.render(action, Err(e)),
            });
        }
        let reply = self.reply(action, text);
        self.sync.shared.clear();
        Ok(reply)
    }
}

fn run() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    #[cfg(windows)]
    if local::run_service()? {
        return Ok(());
    }
    Ok(sdk::serve_plugin(
        "fardock.tap-code",
        env!("CARGO_PKG_VERSION"),
        App::default(),
    )?)
}

fn main() {
    if run().is_err() {
        std::process::exit(1)
    }
}
