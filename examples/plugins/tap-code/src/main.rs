mod core;
mod dashboard;
mod devices;
mod imports;
mod lan;
mod local;
mod management;
mod panel;
mod projects;
mod stream;
mod sync;

use anyhow::{Context, Result, ensure};
use clim_plugin_sdk::{self as sdk, Panel, PanelAction, Plugin, Reply};
use core::{Client, address};
use serde_json::json;
use std::io;

#[derive(Clone)]
struct View(Panel, sdk::Live);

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
        )
    }
    fn section(mut self, label: &str) -> Self {
        self.1.controls.push(sdk::Control::Section {
            label: label.into(),
        });
        self
    }
    fn toggle(mut self, id: &str, label: &str, on: bool) -> Self {
        self.1.controls.push(sdk::Control::Toggle {
            id: id.into(),
            label: label.into(),
            on,
        });
        self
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
                .map(|(value, label)| sdk::Choice { value, label })
                .collect(),
        });
        self
    }
    fn input(mut self, id: &str, label: &str, placeholder: &str) -> Self {
        self.1.controls.push(sdk::Control::Input {
            id: id.into(),
            label: label.into(),
            placeholder: placeholder.into(),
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
    maintenance: Option<String>,
    importing: Option<imports::Pending>,
    history_tab: bool,
    last_board: Option<View>,
    device_page: usize,
    network: lan::Network,
    sync: sync::Sync,
    #[cfg(windows)]
    operation: Option<local::Operation>,
    #[cfg(windows)]
    start_address: Option<std::net::SocketAddrV4>,
    project: Option<u64>,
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
        if id == "logout" {
            Client::forget()?;
            *self = Self {
                english: self.english,
                project: self.project,
                ..Default::default()
            };
            return Ok(self.detect());
        }
        let saved = Client::load()
            .context("无法读取本机连接；请核对 Windows 账户，或清除记录后重新连接。")?;
        match id {
            #[cfg(windows)]
            "component.check"
            | "component.install"
            | "component.update"
            | "component.uninstall" => {
                if id != "component.check" {
                    ensure!(
                        local::discover().is_none(),
                        "请先停止内核 / Stop Core first"
                    );
                }
                self.maintenance = Some(id.to_owned());
                return Ok(View::new("Core", ""));
            }
            #[cfg(windows)]
            "component.start" => {
                self.operation = Some(local::Operation::start(
                    self.start_address
                        .take()
                        .context("请重新检查监听 / Check listener again")?,
                )?);
                return Ok(View::new("Core", ""));
            }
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
                    anyhow::anyhow!("{e}。请到内核设备列表核对并撤销多余的 FarDock 授权。")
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
        if matches!(
            id,
            "component.stop" | "component.restart" | "component.listen"
        ) {
            let (core, change) = if id == "component.listen" {
                let (core, ip, _) = self
                    .network
                    .review
                    .take()
                    .context("请重新选择网卡 / Select adapter again")?;
                (core, Some(ip))
            } else {
                (
                    self.detected.take().context("请重新检测 / Check again")?,
                    None,
                )
            };
            self.operation = Some(local::Operation::prepare(
                core,
                &c,
                change,
                id == "component.stop",
            )?);
            return Ok(View::new("Core", ""));
        }
        if matches!(id, "board.history" | "board.active") {
            self.history_tab = id == "board.history";
            return self.dashboard(&c, None);
        }
        if let Some(tool) = id.strip_prefix("route.") {
            self.choices.select_profile(
                &mut c,
                self.project.context("Missing project")?,
                tool,
                &text.context("Missing profile")?,
            )?;
            return self.dashboard(&c, None);
        }
        if id == "workspace.route" {
            self.choices
                .set_mapping(self.project, std::mem::take(&mut self.sync.shared))?;
            return self.dashboard(&c, None);
        }
        if matches!(id, "workspace.sync" | "workspace.all") {
            let progress =
                self.sync
                    .start(&c, self.project, id == "workspace.all", self.english)?;
            return self.sync_feedback(progress);
        }
        if id == "workspace.resume" {
            let [project] = self.sync.shared.as_slice() else {
                anyhow::bail!("请重新核对项目 / Check project")
            };
            ensure!(
                Some(project.id) == self.project,
                "项目已切换 / Project changed"
            );
            c.info()?;
            let result = self.choices.resume(&mut c, project)?;
            return self.notice(&format!("{} · {}", result.0.title, result.0.body));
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
            if id.starts_with("lan.") && self.network.review.is_some() {
                return self.dashboard(&c, None);
            }
            let pairing = if next.1.controls.is_empty() {
                Some(next)
            } else {
                None
            };
            return self.dashboard(&c, pairing);
        }
        match id {
            "home" => match c.info() {
                Ok(info) => self.online(&c, info, None),
                Err(err) => Ok(self.connection_problem(&c, err)),
            },
            "add" => {
                let path = text.context("请复制目标目录")?;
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
                let message = self.choices.act(&mut c, local, id, text.as_deref())?;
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
        #[cfg(windows)]
        if (self.operation.is_some() || self.maintenance.is_some()) && result.is_ok() {
            return Reply::Manage;
        }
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
            self.management(&mut view);
            view = self.disconnected_board(view);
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
                Control::Choice { id, .. } | Control::Input { id, .. } => {
                    self.offered.push((id.clone(), true))
                }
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
        self.project = binding;
        self.history_tab = false;
        self.device_page = 0;
        self.choices = Default::default();
        self.last_board = None;
        self.network.review = None;
        Ok(self.reply("home", None))
    }
}

impl Plugin for App {
    fn exchange(&mut self, rows: Vec<sdk::ProjectRef>) -> io::Result<()> {
        self.sync.shared = rows;
        Ok(())
    }
    #[cfg(windows)]
    fn component_result(&mut self, error: Option<String>) -> io::Result<Reply> {
        if let Some(action) = self.maintenance.take() {
            let result = if let Some(error) = error {
                Err(anyhow::anyhow!("{error}"))
            } else {
                let message = match action.as_str() {
                    "component.install" => self.t(
                        "内核已安装，请核对监听后启动。",
                        "Installed. Check the listener before starting.",
                    ),
                    "component.update" => self.t(
                        "内核版本已核对，请手动启动。",
                        "Version verified. Start Core when ready.",
                    ),
                    _ => self.t(
                        "内核已卸载，数据和配置已保留。",
                        "Removed Core. Data and configuration retained.",
                    ),
                };
                self.notice(message)
            };
            return Ok(self.render("component.done", result));
        }
        let result = self.component_finished(error);
        if matches!(result, Ok(None)) {
            return Ok(Reply::Recover);
        }
        Ok(self.render(
            "component.done",
            result.and_then(|r| r.context("Missing result")),
        ))
    }
    fn component_status(&mut self, message: String) -> io::Result<Reply> {
        if self.maintenance.take().as_deref() != Some("component.check") {
            return Ok("Stale operation".into());
        }
        let result = self.notice(&message);
        Ok(self.render("component.done", result))
    }
    fn profile_result(&mut self, reply: sdk::ProfileResult) -> io::Result<Reply> {
        let result = self.finish_import(reply);
        Ok(self.render("profile.done", result))
    }
    fn context(&mut self, ctx: sdk::HostContext) -> io::Result<()> {
        self.english = ctx.presentation.is_some_and(|p| p.locale == "en-US");
        Ok(())
    }

    fn command(&mut self, _: &str, _: &sdk::Fields) -> io::Result<Reply> {
        self.open(None)
    }
    fn bound_command(&mut self, _: &str, _: &sdk::Fields, id: u64) -> io::Result<Reply> {
        self.open(Some(id))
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
        if let Some(tool) = action.strip_prefix("workspace.import.") {
            self.offered.clear();
            return Ok(match self.begin_import(tool) {
                Ok(request) => request,
                Err(err) => self.render(action, Err(err)),
            });
        }
        let reply = self.reply(action, text);
        self.sync.shared.clear();
        Ok(reply)
    }
}

fn run() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    if let Some(launch) = sdk::terminal::launch()? {
        let id = std::env::var("CLIM_PROJECT_BINDING")?.parse()?;
        let c = match Client::load() {
            Ok(Some(c)) => c,
            _ => {
                let (_, mut writer) = launch.accept()?;
                writer.set_writable(false)?;
                writer.output("[Tap Code] 请先从状态栏连接 Core 并绑定项目。 / Connect and bind a project first.\r\n")?;
                return Ok(());
            }
        };
        return projects::start(&c, id, launch);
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
