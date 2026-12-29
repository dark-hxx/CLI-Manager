//! Native GPUI control panel for `clim-remote` (uses `ui.panel.dashboard.v1`,
//! `ui.panel.inline.v1`, `ui.panel.live.v1`, and `runtime.component.v2`).
use crate::{
    agent::{admin_ipc, default_data_dir},
    client::ClientEngine,
};
use clim_plugin_sdk::{
    Control, Dashboard, DashboardSection, Fields, HostContext, Live, Panel, PanelAction, Plugin,
    ProjectRef, Reply, Side,
};
use serde_json::json;
use std::io;

pub struct RemotePanel {
    engine: ClientEngine,
    zh: bool,
    bind_addr: String,
    pair_uri_draft: String,
    pair_qr: Option<String>,
    pair_expires_ms: Option<u64>,
    notice: String,
}

impl RemotePanel {
    pub fn new(engine: ClientEngine) -> Self {
        Self {
            engine,
            zh: true,
            bind_addr: "127.0.0.1:7420".into(),
            pair_uri_draft: String::new(),
            pair_qr: None,
            pair_expires_ms: None,
            notice: String::new(),
        }
    }

    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.zh { zh } else { en }
    }

    fn agent_running(&self) -> bool {
        let Ok(ep) = admin_ipc::endpoint_for_data_dir(&default_data_dir()) else {
            return false;
        };
        admin_ipc::send_request(&ep, "sessions.list", json!({})).is_ok_and(|r| r.ok)
    }

    fn render(&self) -> Reply {
        let running = self.agent_running();
        let hosts = self.engine.saved_hosts();
        let mut host_lines = Vec::new();
        for h in &hosts {
            host_lines.push(format!(
                "• {} ({}) — {:?}",
                h.label, h.endpoint_hint, h.state
            ));
        }
        let right_body = if host_lines.is_empty() {
            self.t(
                "尚未配对远端主机。粘贴对方生成的 clim-remote://pair/v1?... URI。",
                "No paired hosts yet. Paste a clim-remote://pair/v1?... URI.",
            )
            .to_owned()
        } else {
            host_lines.join("\n")
        };

        let mut left_body = format!(
            "{}: {}\n{}: {}",
            self.t("托管 Agent", "Managed Agent"),
            if running {
                self.t("运行中", "Running")
            } else {
                self.t("已停止", "Stopped")
            },
            self.t("监听地址", "Bind address"),
            self.bind_addr
        );
        if !self.notice.is_empty() {
            left_body.push('\n');
            left_body.push_str(&self.notice);
        }

        let panel = Panel {
            title: self.t("局域网远程 · LAN Remote", "LAN Remote").into(),
            body: left_body.clone(),
            qr: self.pair_qr.clone(),
            actions: vec![
                PanelAction {
                    id: "component.start".into(),
                    label: self.t("启动本机 Agent", "Start Agent").into(),
                    confirm: true,
                    paste: false,
                },
                PanelAction {
                    id: "component.stop".into(),
                    label: self.t("停止本机 Agent", "Stop Agent").into(),
                    confirm: true,
                    paste: false,
                },
                PanelAction {
                    id: "host.pair_code".into(),
                    label: self.t("生成配对码", "Generate Pair Code").into(),
                    confirm: false,
                    paste: false,
                },
                PanelAction {
                    id: "client.pair".into(),
                    label: self.t("配对并连接", "Pair & Connect").into(),
                    confirm: false,
                    paste: false,
                },
                PanelAction {
                    id: "client.refresh".into(),
                    label: self.t("刷新状态", "Refresh").into(),
                    confirm: false,
                    paste: false,
                },
            ],
        };

        let live = Live {
            bound_projects: Vec::new(),
            busy: false,
            poll: Some("poll".into()),
            expires_at: self.pair_expires_ms,
            controls: vec![
                Control::Input {
                    id: "bind_addr".into(),
                    label: self.t("本机监听 IP:Port", "Local Bind IP:Port").into(),
                    placeholder: "192.168.1.20:7420".into(),
                },
                Control::Input {
                    id: "pair_uri".into(),
                    label: self.t("远端配对 URI", "Remote Pair URI").into(),
                    placeholder: "clim-remote://pair/v1?...".into(),
                },
            ],
            dashboard: Some(Dashboard {
                sections: vec![
                    DashboardSection {
                        side: Side::Left,
                        title: self.t("本机被控端 (Agent)", "Host Agent").into(),
                        body: left_body,
                        items: vec![
                            "bind_addr".into(),
                            "component.start".into(),
                            "component.stop".into(),
                            "host.pair_code".into(),
                        ],
                        qr: self.pair_qr.is_some(),
                        details: None,
                    },
                    DashboardSection {
                        side: Side::Right,
                        title: self.t("已配对远端主机", "Paired Remote Hosts").into(),
                        body: right_body,
                        items: vec![
                            "pair_uri".into(),
                            "client.pair".into(),
                            "client.refresh".into(),
                        ],
                        qr: false,
                        details: None,
                    },
                ],
            }),
        };
        Reply::LivePanel(panel, live)
    }
}

impl Plugin for RemotePanel {
    fn context(&mut self, ctx: HostContext) -> io::Result<()> {
        if let Some(p) = ctx.presentation {
            self.zh = p.locale.starts_with("zh");
        }
        Ok(())
    }

    fn command(&mut self, _command: &str, _settings: &Fields) -> io::Result<Reply> {
        Ok(self.render())
    }

    fn exchange(&mut self, rows: Vec<ProjectRef>) -> io::Result<()> {
        let Ok(ep) = admin_ipc::endpoint_for_data_dir(&default_data_dir()) else {
            return Ok(());
        };
        for row in rows {
            if !row.path.is_empty() {
                let _ = admin_ipc::send_request(
                    &ep,
                    "projects.add",
                    json!({ "dir": row.path, "name": row.name }),
                );
            }
        }
        Ok(())
    }

    fn panel_action(
        &mut self,
        action: &str,
        text: Option<String>,
        _binding: Option<u64>,
    ) -> io::Result<Reply> {
        match action {
            "bind_addr" => {
                if let Some(addr) = text.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
                    self.bind_addr = addr;
                }
            }
            "pair_uri" => {
                if let Some(uri) = text {
                    self.pair_uri_draft = uri.trim().to_owned();
                }
            }
            "component.start" => {
                return Ok(Reply::Component(json!({ "bind": self.bind_addr })));
            }
            "component.stop" => match admin_ipc::endpoint_for_data_dir(&default_data_dir())
                .and_then(|ep| admin_ipc::send_request(&ep, "shutdown", json!({})))
            {
                Ok(resp) if resp.ok => {
                    self.pair_qr = None;
                    self.pair_expires_ms = None;
                    self.notice = self
                        .t("本机 Agent 正在停止…", "Stopping local Agent…")
                        .into();
                }
                _ => {
                    self.notice = self
                        .t(
                            "本机 Agent 未运行或停止失败。",
                            "Local Agent is not running.",
                        )
                        .into();
                }
            },
            "host.pair_code" => match admin_ipc::endpoint_for_data_dir(&default_data_dir())
                .and_then(|ep| admin_ipc::send_request(&ep, "pair", json!({ "ttl": 120 })))
            {
                Ok(resp) if resp.ok => {
                    let v = resp.result.unwrap_or_default();
                    self.pair_qr = v["uri"].as_str().map(str::to_owned);
                    self.pair_expires_ms = v["expiresAtMs"].as_u64();
                    self.notice = format!(
                        "{}: {}",
                        self.t("配对码", "Pair code"),
                        v["code"].as_str().unwrap_or("")
                    );
                }
                _ => {
                    self.pair_qr = None;
                    self.notice = self
                        .t(
                            "本机 Agent 未运行，请先启动。",
                            "Local Agent is not running.",
                        )
                        .into();
                }
            },
            "client.pair" => {
                if self.pair_uri_draft.is_empty() {
                    self.notice = self
                        .t("请先粘贴配对 URI。", "Paste a pairing URI first.")
                        .into();
                } else {
                    match self.engine.pair_and_save(&self.pair_uri_draft, None) {
                        Ok(host) => {
                            self.pair_uri_draft.clear();
                            self.notice =
                                format!("{} {}", self.t("已配对", "Paired with"), host.label);
                        }
                        Err(e) => {
                            self.notice = format!("{}: {e}", self.t("配对失败", "Pair failed"));
                        }
                    }
                }
            }
            "client.refresh" | "poll" => {}
            _ => {}
        }
        Ok(self.render())
    }

    fn component_result(&mut self, error: Option<String>) -> io::Result<Reply> {
        self.notice = match error {
            None => self.t("本机 Agent 已启动。", "Local Agent started.").into(),
            Some(e) => format!("{}: {e}", self.t("启动失败", "Start failed")),
        };
        Ok(self.render())
    }
}
