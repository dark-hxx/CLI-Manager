//! Compose one native control surface. Polling may inspect an existing
//! pairing, but must never create a new grant or switch a listener.
use crate::{App, Client, View, clean, local, sdk};
use anyhow::{Context, Result};
use sdk::{
    Control,
    Side::{self, Left, Right},
};
use serde_json::Value;

impl View {
    fn append(&mut self, side: Side, mut part: View) {
        let mut items = vec![];
        for control in part.1.controls {
            let id = match &control {
                Control::Section { .. } => continue,
                Control::Choice { id, .. }
                | Control::Input { id, .. }
                | Control::Toggle { id, .. } => id,
            };
            items.push(id.clone());
            self.1.controls.push(control);
        }
        for a in part.0.actions {
            if !self.0.actions.iter().any(|other| other.id == a.id) {
                items.push(a.id.clone());
                self.0.actions.push(a);
            }
        }
        let qr = part.0.qr.is_some();
        if qr {
            self.0.qr = part.0.qr.take()
        }
        if part.1.poll.is_some() {
            self.1.poll = part.1.poll;
        }
        if part.1.expires_at.is_some() {
            self.1.expires_at = part.1.expires_at;
        }
        self.1
            .dashboard
            .get_or_insert_default()
            .sections
            .push(sdk::DashboardSection {
                side,
                title: part.0.title,
                body: part.0.body,
                items,
                qr,
            });
    }
}

impl App {
    fn impact(&self, sessions: Option<&Value>) -> String {
        let Some(rows) = sessions.and_then(Value::as_array) else {
            return self
                .t(
                    "无法核对重启影响，请刷新。",
                    "Cannot verify restart impact. Refresh to retry.",
                )
                .into();
        };
        let live = rows.iter().filter(|s| s["status"] == "running");
        let risk = live.clone().filter(|s| s["restartEnds"] == true).count();
        let count = live.count();
        if self.english {
            format!("All projects · {count} running · {risk} end on restart")
        } else {
            format!("全部项目 · 运行中：{count} · 重启即结束：{risk}")
        }
    }

    pub(super) fn sync_feedback(&mut self, progress: View) -> Result<View> {
        if !self.sync.busy() {
            let mut board = self.notice(&progress.0.body)?;
            if let Some(section) = board.1.dashboard.as_mut().and_then(|d| {
                d.sections
                    .iter_mut()
                    .find(|s| s.items.iter().any(|k| k == "workspace.all"))
            }) {
                section.body = format!("{}\n{}", section.body, progress.0.body);
            }
            return Ok(board);
        }
        let mut board = self.last_board.clone().unwrap_or_else(|| {
            let mut board = View::new("Tap Code", "");
            board.append(Left, View::new(&progress.0.title, &progress.0.body));
            board
        });
        board.0.body = format!("{} · {}", progress.0.title, progress.0.body);
        board.1.busy = true;
        board.1.poll = progress.1.poll;
        Ok(board)
    }

    pub fn notice(&mut self, message: &str) -> Result<View> {
        let mut v = self.handle("home", None)?;
        v.0.body = format!("{}\n{}", clean(message, 260), clean(&v.0.body, 310));
        Ok(v)
    }

    pub fn disconnected_board(&self, mut view: View) -> View {
        let mut board = View::new(
            "Tap Code",
            self.t("本机内核与连接", "Local Core & connection"),
        );
        let mut maintenance = View::new(
            self.t("内核管理", "Manage Core"),
            self.t(
                "仅管理已核验的本机受管版本。卸载保留数据。",
                "Only verified local releases. Uninstall preserves data.",
            ),
        );
        view.0.actions.retain(|a| {
            if a.id.starts_with("component.") {
                maintenance.0.actions.push(sdk::PanelAction {
                    id: a.id.clone(),
                    label: a.label.clone(),
                    confirm: true,
                    paste: false,
                });
                false
            } else {
                true
            }
        });
        #[cfg(windows)]
        {
            use crate::local::deployment::{CURRENT, PREVIOUS};
            let version = local::installation();
            let running = local::discover().is_some();
            if let Some(name) = &version {
                maintenance.0.body = format!(
                    "{} · {}\n{}",
                    name,
                    if running {
                        self.t("运行中", "Online")
                    } else {
                        self.t("未连接", "Disconnected")
                    },
                    maintenance.0.body
                );
            }
            maintenance =
                maintenance.confirm("component.check", self.t("检查更新", "Check updates"));
            if !running {
                match version.as_deref() {
                    Some(PREVIOUS | CURRENT) => {
                        if version.as_deref() == Some(PREVIOUS) {
                            maintenance = maintenance.confirm(
                                "component.update",
                                format!("{} {CURRENT}", self.t("更新至", "Update to")),
                            );
                        }
                        maintenance = maintenance.confirm(
                            "component.uninstall",
                            self.t("卸载内核 · 保留数据", "Remove Core · keep data"),
                        );
                    }
                    None => {
                        maintenance = maintenance.confirm(
                            "component.install",
                            format!("{} {CURRENT}", self.t("安装内核", "Install Core")),
                        )
                    }
                    Some(_) => maintenance.0.body.push_str(self.t(
                        "
此版本的更新与卸载请使用原安装工具。",
                        "
Use the original installer to update or remove this version.",
                    )),
                }
            }
        }
        if !view
            .0
            .actions
            .iter()
            .any(|a| matches!(a.id.as_str(), "detect" | "home"))
        {
            view = view.action("home", self.t("刷新", "Refresh"));
        }
        board.append(Left, view);
        board.append(Right, maintenance);
        board
    }

    pub fn core_version(&self, info: &Value, managed: bool) -> String {
        #[cfg(windows)]
        if managed && let Some(version) = local::installation() {
            return version;
        }
        let _ = managed;
        clean(info["version"].as_str().unwrap_or("API v1"), 40)
    }

    pub fn dashboard(&mut self, c: &Client, pair: Option<View>) -> Result<View> {
        self.online(c, c.info()?, pair)
    }

    pub fn online(&mut self, c: &Client, info: Value, pair: Option<View>) -> Result<View> {
        self.base = None;
        let core = local::discover().filter(|v| v.base == c.base && v.can_manage());
        self.detected = core.clone();
        let mut board = View::new(
            "Tap Code",
            format!(
                "{}   ·   {}   ·   Core {}",
                self.t("已连接", "Connected"),
                c.base,
                self.core_version(&info, core.is_some())
            ),
        );
        let sessions = c.get("/sessions").ok().filter(Value::is_array);
        let impact = self.impact(sessions.as_ref());
        let mut service =
            View::new(self.t("内核状态", "Core"), impact).action("home", self.t("刷新", "Refresh"));
        if core.is_some() {
            service.0.body.push_str(self.t(
                "\n更新或卸载前请先停止内核。",
                "\nStop Core before updating or removing it.",
            ));
            service = service
                .confirm("component.check", self.t("检查更新", "Check updates"))
                .confirm("component.restart", self.t("重启内核", "Restart Core"))
                .confirm("component.stop", self.t("停止内核", "Stop Core"));
        } else {
            service.0.body.push_str(self.t(
                "\n外部服务由所在主机管理。",
                "\nExternal service managed by its host.",
            ));
        }
        board.append(
            Left,
            service.confirm(
                "logout",
                self.t(
                    "清除本机连接与项目绑定",
                    "Forget local connection and bindings",
                ),
            ),
        );
        let bound = self
            .project
            .and_then(|id| c.bindings.get(&id).map(|b| (id, b)));
        let mut project = View::new(
            self.t("项目同步", "Projects"),
            bound.map_or_else(
                || {
                    self.t(
                        "尚未绑定 · 不转移本地终端",
                        "Not bound · Local terminals stay local",
                    )
                    .into()
                },
                |(_, b)| clean(&b.name, 140),
            ),
        );
        if let Some(local) = self.project {
            project = self
                .choices
                .project_card(c, local, project)
                .paste("add", self.t("粘贴目录并添加", "Paste directory to add"));
            if c.base.starts_with("http://127.0.0.1:") {
                project = project.confirm("workspace.sync", self.t("同步当前项目", "Sync current"));
            }
        }
        if c.base.starts_with("http://127.0.0.1:") {
            let bound_ids: Vec<_> = c.bindings.keys().copied().collect();
            // Keep room for the rest of the dashboard within the IPC frame.
            if bound_ids.len() <= 8192 && serde_json::to_vec(&bound_ids)?.len() <= 24 * 1024 {
                board.1.bound_projects = bound_ids;
                project = project.confirm("workspace.all", self.t("批量同步", "Select projects"));
            } else {
                project.0.body.push_str(self.t(
                    "\n绑定过多，请单独同步。",
                    "\nToo many bindings; sync individually.",
                ));
            }
        }
        if bound.is_some_and(|(_, b)| b.has_legacy_routes()) {
            project.0.body.push_str(self.t(
                "\n旧供应商关联已保留但不再生效；新建使用 Core 默认配置，续聊由 Core 选择。",
                "\nLegacy mappings are retained but inactive. New sessions use Core defaults; Core handles resumes.",
            ));
        }
        board.append(Left, project);
        if let Some((_, b)) = bound {
            let recent = self
                .choices
                .recent(c, b, &info, self.history_tab, sessions.as_ref())
                .unwrap_or_else(|e| {
                    View::new(
                        self.t("会话暂不可用", "Sessions unavailable"),
                        clean(&e.to_string(), 190),
                    )
                    .action(
                        if self.history_tab {
                            "board.history"
                        } else {
                            "board.active"
                        },
                        self.t("重试", "Retry"),
                    )
                    .action(
                        if self.history_tab {
                            "board.active"
                        } else {
                            "board.history"
                        },
                        if self.history_tab {
                            self.t("项目会话", "Sessions")
                        } else {
                            self.t("会话历史", "History")
                        },
                    )
                });
            board.append(Left, recent);
        }
        let pair = match pair {
            Some(v) => v,
            None => {
                if let Some(id) = self.devices.poll() {
                    self.network
                        .show(&mut c.clone(), &mut self.devices, self.english, &id, None)
                        .unwrap_or_else(|e| {
                            View::new(
                                self.t("检查配对", "Check pairing"),
                                clean(&e.to_string(), 180),
                            )
                        })
                } else {
                    View::new(
                        self.t("手机配对", "Phone pairing"),
                        self.t(
                            "请选择配对方式。二维码仅在你发起配对后生成。",
                            "Choose how to connect. A QR code is generated only on request.",
                        ),
                    )
                }
            }
        };
        if self
            .network
            .review
            .as_ref()
            .is_some_and(|(prior, _, _)| Some(prior) != core.as_ref())
        {
            self.network.review = None;
        }
        let mut network = self.network.overview(c, &info, core, self.english)?;
        network
            .0
            .actions
            .retain(|a| !matches!(a.id.as_str(), "lan.access" | "device.list"));
        let mut pair = pair;
        if pair.0.actions.is_empty() && self.devices.poll().is_none() {
            let (pairing, rest) = network
                .0
                .actions
                .into_iter()
                .partition(|a| matches!(a.id.as_str(), "lan.direct" | "lan.https"));
            pair.0.actions = pairing;
            network.0.actions = rest;
            if pair.0.actions.is_empty() {
                pair.0.body = self
                    .t(
                        "请在下方启用可信网卡或填写手机可达的 HTTPS 地址。",
                        "Enable a trusted adapter or enter a reachable HTTPS URL below.",
                    )
                    .into();
            }
        }
        pair.0
            .actions
            .retain(|a| !matches!(a.id.as_str(), "lan.access" | "device.list"));
        board.append(Right, pair);
        board.append(Right, network);
        if let Some((_, _, review)) = &self.network.review {
            board.append(Right, review.clone());
        }
        let mut devices = self
            .devices
            .overview(c, self.device_page, self.english)
            .unwrap_or_else(|e| {
                View::new(
                    self.t("设备暂不可用", "Devices unavailable"),
                    clean(&e.to_string(), 180),
                )
            });
        devices.0.actions.retain(|a| a.id != "phone");
        board.append(Right, devices);
        board.1.dashboard.as_ref().context("Missing dashboard")?;
        Ok(board)
    }
}
