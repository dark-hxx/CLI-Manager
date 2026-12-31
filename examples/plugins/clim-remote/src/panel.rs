//! Remote-desktop-style dual-card control panel for `clim-remote`.
//!
//! Top row:
//! - Left card ("本桌面 / This Desktop"): auto-started LAN endpoint (`IP:Port`) with
//!   one-click copy, inline interface IP dropdown switcher, inline port editor,
//!   temp/fixed password controls, incoming access permission toggle, and native
//!   multi-project sharing (`workspace.all`).
//! - Right card ("远程桌面 / Remote Connect"): `IP[:Port]` (or pairing URI), password,
//!   read-only ("仅观看") toggle, and full-width Connect button.
//!
//! Bottom row:
//! - Left card ("被控记录 / Incoming Control"): one record per device that has
//!   connected here: status dot, name and rename, view-only switch, revoke in the
//!   row menu, then source IP and connected / last-seen time.
//! - Right card ("主控记录 / Outgoing Control"): one record per saved host: status
//!   dot, name and rename, connect / cancel / disconnect button, view-only switch, remove in
//!   the row menu, then address, state in words and the failure reason if any.
use crate::{
    agent::{devices::PasswordMode, embedded::EmbeddedAgent},
    client::ClientEngine,
    net_if::{self, LocalAddr},
};
use clim_plugin_sdk::{
    Choice, Control, Dashboard, DashboardDetails, DashboardRow, DashboardSection, Fields,
    HostContext, Live, Panel, PanelAction, Plugin, ProjectRef, Reply, RowStatus, Side,
    bridge::workspace::{RemoteHost, RemoteHostState},
};
use std::{io, net::IpAddr};

/// 每张卡最多列出的记录数。宿主限制单帧 64 KiB、按钮和控件合计 200 个。
const MAX_RECORD_ROWS: usize = 20;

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
    rendered_device_ids: Vec<String>,
    rendered_host_ids: Vec<String>,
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
            rendered_device_ids: Vec::new(),
            rendered_host_ids: Vec::new(),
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

    /// 距今多久；不足一分钟返回 `None`，由调用方写成“刚刚”。
    fn elapsed(&self, ts_ms: i64) -> Option<String> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(ts_ms, |d| d.as_millis() as i64);
        let mins = (now_ms - ts_ms).max(0) / 60_000;
        let (n, zh, en) = match mins {
            0 => return None,
            1..60 => (mins, "分钟", "m"),
            60..1440 => (mins / 60, "小时", "h"),
            _ => (mins / 1440, "天", "d"),
        };
        Some(if self.zh {
            format!("{n} {zh}")
        } else {
            format!("{n}{en}")
        })
    }

    fn connected_for(&self, ts_ms: i64) -> String {
        match self.elapsed(ts_ms) {
            Some(d) => format!("{} {d}", self.t("已连接", "Connected")),
            None => self.t("刚刚连接", "Just connected").into(),
        }
    }

    /// `zh` / `en` 说明这个时间点发生了什么，例如“在线”“连接过”。
    fn offline_since(&self, ts_ms: i64, zh: &str, en: &str) -> String {
        let offline = self.t("离线", "Offline");
        match self.elapsed(ts_ms) {
            _ if ts_ms <= 0 => offline.into(),
            Some(d) if self.zh => format!("{offline} · {d}前{zh}"),
            Some(d) => format!("{offline} · {en} {d} ago"),
            None if self.zh => format!("{offline} · 刚刚{zh}"),
            None => format!("{offline} · {en} just now"),
        }
    }

    /// 名字旁的铅笔。提示里写出电脑名，好知道清空后会变回什么。
    fn rename_control(&self, id: &str, name: &str, computer: &str) -> Control {
        let computer = self.record_name(computer);
        Control::Input {
            id: id.into(),
            label: self.t("修改名称", "Rename").into(),
            placeholder: clamp_body(
                if self.zh {
                    format!("留空恢复 {computer}")
                } else {
                    format!("Blank restores {computer}")
                },
                120,
            ),
            value: self.record_name(name),
            note: String::new(),
            icon: Some("edit".into()),
            beside: None,
            masked: false,
        }
    }

    fn renamed(&mut self, result: anyhow::Result<bool>) {
        self.notice = match result {
            Ok(true) => self.t("名称已更新", "Name updated").into(),
            Ok(false) => self.t("记录已不存在", "Record no longer exists").into(),
            Err(e) => format!("{}: {e}", self.t("修改名称失败", "Rename failed")),
        };
    }

    /// 记录卡的副标题：说明这张卡记的是什么，放不下时注明总数。
    fn record_note(&self, total: usize, some: &str, none: &str) -> String {
        match total {
            0 => none.into(),
            n if n > MAX_RECORD_ROWS => format!(
                "{some} · {}",
                if self.zh {
                    format!("共 {n} 台，显示 {MAX_RECORD_ROWS} 台")
                } else {
                    format!("showing {MAX_RECORD_ROWS} of {n}")
                }
            ),
            _ => some.into(),
        }
    }

    fn record_name(&self, name: &str) -> String {
        match clamp_body(name.to_owned(), 100).trim() {
            "" => self.t("未命名设备", "Unnamed device").into(),
            name => name.to_owned(),
        }
    }

    /// 主控记录的圆点状态与状态文字。
    fn host_state(&self, h: &RemoteHost, last_connected_ms: i64) -> (RowStatus, String) {
        let with_reason = |text: &str| match h.error.as_deref().map(str::trim) {
            Some(e) if !e.is_empty() => format!("{text} · {e}"),
            _ => text.to_owned(),
        };
        match h.state {
            RemoteHostState::Online => (RowStatus::Online, self.connected_for(last_connected_ms)),
            RemoteHostState::Connecting => {
                (RowStatus::Busy, self.t("正在连接…", "Connecting…").into())
            }
            RemoteHostState::AuthRevoked => (
                RowStatus::Error,
                self.t(
                    "授权已撤销，需重新输入密码连接",
                    "Access revoked, connect again with the password",
                )
                .into(),
            ),
            RemoteHostState::Incompatible => (
                RowStatus::Error,
                with_reason(self.t("插件版本不兼容", "Incompatible plugin version")),
            ),
            RemoteHostState::Offline if wants_connection(h) => (
                RowStatus::Busy,
                with_reason(self.t("连接失败，正在重试", "Failed, retrying")),
            ),
            RemoteHostState::Offline => (
                RowStatus::Offline,
                self.offline_since(last_connected_ms, "连接过", "last connected"),
            ),
        }
    }

    fn render(&mut self) -> Reply {
        let st = self.embedded.status();
        let incoming_ro = self.embedded.incoming_read_only();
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

        let mut actions = vec![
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
                danger: false,
            },
            PanelAction {
                id: "host.refresh_pw".into(),
                label: self.t("刷新密码", "Refresh").into(),
                confirm: false,
                paste: false,
                icon: Some("refresh".into()),
                danger: false,
            },
            PanelAction {
                id: "workspace.all".into(),
                label: self.t("选择共享项目", "Share Projects").into(),
                confirm: true,
                paste: false,
                icon: None,
                danger: false,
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
                danger: false,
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
                danger: false,
            },
            PanelAction {
                id: "host.refresh_if".into(),
                label: self.t("刷新本机网卡", "Refresh Interfaces").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: false,
            },
            PanelAction {
                id: "client.connect".into(),
                label: self.t("连接", "Connect").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: false,
            },
            PanelAction {
                id: "client.refresh".into(),
                label: self.t("刷新状态", "Refresh").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: false,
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
        let perm_value = if incoming_ro {
            self.t("仅允许观看", "View only")
        } else {
            self.t("允许控制", "Control allowed")
        };
        let left_rows = vec![
            DashboardRow {
                label: self.t("本机 IP / 端口", "Local IP / Port").into(),
                value: endpoint_display,
                action: None,
                copy: true,
                copy_value: Some(st.endpoint.clone()),
                inline: vec!["host.ip".into(), "host.port".into()],
                status: None,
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
                status: None,
            },
            DashboardRow {
                label: self.t("接入权限", "Access Policy").into(),
                value: perm_value.into(),
                action: None,
                copy: false,
                copy_value: None,
                inline: vec!["host.perm".into()],
                status: None,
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
                status: None,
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
        let selected_perm = if incoming_ro { "ro" } else { "rw" };

        let mut controls = vec![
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
            Control::Choice {
                id: "host.perm".into(),
                label: self.t("切换", "Switch").into(),
                selected: selected_perm.into(),
                options: vec![
                    Choice {
                        value: "rw".into(),
                        label: self.t("允许控制", "Allow control").into(),
                        detail: Some(
                            self.t(
                                "已授权设备可输入与接管终端",
                                "Devices may control terminals",
                            )
                            .into(),
                        ),
                    },
                    Choice {
                        value: "ro".into(),
                        label: self.t("仅允许观看", "View only").into(),
                        detail: Some(
                            self.t("强制所有连入设备为只读", "Force all incoming read-only")
                                .into(),
                        ),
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

        let mut left_menu = vec![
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
            "host.perm".into(),
            "host.fixed_pw".into(),
            "host.toggle_pw".into(),
            "host.refresh_pw".into(),
            "workspace.all".into(),
        ];
        if st.project_count > 0 {
            actions.push(PanelAction {
                id: "host.clear_projects".into(),
                label: self.t("清空共享项目", "Clear shared projects").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: true,
            });
            left_menu.push("host.clear_projects".into());
        }
        left_items.extend(left_menu.clone());

        let view_only = self.t("仅观看", "View only").to_owned();

        // Bottom-left card: 被控记录 / Incoming control devices + live permissions.
        let devices = self.embedded.controlled_devices();
        let dev_body = self.record_note(
            devices.len(),
            self.t("连接过本机的设备", "Devices that connected to this machine"),
            self.t("还没有设备连接过本机", "No device has connected here yet"),
        );
        self.rendered_device_ids = devices
            .iter()
            .take(MAX_RECORD_ROWS)
            .map(|d| d.id.clone())
            .collect();
        let mut dev_rows = Vec::new();
        let mut dev_items = Vec::new();
        for (i, d) in devices.iter().take(MAX_RECORD_ROWS).enumerate() {
            let mut value: Vec<String> = d.ip.iter().cloned().collect();
            value.push(if d.online {
                self.connected_for(d.last_seen_ms)
            } else {
                self.offline_since(d.last_seen_ms, "在线", "last seen")
            });
            if incoming_ro && !d.read_only {
                // 开关只管这台设备；全局仅观看时它关着也不能控制，要说清楚。
                value.push(self.t("全局仅观看", "View only for all").into());
            }
            let name_id = format!("dev.name.{i}");
            controls.push(self.rename_control(&name_id, &d.name, &d.device_name));
            let perm_id = format!("dev.perm.{i}");
            let revoke_id = format!("dev.revoke.{i}");
            controls.push(Control::Toggle {
                id: perm_id.clone(),
                label: view_only.clone(),
                on: d.read_only,
            });
            actions.push(PanelAction {
                id: revoke_id.clone(),
                label: self.t("撤销授权", "Revoke access").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: true,
            });
            dev_items.extend([name_id.clone(), perm_id.clone(), revoke_id.clone()]);
            dev_rows.push(DashboardRow {
                label: self.record_name(&d.name),
                value: clamp_body(value.join(" · "), 250),
                action: Some(revoke_id),
                inline: vec![name_id, perm_id],
                status: Some(if d.online {
                    RowStatus::Online
                } else {
                    RowStatus::Offline
                }),
                ..Default::default()
            });
        }

        // Bottom-right card: 主控记录 / Outgoing control hosts + live permissions.
        let hosts = self.engine.saved_hosts_detailed();
        let out_body = self.record_note(
            hosts.len(),
            self.t("本机连接过的主机", "Hosts this machine connected to"),
            self.t("还没有连接过其他主机", "No host connected from here yet"),
        );
        self.rendered_host_ids = hosts
            .iter()
            .take(MAX_RECORD_ROWS)
            .map(|(h, _, _)| h.host_id.clone())
            .collect();
        let mut out_rows = Vec::new();
        let mut out_items = Vec::new();
        for (i, (h, ro, ts)) in hosts.iter().take(MAX_RECORD_ROWS).enumerate() {
            let (status, state) = self.host_state(h, *ts);
            let name_id = format!("out.name.{i}");
            let computer = self.engine.host_computer_name(&h.host_id);
            controls.push(self.rename_control(
                &name_id,
                &h.label,
                computer.as_deref().unwrap_or_default(),
            ));
            let conn_id = format!("out.conn.{i}");
            let perm_id = format!("out.perm.{i}");
            let del_id = format!("out.del.{i}");
            actions.push(PanelAction {
                id: conn_id.clone(),
                label: if h.state == RemoteHostState::Online {
                    self.t("断开", "Disconnect").into()
                } else if wants_connection(h) {
                    self.t("取消", "Cancel").into()
                } else {
                    self.t("连接", "Connect").into()
                },
                confirm: false,
                paste: false,
                icon: None,
                danger: false,
            });
            controls.push(Control::Toggle {
                id: perm_id.clone(),
                label: view_only.clone(),
                on: *ro,
            });
            actions.push(PanelAction {
                id: del_id.clone(),
                label: self.t("移除记录", "Remove record").into(),
                confirm: false,
                paste: false,
                icon: None,
                danger: true,
            });
            out_items.extend([
                name_id.clone(),
                conn_id.clone(),
                perm_id.clone(),
                del_id.clone(),
            ]);
            out_rows.push(DashboardRow {
                label: self.record_name(&h.label),
                value: clamp_body(format!("{} · {state}", h.endpoint_hint), 250),
                action: Some(del_id),
                inline: vec![name_id, conn_id, perm_id],
                status: Some(status),
                ..Default::default()
            });
        }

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

        let sections = vec![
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
            DashboardSection {
                side: Side::Left,
                title: self.t("被控记录", "Incoming Control").into(),
                body: dev_body,
                items: dev_items,
                qr: false,
                details: (!dev_rows.is_empty()).then_some(DashboardDetails {
                    rows: dev_rows,
                    menu: Vec::new(),
                    primary: None,
                    project: false,
                }),
            },
            DashboardSection {
                side: Side::Right,
                title: self.t("主控记录", "Outgoing Control").into(),
                body: out_body,
                items: out_items,
                qr: false,
                details: (!out_rows.is_empty()).then_some(DashboardDetails {
                    rows: out_rows,
                    menu: Vec::new(),
                    primary: None,
                    project: false,
                }),
            },
        ];

        let live = Live {
            bound_projects: self.embedded.bound_project_ids(),
            busy: false,
            poll: Some("poll".into()),
            expires_at: self.show_qr.then_some(self.pair_expires_ms).flatten(),
            controls,
            dashboard: Some(Dashboard {
                sections,
                aligned: true,
            }),
        };
        Reply::LivePanel(panel, live)
    }
}

/// 正在连着、正在连，或失败后还在自动重试。
fn wants_connection(h: &RemoteHost) -> bool {
    match h.state {
        RemoteHostState::Online | RemoteHostState::Connecting => true,
        RemoteHostState::Offline => h.error.is_some(),
        RemoteHostState::AuthRevoked | RemoteHostState::Incompatible => false,
    }
}

/// 宿主会拒绝含控制字符或双向控制符的文字，而且一处不合格整个面板都打不开；
/// 设备名和错误原因来自对端，先在这里清掉。
fn clamp_body(s: String, max: usize) -> String {
    let clean: String = s
        .chars()
        .filter(|c| {
            !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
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
        let filtered: Vec<ProjectRef> = rows.into_iter().filter(|r| !r.path.is_empty()).collect();
        let added = self.embedded.add_projects_with_meta(&filtered);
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
                                "已切换为固定密码（可右侧编辑）",
                                "Switched to fixed password",
                            )
                            .into(),
                    };
                }
            }
            "host.perm" => {
                if let Some(mode) = text {
                    let ro = mode == "ro";
                    self.embedded.set_incoming_read_only(ro);
                    self.notice = if ro {
                        self.t(
                            "接入权限已设为仅观看（现有连接将重连生效）",
                            "Incoming policy set to view-only",
                        )
                        .into()
                    } else {
                        self.t("接入权限已设为允许控制", "Incoming policy set to control")
                            .into()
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
            "host.refresh_pw" => {
                self.embedded.refresh_password();
                self.notice = self
                    .t("已生成新的临时密码", "Generated new temporary password")
                    .into();
            }
            "host.clear_projects" => match self.embedded.clear_projects() {
                Ok(n) => {
                    self.notice = format!(
                        "{} {n} {}",
                        self.t("已清空", "Cleared"),
                        self.t("个共享项目", "shared project(s)")
                    );
                }
                Err(e) => {
                    self.notice = format!("{}: {e}", self.t("清空失败", "Clear failed"));
                }
            },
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
                                host.display_name(),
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
            other => {
                if let Some(idx) = other
                    .strip_prefix("dev.name.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(name) = text
                        && let Some(id) = self.rendered_device_ids.get(idx).cloned()
                    {
                        let result = self.embedded.rename_device(&id, &name);
                        self.renamed(result);
                    }
                } else if let Some(idx) = other
                    .strip_prefix("out.name.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(name) = text
                        && let Some(id) = self.rendered_host_ids.get(idx).cloned()
                    {
                        let result = self.engine.rename_host(&id, &name);
                        self.renamed(result);
                    }
                } else if let Some(idx) = other
                    .strip_prefix("dev.perm.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(dev_id) = self.rendered_device_ids.get(idx).cloned() {
                        let cur_ro = self
                            .embedded
                            .controlled_devices()
                            .into_iter()
                            .find(|d| d.id == dev_id)
                            .is_some_and(|d| d.read_only);
                        match self.embedded.set_device_read_only(&dev_id, !cur_ro) {
                            Ok(true) => {
                                self.notice = if !cur_ro {
                                    self.t("已设为仅观看", "Device set to view-only").into()
                                } else {
                                    self.t("已允许该设备控制", "Device allowed to control")
                                        .into()
                                };
                            }
                            Ok(false) => {}
                            Err(e) => {
                                self.notice =
                                    format!("{}: {e}", self.t("修改权限失败", "Update failed"));
                            }
                        }
                    }
                } else if let Some(idx) = other
                    .strip_prefix("dev.revoke.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(dev_id) = self.rendered_device_ids.get(idx).cloned() {
                        match self.embedded.revoke_device(&dev_id) {
                            Ok(true) => {
                                self.notice = self.t("已撤销该设备权限", "Device revoked").into();
                            }
                            Ok(false) => {}
                            Err(e) => {
                                self.notice =
                                    format!("{}: {e}", self.t("撤权失败", "Revoke failed"));
                            }
                        }
                    }
                } else if let Some(idx) = other
                    .strip_prefix("out.conn.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(host_id) = self.rendered_host_ids.get(idx).cloned() {
                        let host = self
                            .engine
                            .saved_hosts()
                            .into_iter()
                            .find(|h| h.host_id == host_id && wants_connection(h));
                        if let Some(host) = host {
                            self.engine.disconnect_host(&host_id);
                            self.notice = if host.state == RemoteHostState::Online {
                                self.t("已断开连接", "Disconnected").into()
                            } else {
                                self.t("已取消连接", "Cancelled").into()
                            };
                        } else {
                            self.engine.connect_host(&host_id);
                            self.notice = self.t("正在重新连接…", "Reconnecting…").into();
                        }
                    }
                } else if let Some(idx) = other
                    .strip_prefix("out.perm.")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    if let Some(host_id) = self.rendered_host_ids.get(idx).cloned() {
                        let cur_ro = self
                            .engine
                            .saved_hosts_detailed()
                            .into_iter()
                            .find(|(h, _, _)| h.host_id == host_id)
                            .is_some_and(|(_, ro, _)| ro);
                        match self.engine.set_host_read_only(&host_id, !cur_ro) {
                            Ok(true) => {
                                self.notice = if !cur_ro {
                                    self.t("已设为仅观看模式", "Switched to view-only").into()
                                } else {
                                    self.t("已设为可控制模式", "Switched to interactive").into()
                                };
                            }
                            Ok(false) => {}
                            Err(e) => {
                                self.notice =
                                    format!("{}: {e}", self.t("切换失败", "Switch failed"));
                            }
                        }
                    }
                } else if let Some(idx) = other
                    .strip_prefix("out.del.")
                    .and_then(|s| s.parse::<usize>().ok())
                    && let Some(host_id) = self.rendered_host_ids.get(idx).cloned()
                {
                    match self.engine.remove_host(&host_id) {
                        Ok(()) => {
                            self.notice = self.t("已移除主控记录", "Removed host").into();
                        }
                        Err(e) => {
                            self.notice = format!("{}: {e}", self.t("移除失败", "Remove failed"));
                        }
                    }
                }
            }
        }
        Ok(self.render())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const HOUR: i64 = 3_600_000;

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }

    /// 本机监听在空闲的回环端口上，自己连自己就能同时得到两张卡的记录。
    fn panel() -> (RemotePanel, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (host, client) = (dir.path().join("host"), dir.path().join("client"));
        std::fs::create_dir_all(&host).unwrap();
        std::fs::create_dir_all(&client).unwrap();
        std::fs::write(
            host.join("agent_prefs.json"),
            format!(r#"{{"bindIp":"127.0.0.1","port":{port}}}"#),
        )
        .unwrap();
        let embedded = EmbeddedAgent::start_auto(&host).unwrap();
        assert_eq!(embedded.status().endpoint, format!("127.0.0.1:{port}"));
        let engine = ClientEngine::load(&client).unwrap();
        (RemotePanel::new(engine, embedded), dir)
    }

    struct Card {
        body: String,
        /// 名字、说明、圆点。
        rows: Vec<(String, String, RowStatus)>,
        /// 第一条记录里的按钮文字、“仅观看”开关、菜单项。
        button: Option<String>,
        view_only: Option<bool>,
        menu: Option<(String, bool)>,
    }

    fn card(reply: Reply, title: &str) -> Card {
        let Reply::LivePanel(panel, live) = reply else {
            panic!("expected a live panel");
        };
        let board = live.dashboard.unwrap();
        assert!(board.aligned);
        let section = board
            .sections
            .into_iter()
            .find(|s| s.title == title)
            .unwrap();
        let rows = section.details.map(|d| d.rows).unwrap_or_default();
        let action = |id: &String| panel.actions.iter().find(|a| a.id == *id);
        let first = rows.first();
        for id in rows.iter().flat_map(|r| r.inline.iter().chain(&r.action)) {
            assert!(section.items.contains(id), "{id} is not in the section");
        }
        let ids = || first.iter().flat_map(|r| &r.inline);
        Card {
            body: section.body,
            button: ids().find_map(action).map(|a| a.label.clone()),
            view_only: ids().find_map(|id| {
                live.controls.iter().find_map(|c| match c {
                    Control::Toggle { id: cid, label, on } if cid == id => {
                        assert_eq!(label, "仅观看");
                        Some(*on)
                    }
                    _ => None,
                })
            }),
            menu: first
                .and_then(|r| r.action.as_ref())
                .and_then(action)
                .map(|a| (a.label.clone(), a.danger)),
            rows: rows
                .into_iter()
                .map(|r| (r.label, r.value, r.status.unwrap()))
                .collect(),
        }
    }

    fn wait(p: &mut RemotePanel, title: &str, what: &str, ok: impl Fn(&Card) -> bool) -> Card {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let card = card(p.render(), title);
            if ok(&card) {
                return card;
            }
            assert!(Instant::now() < end, "timed out: {what}: {:?}", card.rows);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn is(status: RowStatus) -> impl Fn(&Card) -> bool {
        move |c| c.rows.first().is_some_and(|r| r.2 == status)
    }

    #[test]
    fn both_record_cards_follow_a_real_connection() {
        const IN: &str = "被控记录";
        const OUT: &str = "主控记录";
        let (mut p, _dir) = panel();
        assert_eq!(card(p.render(), IN).body, "还没有设备连接过本机");
        assert_eq!(card(p.render(), OUT).body, "还没有连接过其他主机");

        let st = p.embedded.status();
        p.engine
            .connect_by_addr(&st.endpoint, Some(&st.password), false)
            .unwrap();
        let me = crate::wire::device_name();
        let out = wait(&mut p, OUT, "host online", is(RowStatus::Online));
        assert_eq!(out.body, "本机连接过的主机");
        assert_eq!(out.rows[0].0, me);
        assert_eq!(out.rows[0].1, format!("{} · 刚刚连接", st.endpoint));
        assert_eq!(out.button.as_deref(), Some("断开"));
        assert_eq!(out.view_only, Some(false));
        assert_eq!(out.menu, Some(("移除记录".into(), true)));
        let inc = wait(&mut p, IN, "device online", is(RowStatus::Online));
        assert_eq!(inc.body, "连接过本机的设备");
        assert_eq!(inc.rows[0].0, me);
        assert_eq!(inc.rows[0].1, "127.0.0.1 · 刚刚连接");
        assert_eq!((inc.button, inc.view_only), (None, Some(false)));
        assert_eq!(inc.menu, Some(("撤销授权".into(), true)));

        // 改名立即生效；重连时对方会再报一次电脑名，不能冲掉它。
        p.panel_action("out.name.0", Some("机房 1 号".into()), None)
            .unwrap();
        p.panel_action("dev.name.0", Some("书房电脑".into()), None)
            .unwrap();
        assert_eq!(card(p.render(), OUT).rows[0].0, "机房 1 号");
        assert_eq!(p.engine.saved_hosts()[0].label, "机房 1 号");
        assert_eq!(card(p.render(), IN).rows[0].0, "书房电脑");

        // 开关显示的是这条记录自己的设置；被全局设置压住时写明原因。
        p.panel_action("out.perm.0", None, None).unwrap();
        assert_eq!(card(p.render(), OUT).view_only, Some(true));
        p.panel_action("host.perm", Some("ro".into()), None)
            .unwrap();
        let inc = card(p.render(), IN);
        assert_eq!(inc.view_only, Some(false));
        assert!(inc.rows[0].1.ends_with(" · 全局仅观看"));
        p.panel_action("dev.perm.0", None, None).unwrap();
        let inc = card(p.render(), IN);
        assert_eq!(inc.view_only, Some(true));
        assert!(!inc.rows[0].1.contains("全局仅观看"));

        let out = wait(&mut p, OUT, "host online again", is(RowStatus::Online));
        assert_eq!(out.rows[0].0, "机房 1 号");
        let inc = wait(&mut p, IN, "device online again", is(RowStatus::Online));
        assert_eq!(inc.rows[0].0, "书房电脑");
        // 重新配对也保留；留空变回电脑名。
        p.engine
            .connect_by_addr(&st.endpoint, Some(&st.password), true)
            .unwrap();
        let out = wait(
            &mut p,
            OUT,
            "host online after pairing",
            is(RowStatus::Online),
        );
        assert_eq!(out.rows[0].0, "机房 1 号");
        p.panel_action("out.name.0", Some(String::new()), None)
            .unwrap();
        assert_eq!(card(p.render(), OUT).rows[0].0, me);
        p.panel_action("out.conn.0", None, None).unwrap();
        let out = card(p.render(), OUT);
        assert_eq!(
            out.rows[0].1,
            format!("{} · 离线 · 刚刚连接过", st.endpoint)
        );
        assert_eq!(out.button.as_deref(), Some("连接"));
        let inc = wait(&mut p, IN, "device offline", is(RowStatus::Offline));
        assert_eq!(inc.rows[0].1, "127.0.0.1 · 离线 · 刚刚在线");

        // 连不上时一直在重试，按钮要能把它停下来。
        p.embedded.stop_listener();
        p.panel_action("out.conn.0", None, None).unwrap();
        let out = wait(&mut p, OUT, "retrying", |c| {
            c.rows[0].1.contains("连接失败，正在重试 · ")
        });
        assert_eq!(out.rows[0].2, RowStatus::Busy);
        assert_eq!(out.button.as_deref(), Some("取消"));
        p.panel_action("out.conn.0", None, None).unwrap();
        let out = card(p.render(), OUT);
        assert!(out.rows[0].1.ends_with(" · 离线 · 刚刚连接过"));
        assert_eq!(out.button.as_deref(), Some("连接"));

        p.embedded.start_listener().unwrap();
        p.panel_action("out.conn.0", None, None).unwrap();
        wait(
            &mut p,
            OUT,
            "host online after retry",
            is(RowStatus::Online),
        );
        wait(&mut p, IN, "device online", is(RowStatus::Online));
        p.panel_action("dev.revoke.0", None, None).unwrap();
        assert!(card(p.render(), IN).rows.is_empty());
        let out = wait(&mut p, OUT, "revoked", is(RowStatus::Error));
        assert!(out.rows[0].1.contains("授权已撤销"));
        assert_eq!(out.button.as_deref(), Some("连接"));
        p.panel_action("out.del.0", None, None).unwrap();
        assert!(card(p.render(), OUT).rows.is_empty());
        p.embedded.stop_listener();
    }

    #[test]
    fn many_records_are_all_listed_within_the_host_limits() {
        let dir = tempfile::tempdir().unwrap();
        let long = "名".repeat(21);
        let devices: Vec<_> = (0..25)
            .map(|i| {
                serde_json::json!({
                    "id": format!("dev-{i}"), "name": long, "alias": format!("{i:02}{}", "备".repeat(20)),
                    "pubkeyHex": format!("{i:064x}"), "fingerprintShort": "f".repeat(16),
                    "pairedAtMs": 1, "lastSeenMs": 1000 - i, "lastIp": "255.255.255.255",
                })
            })
            .collect();
        let hosts: Vec<_> = (0..25)
            .map(|i| {
                serde_json::json!({
                    "hostId": format!("h-{i}"), "label": long, "addr": "255.255.255.255:65535",
                    "hostPkHex": format!("{i:064x}"), "fingerprintShort": "f".repeat(16),
                    "lastConnectedMs": 1000 - i,
                })
            })
            .collect();
        let write = |name: &str, value: serde_json::Value| {
            std::fs::write(dir.path().join(name), value.to_string()).unwrap()
        };
        write("devices.json", serde_json::json!({ "devices": devices }));
        write("hosts.json", serde_json::json!({ "hosts": hosts }));
        write(
            "agent_prefs.json",
            serde_json::json!({ "bindIp": "127.0.0.1", "port": 1 }),
        );
        let embedded = EmbeddedAgent::start_auto(dir.path()).unwrap();
        embedded.stop_listener();
        let engine = ClientEngine::load(dir.path()).unwrap();
        let mut p = RemotePanel::new(engine, embedded);

        let Reply::LivePanel(panel, live) = p.render() else {
            panic!("expected a live panel");
        };
        assert!(panel.actions.len() + live.controls.len() <= 200);
        let size =
            serde_json::to_vec(&panel).unwrap().len() + serde_json::to_vec(&live).unwrap().len();
        assert!(size < 60 * 1024, "{size}");
        for title in ["被控记录", "主控记录"] {
            let card = card(p.render(), title);
            assert_eq!(card.rows.len(), 20);
            assert!(card.body.ends_with("共 25 台，显示 20 台"));
        }
        // 序号对应的是显示出来的那一条。
        p.panel_action("dev.name.19", Some("最后一台".into()), None)
            .unwrap();
        let rows = card(p.render(), "被控记录").rows;
        assert_eq!(rows[19].0, "最后一台");
        assert!(rows[18].0.starts_with("18"));
    }

    #[test]
    fn record_text_says_how_long_and_stays_valid_for_the_host() {
        let (mut p, _dir) = panel();
        p.embedded.stop_listener();
        let ago = |ms: i64| now() - ms;
        assert_eq!(p.connected_for(ago(22 * 60_000 + 500)), "已连接 22 分钟");
        assert_eq!(p.connected_for(ago(3 * HOUR + 500)), "已连接 3 小时");
        assert_eq!(
            p.offline_since(ago(49 * HOUR), "在线", "last seen"),
            "离线 · 2 天前在线"
        );
        assert_eq!(p.offline_since(0, "在线", "last seen"), "离线");
        assert_eq!(
            p.record_note(27, "连接过本机的设备", ""),
            "连接过本机的设备 · 共 27 台，显示 20 台"
        );
        p.zh = false;
        assert_eq!(p.connected_for(ago(3 * HOUR + 500)), "Connected 3h");
        assert_eq!(
            p.offline_since(ago(49 * HOUR), "在线", "last seen"),
            "Offline · last seen 2d ago"
        );
        // 对端发来的名字不能让整个面板打不开。
        assert_eq!(p.record_name("\u{202e}PC\n\u{2066}"), "PC");
        assert_eq!(p.record_name(" \u{200f} "), "Unnamed device");
        assert!(p.record_name(&"名".repeat(80)).len() <= 100);
    }
}
