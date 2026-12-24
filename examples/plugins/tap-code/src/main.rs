mod core;
mod devices;
mod projects;
mod stream;

use anyhow::{Context, Result, ensure};
use clim_plugin_sdk::{self as sdk, Panel, PanelAction, Plugin, Reply};
use core::{Client, address};
use serde_json::json;
use std::io;

struct View(Panel);

impl View {
    fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self(Panel {
            title: title.into(),
            body: body.into(),
            actions: vec![],
            qr: None,
        })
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
    devices: devices::Devices,
    project: Option<u64>,
    choices: projects::Choices,
    base: Option<String>,
    offered: Vec<(String, bool)>,
}

impl App {
    fn home(&self, client: Option<&Client>) -> View {
        let Some(c) = client else {
            let body = format!(
                "先复制 Core 地址，再复制独立设备令牌。不要使用供应商 API Key。\n地址：{}\n登录后用 Windows DPAPI 保存。粘贴后请清空剪贴板。",
                self.base.as_deref().unwrap_or("未设置 / Not set")
            );
            let mut v = View::new("Tap Code · 连接已有内核", body)
                .paste("base", "粘贴 Core 地址 · Paste URL");
            if let Some(base) = &self.base {
                v = v.paste("token", &format!("粘贴令牌至 · {}", clean(base, 92)))
            }
            v = v.action("help", "如何连接？ · Connection help");
            return v;
        };
        let binding = self.project.and_then(|id| c.bindings.get(&id));
        let body = format!(
            "{}\n项目：{} · 会话：{}\n使用 Core 的账号、Profile 与 Hook。右键新建终端选择插件；关闭标签只断开连接。",
            c.base,
            binding.map_or("未绑定", |b| &b.name),
            binding
                .and_then(|b| b.session.as_deref())
                .unwrap_or("未选择")
        );
        let mut v =
            View::new("Tap Code · Core", body).action("status", "连接状态 · Check connection");
        if self.project.is_some() {
            v = v
                .action("projects", "绑定 Core 项目 · Bind project")
                .paste("add", "粘贴 Core 上的目录并添加 · Add project");
        }
        if binding.is_some() {
            v = v
                .action("sessions", "会话、历史与审批 · Sessions")
                .action("codex", "Codex · Profile")
                .action("claude", "Claude · Profile")
                .confirm("unbind", "解除当前项目绑定 · Unbind");
        }
        v.paste("mobile", "粘贴手机可访问的 HTTPS 地址 · Mobile URL")
            .action("device.pair", "配对手机 · Pair phone")
            .action("device.list", "设备管理 · Devices")
            .confirm("logout", "清除连接与绑定，不撤销设备或停止会话 · Forget")
    }

    fn handle(&mut self, id: &str, text: Option<String>) -> Result<View> {
        if id == "help" {
            return Ok(View::new(
                "连接已有 Core · API 1",
                "在官方 Core 管理工具中确认地址，为桌面单独生成有限期令牌。只粘贴令牌本身。\n本机示例：http://127.0.0.1:端口。远程和手机请使用同一内核的 HTTPS 根地址。\n插件不会启动、更新或停止你的服务。请在官方工具中管理服务与撤销桌面令牌。",
            ));
        }
        if id == "logout" {
            Client::forget()?;
            *self = Self {
                project: self.project,
                ..Default::default()
            };
            return Ok(self.home(None));
        }
        let Some(mut c) = Client::load().context("读取失败，请清除后重新连接")? else {
            match id {
                "base" => self.base = Some(address(text.as_deref().context("请复制地址")?)?),
                "token" => {
                    let client = Client::login(
                        self.base.clone().context("请先选择地址")?,
                        text.context("请复制令牌")?,
                    )?;
                    return Ok(self.home(Some(&client)));
                }
                _ => (),
            }
            return Ok(self.home(None));
        };
        match id {
            "home" => Ok(self.home(Some(&c))),
            "mobile" => {
                let base = address(text.as_deref().context("请复制手机连接地址")?)?;
                ensure!(
                    base.starts_with("https://"),
                    "手机需要指向同一内核的 HTTPS 地址"
                );
                c.mobile = Some(base);
                c.save()?;
                self.devices = Default::default();
                Ok(self.home(Some(&c)))
            }
            "status" => {
                let info = c.info()?;
                Ok(View::new(
                    "Core · 在线",
                    format!(
                        "API 1 · {} · {}\n手机：{}\n外部内核由你管理。退出桌面不停止服务；重启内核能否保留会话取决于 Holder。",
                        c.base,
                        clean(info["version"].as_str().unwrap_or("未报告版本"),32),
                        c.mobile.as_ref().unwrap_or(&c.base)
                    ),
                ).action("impact","检查重启影响 · Check restart impact").action("help","管理说明 · Help"))
            }
            "impact" => {
                let sessions = c.get("/sessions")?;
                let mut live = 0;
                let mut risk = 0;
                for session in sessions.as_array().context("内核未返回会话列表")? {
                    if session["status"] == "running" {
                        live += 1;
                        if session["restartEnds"] == true {
                            risk += 1
                        }
                    }
                }
                Ok(View::new(
                    "外部 Core · 重启影响",
                    format!(
                        "全内核运行中：{live}\n内核明确标记重启即结束：{risk}\n其余会话未标记风险，不代表一定能恢复。插件不会替你执行重启。"
                    ),
                ))
            }
            "add" => {
                let path = text.context("请复制目标目录")?;
                let name = path
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("");
                ensure!(!name.is_empty(), "请输入完整目录");
                c.post("/projects", json!({"path":path,"name":name}))?;
                self.choices
                    .show(&mut c, self.project.context("请选择项目")?, "projects")
            }
            id if id.starts_with("device.") => devices::command(&c, id, &mut self.devices),
            _ => self
                .choices
                .show(&mut c, self.project.context("请先选择本地项目")?, id),
        }
    }

    fn reply(&mut self, id: &str, text: Option<String>) -> Reply {
        let mut view = match self.handle(id, text) {
            Ok(v) => v,
            Err(err) => {
                let mut v = View::new("Tap Code · 操作未完成", clean(&err.to_string(), 300));
                if id == "home" {
                    v = v.confirm("logout", "清除本机连接与项目绑定 · Forget")
                }
                v
            }
        };
        if id != "home"
            && !view
                .0
                .actions
                .iter()
                .any(|a| matches!(a.id.as_str(), "base" | "status"))
        {
            view = view.action("home", "返回 · Home")
        }
        self.offered = view
            .0
            .actions
            .iter()
            .map(|a| (a.id.clone(), a.paste))
            .collect();
        Reply::Panel(view.0)
    }

    fn open(&mut self, binding: Option<u64>) -> io::Result<Reply> {
        self.project = binding;
        self.choices = Default::default();
        Ok(self.reply("home", None))
    }
}

impl Plugin for App {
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
        Ok(self.reply(action, text))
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
