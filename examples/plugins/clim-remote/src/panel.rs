//! Remote-desktop-style dual-card control panel for `clim-remote`.
//!
//! Left card ("本桌面 / This Desktop"): auto-started LAN endpoint (`IP:Port`) with
//! one-click copy, interface IP dropdown switcher, port editor, temp/fixed password
//! controls, QR pairing option, and native multi-project sharing (`workspace.all`).
//! Right card ("远程桌面 / Remote Connect"): `IP[:Port]` (or pairing URI), password,
//! read-only ("仅观看") toggle, primary Connect button, and paired hosts list.
use crate::{
    agent::{devices::PasswordMode, embedded::EmbeddedAgent},
    client::ClientEngine,
    net_if::{self, LocalAddr},
};
use clim_plugin_sdk::{
    Choice, Control, Dashboard, DashboardDetails, DashboardRow, DashboardSection, Fields,
    HostContext, Live, Panel, PanelAction, Plugin, ProjectRef, Reply, Side,
};
use std::{io, net::IpAddr};

pub struct RemotePanel {
    engine: ClientEngine,
    embedded: EmbeddedAgent,
    zh: bool,
    addrs: Vec<LocalAddr>,
    show_password: bool,
    show_qr: bool,
    pair_qr: Option<String>,
    pair_expires_ms: Option<u64>,
    remote_addr_draft: String,
    remote_password_draft: String,
    remote_read_only: bool,
    notice: String,
}

impl RemotePanel {
    pub fn new(engine: ClientEngine, embedded: EmbeddedAgent) -> Self {
        let addrs = net_if::enumerate_local_ips(true);
        Self {
            engine,
            embedded,
            zh: true,
            addrs,
            show_password: true,
            show_qr: false,
            pair_qr: None,
            pair_expires_ms: None,
            remote_addr_draft: String::new(),
            remote_password_draft: String::new(),
            remote_read_only: false,
            notice: String::new(),
        }
    }

    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.zh { zh } else { en }
    }

    fn refresh_addrs(&mut self) {
        self.addrs = net_if::enumerate_local_ips(self.zh);
    }

    fn current_ip_key(&self, bind_ip: IpAddr) -> String {
        self.addrs
            .iter()
            .find(|a| a.ip == bind_ip)
            .map(|a| a.choice_key.clone())
            .or_else(|| self.addrs.first().map(|a| a.choice_key.clone()))
            .unwrap_or_else(|| "ip_0".into())
    }

    fn render(&self) -> Reply {
        let st = self.embedded.status();
        let state_txt = if st.running {
            self.t("本机在线", "Online")
        } else {
            self.t("已暂停", "Paused")
        };
        let header_body = if !self.notice.is_empty() {
            self.notice.clone()
        } else if let Some(err) = &st.last_error {
            format!("{state_txt} · {err}")
        } else {
            format!(
                "{state_txt} · {} · {} {} · {} {}",
                st.endpoint,
                st.project_count,
                self.t("个共享项目", "shared projects"),
                st.device_count,
                self.t("台已配对", "paired")
            )
        };

        let actions = vec![
            PanelAction {
                id: "host.toggle_pw".into(),
                label: if self.show_password {
                    self.t("隐藏密码", "Hide").into()
                } else {
                    self.t("显示密码", "Show").into()
                },
                confirm: false,
                paste: false,
                icon: Some(if self.show_password { "eye-off" } else { "eye" }.into()),
            },
            PanelAction {
                id: "host.refresh_pw".into(),
                label: self.t("刷新密码", "Refresh").into(),
                confirm: false,
                paste: false,
                icon: Some("refresh".into()),
            },
            PanelAction {
                id: "workspace.all".into(),
                label: self.t("选择共享项目", "Share Projects").into(),
                confirm: true,
                paste: false,
                icon: None,
            },
            PanelAction {
                id: if st.running {
                    "host.stop".into()
                } else {
                    "host.start".into()
                },
                label: if st.running {
                    self.t("暂停本机监听", "Pause listener").into()
                } else {
                    self.t("启动本机监听", "Start listener").into()
                },
                confirm: false,
                paste: false,
                icon: None,
            },
            PanelAction {
                id: "host.qr".into(),
                label: if self.show_qr {
                    self.t("隐藏二维码", "Hide QR").into()
                } else {
                    self.t("显示配对二维码", "Show Pairing QR").into()
                },
                confirm: false,
                paste: false,
                icon: None,
            },
            PanelAction {
                id: "host.refresh_if".into(),
                label: self.t("刷新本机网卡", "Refresh Interfaces").into(),
                confirm: false,
                paste: false,
                icon: None,
            },
            PanelAction {
                id: "client.connect".into(),
                label: self.t("连接", "Connect").into(),
                confirm: false,
                paste: false,
                icon: None,
            },
            PanelAction {
                id: "client.refresh".into(),
                label: self.t("刷新状态", "Refresh").into(),
                confirm: false,
                paste: false,
                icon: None,
            },
        ];

        let endpoint_display = match st.bind_ip {
            IpAddr::V4(v4) => format!("{v4} : {}", st.port),
            IpAddr::V6(_) => st.endpoint.clone(),
        };
        let pw_display = if self.show_password {
            if st.password.is_empty() {
                "—".into()
            } else {
                st.password.clone()
            }
        } else {
            "••••••••".into()
        };
        let left_rows = vec![
            DashboardRow {
                label: self.t("本机 IP / 端口", "Local IP / Port").into(),
                value: endpoint_display,
                action: None,
                copy: true,
                copy_value: Some(st.endpoint.clone()),
                inline: vec!["host.ip".into(), "host.port".into()],
            },
            DashboardRow {
                label: String::new(),
                value: pw_display,
                action: None,
                copy: !st.password.is_empty(),
                copy_value: (!st.password.is_empty()).then(|| st.password.clone()),
                inline: vec![
                    "host.pw_mode".into(),
                    "host.toggle_pw".into(),
                    "host.refresh_pw".into(),
                    "host.fixed_pw".into(),
                ],
            },
            DashboardRow {
                label: self.t("共享项目", "Shared Projects").into(),
                value: if st.project_count == 0 {
                    self.t("暂未共享", "None yet").into()
                } else {
                    format!("{} {}", st.project_count, self.t("个已授权", "authorized"))
                },
                action: None,
                copy: false,
                copy_value: None,
                inline: vec!["workspace.all".into()],
            },
        ];

        let ip_options: Vec<Choice> = if self.addrs.is_empty() {
            vec![Choice {
                value: "ip_0".into(),
                label: "127.0.0.1".into(),
                detail: Some(self.t("本机回环", "Loopback").into()),
            }]
        } else {
            self.addrs
                .iter()
                .take(24)
                .map(|a| Choice {
                    value: a.choice_key.clone(),
                    label: a.label.clone(),
                    detail: Some(a.detail.clone()),
                })
                .collect()
        };
        let selected_ip = self.current_ip_key(st.bind_ip);
        let selected_pw_mode = match st.password_mode {
            PasswordMode::Temp => "temp",
            PasswordMode::Fixed => "fixed",
        };

        let controls = vec![
            Control::Choice {
                id: "host.ip".into(),
                label: self.t("切换 IP", "Switch IP").into(),
                selected: selected_ip,
                options: ip_options,
            },
            Control::Input {
                id: "host.port".into(),
                label: self.t("修改端口", "Change Port").into(),
                placeholder: format!("{}", st.port),
                value: format!("{}", st.port),
                note: String::new(),
                icon: None,
                beside: None,
                masked: false,
            },
            Control::Choice {
                id: "host.pw_mode".into(),
                label: String::new(),
                selected: selected_pw_mode.into(),
                options: vec![
                    Choice {
                        value: "temp".into(),
                        label: self.t("临时密码", "Temporary").into(),
                        detail: Some(self.t("每次启动随机生成", "Random per launch").into()),
                    },
                    Choice {
                        value: "fixed".into(),
                        label: self.t("固定密码", "Fixed").into(),
                        detail: Some(self.t("自定义长期密码", "Custom persistent").into()),
                    },
                ],
            },
            Control::Input {
                id: "host.fixed_pw".into(),
                label: self.t("设置固定密码", "Set Fixed Password").into(),
                placeholder: self.t("4–64 位字符", "4–64 characters").into(),
                value: if st.password_mode == PasswordMode::Fixed {
                    st.password.clone()
                } else {
                    String::new()
                },
                note: String::new(),
                icon: Some("edit".into()),
                beside: None,
                masked: false,
            },
            Control::Input {
                id: "remote.addr".into(),
                label: self.t("远端 IP 或域名", "Remote IP or Host").into(),
                placeholder: format!("192.168.1.20:{}", crate::agent::embedded::DEFAULT_PORT),
                value: clamp_body(self.remote_addr_draft.clone(), 240),
                note: self
                    .t(
                        "不填端口时，默认使用 7420",
                        "Defaults to port 7420 if omitted",
                    )
                    .into(),
                icon: None,
                beside: Some("remote.readonly".into()),
                masked: false,
            },
            Control::Input {
                id: "remote.password".into(),
                label: self.t("连接密码", "Password").into(),
                placeholder: self
                    .t("8 位密码（已配对可留空）", "Password (blank if paired)")
                    .into(),
                value: clamp_body(self.remote_password_draft.clone(), 120),
                note: String::new(),
                icon: None,
                beside: None,
                masked: true,
            },
            Control::Toggle {
                id: "remote.readonly".into(),
                label: self.t("仅观看", "View Only").into(),
                on: self.remote_read_only,
            },
        ];

        let left_menu = vec![
            if st.running {
                "host.stop".into()
            } else {
                "host.start".into()
            },
            "host.qr".into(),
            "host.refresh_if".into(),
        ];
        let mut left_items = vec![
            "host.ip".into(),
            "host.port".into(),
            "host.pw_mode".into(),
            "host.fixed_pw".into(),
            "host.toggle_pw".into(),
            "host.refresh_pw".into(),
            "workspace.all".into(),
        ];
        left_items.extend(left_menu.clone());

        let hosts = self.engine.saved_hosts_detailed();
        let right_rows: Vec<DashboardRow> = hosts
            .iter()
            .take(8)
            .map(|(h, ro)| {
                let state = match h.state {
                    clim_plugin_sdk::bridge::workspace::RemoteHostState::Online => {
                        self.t("在线", "Online")
                    }
                    clim_plugin_sdk::bridge::workspace::RemoteHostState::Connecting => {
                        self.t("连接中", "Connecting")
                    }
                    clim_plugin_sdk::bridge::workspace::RemoteHostState::AuthRevoked => {
                        self.t("已撤权", "Revoked")
                    }
                    clim_plugin_sdk::bridge::workspace::RemoteHostState::Incompatible => {
                        self.t("不兼容", "Mismatch")
                    }
                    clim_plugin_sdk::bridge::workspace::RemoteHostState::Offline => {
                        self.t("离线", "Offline")
                    }
                };
                let mode = if *ro {
                    format!(" · {}", self.t("仅观看", "RO"))
                } else {
                    String::new()
                };
                DashboardRow {
                    label: h.label.clone(),
                    value: format!("{} · {state}{mode}", h.endpoint_hint),
                    action: None,
                    copy: false,
                    copy_value: None,
                    inline: Vec::new(),
                }
            })
            .collect();
        let right_body = self
            .t(
                "输入 IP 或域名，可指定端口",
                "Enter IP or host, optional port",
            )
            .to_owned();

        let right_menu = vec!["client.refresh".into()];
        let right_items = vec![
            "remote.addr".into(),
            "remote.password".into(),
            "remote.readonly".into(),
            "client.connect".into(),
            "client.refresh".into(),
        ];

        let qr_payload = self.show_qr.then(|| self.pair_qr.clone()).flatten();
        let panel = Panel {
            title: self.t("局域网远程 · LAN Remote", "LAN Remote").into(),
            body: clamp_body(header_body, 580),
            qr: qr_payload.clone(),
            actions,
        };

        let mut sections = vec![
            DashboardSection {
                side: Side::Left,
                title: self.t("本桌面", "This Desktop").into(),
                body: self
                    .t(
                        "将 IP 和密码分享给连接方",
                        "Share IP and password with the connecting peer",
                    )
                    .into(),
                items: left_items,
                qr: qr_payload.is_some(),
                details: Some(DashboardDetails {
                    rows: left_rows,
                    menu: left_menu,
                    primary: None,
                    project: false,
                }),
            },
            DashboardSection {
                side: Side::Right,
                title: self.t("远程桌面", "Remote Connect").into(),
                body: right_body,
                items: right_items,
                qr: false,
                details: Some(DashboardDetails {
                    rows: Vec::new(),
                    menu: right_menu,
                    primary: Some("client.connect".into()),
                    project: false,
                }),
            },
        ];
        if !right_rows.is_empty() {
            sections.push(DashboardSection {
                side: Side::Right,
                title: self.t("已配对主机", "Paired Hosts").into(),
                body: String::new(),
                items: Vec::new(),
                qr: false,
                details: Some(DashboardDetails {
                    rows: right_rows,
                    menu: Vec::new(),
                    primary: None,
                    project: false,
                }),
            });
        }

        let live = Live {
            bound_projects: Vec::new(),
            busy: false,
            poll: Some("poll".into()),
            expires_at: self.show_qr.then_some(self.pair_expires_ms).flatten(),
            controls,
            dashboard: Some(Dashboard { sections }),
        };
        Reply::LivePanel(panel, live)
    }
}

fn clamp_body(s: String, max: usize) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() <= max {
        return clean;
    }
    let mut out = String::new();
    for ch in clean.chars() {
        if out.len() + ch.len_utf8() > max {
            break;
        }
        out.push(ch);
    }
    out
}

impl Plugin for RemotePanel {
    fn context(&mut self, ctx: HostContext) -> io::Result<()> {
        if let Some(p) = ctx.presentation {
            self.zh = p.locale.starts_with("zh");
            self.refresh_addrs();
        }
        Ok(())
    }

    fn command(&mut self, _command: &str, _settings: &Fields) -> io::Result<Reply> {
        self.refresh_addrs();
        self.notice.clear();
        Ok(self.render())
    }

    fn exchange(&mut self, rows: Vec<ProjectRef>) -> io::Result<()> {
        let pairs: Vec<(String, String)> = rows
            .into_iter()
            .filter(|r| !r.path.is_empty())
            .map(|r| (r.path, r.name))
            .collect();
        let added = self.embedded.add_projects(&pairs);
        self.notice = format!(
            "{} {added} {}",
            self.t("已共享", "Shared"),
            self.t("个项目", "project(s)")
        );
        Ok(())
    }

    fn panel_action(
        &mut self,
        action: &str,
        text: Option<String>,
        _binding: Option<u64>,
    ) -> io::Result<Reply> {
        match action {
            "host.ip" => {
                if let Some(key) = text
                    && let Some(addr) = self.addrs.iter().find(|a| a.choice_key == key).cloned()
                {
                    let port = self.embedded.status().port;
                    match self.embedded.rebind(addr.ip, port) {
                        Ok(ep) => {
                            self.notice =
                                format!("{}: {ep}", self.t("已切换监听地址", "Switched to"));
                        }
                        Err(e) => {
                            self.notice = format!("{}: {e}", self.t("切换失败", "Switch failed"));
                        }
                    }
                }
            }
            "host.port" => {
                if let Some(raw) = text {
                    match raw.trim().parse::<u16>().ok().filter(|&p| p > 0) {
                        Some(port) => {
                            let ip = self.embedded.status().bind_ip;
                            match self.embedded.rebind(ip, port) {
                                Ok(ep) => {
                                    self.notice =
                                        format!("{}: {ep}", self.t("已修改端口", "Updated port"));
                                }
                                Err(e) => {
                                    self.notice = format!(
                                        "{}: {e}",
                                        self.t("修改端口失败", "Port update failed")
                                    );
                                }
                            }
                        }
                        None => {
                            self.notice = self
                                .t("端口必须是 1–65535 的整数", "Port must be 1–65535")
                                .into();
                        }
                    }
                }
            }
            "host.pw_mode" => {
                if let Some(mode) = text {
                    let next = if mode == "fixed" {
                        PasswordMode::Fixed
                    } else {
                        PasswordMode::Temp
                    };
                    self.embedded.set_password_mode(next);
                    self.notice = match next {
                        PasswordMode::Temp => self
                            .t("已切换为临时随机密码", "Switched to temporary password")
                            .into(),
                        PasswordMode::Fixed => self
                            .t(
                                "已切换为固定密码（可下方自定义）",
                                "Switched to fixed password",
                            )
                            .into(),
                    };
                }
            }
            "host.fixed_pw" => {
                if let Some(pw) = text {
                    match self.embedded.set_fixed_password(&pw) {
                        Ok(_) => {
                            self.notice = self.t("已更新固定密码", "Fixed password updated").into();
                        }
                        Err(e) => {
                            self.notice =
                                format!("{}: {e}", self.t("密码无效", "Invalid password"));
                        }
                    }
                }
            }
            "host.toggle_pw" => {
                self.show_password = !self.show_password;
            }
            "host.copy_pw" => {
                let pw = self.embedded.status().password;
                if !pw.is_empty() && pw.len() <= 120 {
                    return Ok(Reply::Copy(pw));
                }
            }
            "host.refresh_pw" => {
                self.embedded.refresh_password();
                self.notice = self
                    .t("已生成新的临时密码", "Generated new temporary password")
                    .into();
            }
            "host.start" => match self.embedded.start_listener() {
                Ok(ep) => {
                    self.notice = format!("{}: {ep}", self.t("本机已开始监听", "Listening on"));
                }
                Err(e) => {
                    self.notice = format!("{}: {e}", self.t("启动失败", "Start failed"));
                }
            },
            "host.stop" => {
                self.embedded.stop_listener();
                self.show_qr = false;
                self.pair_qr = None;
                self.pair_expires_ms = None;
                self.notice = self.t("已暂停本机监听", "Listener paused").into();
            }
            "host.qr" => {
                self.show_qr = !self.show_qr;
                if self.show_qr {
                    match self.embedded.pair_uri() {
                        Ok((uri, code, exp)) => {
                            self.pair_qr = Some(uri);
                            self.pair_expires_ms = Some(exp);
                            self.notice = format!(
                                "{}: {code}",
                                self.t("一次性配对码（120s 有效）", "One-time code (120s)")
                            );
                        }
                        Err(e) => {
                            self.show_qr = false;
                            self.notice = format!("{}: {e}", self.t("生成配对码失败", "QR failed"));
                        }
                    }
                } else {
                    self.pair_qr = None;
                    self.pair_expires_ms = None;
                }
            }
            "host.refresh_if" => {
                self.refresh_addrs();
                self.notice = self
                    .t("已刷新本机网卡列表", "Network interfaces refreshed")
                    .into();
            }
            "remote.addr" => {
                if let Some(addr) = text {
                    self.remote_addr_draft = addr.trim().to_owned();
                }
            }
            "remote.password" => {
                if let Some(pw) = text {
                    self.remote_password_draft = pw.trim().to_owned();
                }
            }
            "remote.readonly" => {
                self.remote_read_only = !self.remote_read_only;
            }
            "client.connect" => {
                if self.remote_addr_draft.is_empty()
                    && !self.remote_password_draft.starts_with("clim-remote://")
                {
                    self.notice = self
                        .t("请先填写远端 IP 或域名", "Enter remote IP or host first")
                        .into();
                } else {
                    let pw_opt = (!self.remote_password_draft.is_empty())
                        .then_some(self.remote_password_draft.as_str());
                    match self.engine.connect_by_addr(
                        &self.remote_addr_draft,
                        pw_opt,
                        self.remote_read_only,
                    ) {
                        Ok(host) => {
                            self.remote_password_draft.clear();
                            self.notice = format!(
                                "{} {} ({})",
                                self.t("正在连接", "Connecting to"),
                                host.label,
                                host.addr
                            );
                        }
                        Err(e) => {
                            self.notice =
                                format!("{}: {e}", self.t("连接失败", "Connection failed"));
                        }
                    }
                }
            }
            "client.refresh" | "poll" => {}
            _ => {}
        }
        Ok(self.render())
    }
}
