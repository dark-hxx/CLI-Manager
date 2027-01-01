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
    #[cfg(windows)]
    fn merge_updates(&mut self, updates: View) {
        if !updates.0.body.is_empty() {
            if !self.0.body.is_empty() {
                self.0.body.push('\n');
            }
            self.0.body.push_str(&updates.0.body);
        }
        self.0.actions.extend(updates.0.actions);
        self.1.controls.extend(updates.1.controls);
        self.2.rows.extend(updates.2.rows);
        self.0.body = self.0.body.trim().to_owned();
        if self.0.body.len() > 890 {
            self.0.body = clean(&self.0.body, 890);
        }
    }

    fn arrange(&mut self, primary: &str, menu: &[&str]) {
        let offered = |id: &str| self.0.actions.iter().any(|a| a.id == id);
        let main = [
            "component.listen",
            "component.upgrade",
            "component.update",
            "component.install",
            "feed.ready",
            primary,
        ]
        .into_iter()
        .find(|id| offered(id));
        self.2.primary = main.map(str::to_owned);
        self.2.menu = menu
            .iter()
            .filter(|id| offered(id))
            .map(|id| id.to_string())
            .collect();
        for id in ["feed.settings", "feed.close"] {
            if offered(id) && main != Some(id) && self.2.menu.len() < 10 {
                self.2.menu.push(id.into());
            }
        }
        // Keep checking available next to Start. Only collapse a redundant
        // recheck once a download or switch is already being offered.
        if offered("component.check")
            && matches!(
                main,
                Some("component.upgrade" | "component.update" | "component.install" | "feed.ready")
            )
            && self.2.menu.len() < 10
        {
            self.2.menu.push("component.check".into());
        }
    }

    pub(super) fn info(&mut self, label: &str, value: impl Into<String>, copy: bool) {
        self.2.rows.push(sdk::DashboardRow {
            label: label.into(),
            value: value.into(),
            copy,
            action: None,
            copy_value: None,
            inline: Vec::new(),
            status: None,
        });
    }

    pub(super) fn append(&mut self, side: Side, mut part: View) {
        let mut items = vec![];
        for control in part.1.controls {
            let id = match &control {
                Control::Section { .. } => continue,
                Control::Choice { id, .. }
                | Control::Path { id, .. }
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
                details: (part.2.primary.is_some()
                    || part.2.project
                    || !part.2.menu.is_empty()
                    || !part.2.rows.is_empty())
                .then_some(part.2),
            });
    }
}

fn display_version(version: &str, en: bool) -> String {
    let short = version
        .split_once("-fardock.")
        .map_or(version, |(base, _)| base);
    for (prefix, zh, english) in [
        ("dev-", "开发版", "Development"),
        ("pre-", "预览版", "Preview"),
    ] {
        if let Some(number) = short.strip_prefix(prefix) {
            return format!("{number} · {}", if en { english } else { zh });
        }
    }
    short.to_owned()
}

impl App {
    fn impact(&self, sessions: Option<&Value>) -> String {
        let Some((count, risk)) = sessions.and_then(|v| crate::lan::restart_impact(v).ok()) else {
            return self
                .t(
                    "无法核对重启影响，请刷新。",
                    "Cannot verify restart impact. Refresh to retry.",
                )
                .into();
        };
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
                section.body = format!(
                    "{}\n{}",
                    clean(&section.body, 420),
                    clean(&progress.0.body, 450)
                );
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

    fn core_card(
        &self,
        version: Option<&str>,
        running: bool,
        listener: Option<std::net::SocketAddrV4>,
    ) -> View {
        let mut card = View::new(self.t("内核管理", "Core management"), "");
        let mut line = |zh, en, value: String| {
            let label = self.t(zh, en);
            if self.rows {
                card.info(label, value, false);
            } else {
                card.0.body.push_str(&format!("{label} · {value}\n"));
            }
        };
        if let Some(v) = version.filter(|v| !v.trim().is_empty()) {
            line("当前版本", "Version", display_version(v, self.english));
        }
        let state = if running {
            self.t("运行中", "Running")
        } else if listener.is_some() {
            self.t("已停止", "Stopped")
        } else if version.is_none() {
            self.t("未检测到受管版本", "No managed installation found")
        } else {
            self.t("未检测到运行实例", "No running instance found")
        };
        line("运行状态", "Status", state.into());
        if let Some(addr) = listener {
            if running && self.network.unavailable() {
                line("原监听（失效）", "Previous (unavailable)", addr.to_string());
            } else {
                line("监听地址", "Listener", addr.to_string());
            }
            if !running && !addr.ip().is_loopback() {
                card.0.body.push_str(self.t(
                    "启动后可通过网络访问，HTTP 明文传输。仅在可信网络启动。",
                    "Starting exposes unencrypted HTTP. Use a trusted network only.",
                ));
            }
        }
        card.0.body = card.0.body.trim().into();
        card
    }

    pub fn disconnected_board(&mut self, mut view: View) -> View {
        self.network = Default::default();
        let mut board = View::new("Tap Code", self.t("未连接", "Not connected"));
        #[cfg(windows)]
        let (version, running, listener) = {
            let version = local::installation();
            let running = local::discover().is_some();
            self.management(version.is_some() && !running);
            (version, running, self.start.as_ref().map(|s| s.target))
        };
        #[cfg(not(windows))]
        let (version, running, listener) = (None::<String>, false, None);
        let mut maintenance = self.core_card(version.as_deref(), running, listener);
        #[cfg(windows)]
        if let Some(start) = &self.start {
            maintenance = start.controls(maintenance, self.english);
        }
        #[cfg(windows)]
        let mut detail = None;
        #[cfg(windows)]
        {
            self.updates.stage = running && version.is_some();
            self.updates.idle = false;
            if self.sources.editing {
                detail = Some(self.source_editor());
            } else {
                maintenance.merge_updates(self.update_card(version.as_deref(), running, false));
                maintenance = self.package_controls(maintenance, version.as_deref(), running);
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
        view.arrange("authorize", &["logout"]);
        let primary = [
            "component.start",
            "component.listen",
            "component.install",
            "component.check",
        ]
        .into_iter()
        .find(|id| maintenance.0.actions.iter().any(|a| a.id == *id))
        .unwrap_or_default();
        maintenance.arrange(
            primary,
            &[
                "source.edit",
                "source.local",
                "feed.back",
                "component.uninstall",
            ],
        );
        maintenance.0.body = maintenance.0.body.trim().into();
        board.append(Left, maintenance);
        #[cfg(windows)]
        if let Some(detail) = detail {
            board.append(Left, detail);
        }
        board.append(Right, view);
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

    fn append_project(&mut self, board: &mut View, c: &Client) -> Result<()> {
        let bound = self.project.and_then(|id| c.bindings.get(&id));
        let mut project = View::new(
            self.t("项目", "Projects"),
            bound.map_or_else(
                || self.t("未绑定", "Not bound").into(),
                |b| clean(&b.name, 140),
            ),
        );
        if let Some(local) = self.project {
            project = self.choices.project_card(c, local, project);
            let choosing = project.0.actions.iter().any(|a| a.id == "bind.apply");
            let compact = !self.choices.edit_binding;
            project.2.project = !compact;
            if compact {
                project.0.body.clear();
            }
            if choosing {
                // Don't offer an unrelated registration alongside a pending binding.
                project.arrange("bind.apply", &[]);
                board.append(Left, project);
                return Ok(());
            }
            if !compact && c.base.starts_with("http://127.0.0.1:") {
                project = project.path(
                    "add.local",
                    self.t("添加项目目录", "Add project folder"),
                    None,
                );
                if let Some((base, path)) = &self.folder_preview
                    && *base == c.base
                {
                    project.0.body = format!(
                        "{}\n{}",
                        self.t(
                            "待添加 · 已配对设备将可访问此目录",
                            "Paired devices will have access to this folder"
                        ),
                        path
                    );
                    project.0.actions.clear();
                    project.1.controls.clear();
                    project = project
                        .action("add.confirm", self.t("确认添加目录", "Confirm folder"))
                        .action("add.cancel", self.t("取消添加", "Cancel"));
                    project.arrange("add.confirm", &[]);
                    board.append(Left, project);
                    return Ok(());
                }
            } else if !compact {
                project = project.paste(
                    "add",
                    self.t("粘贴远程目录并添加", "Paste remote path to add"),
                );
            }
            if c.base.starts_with("http://127.0.0.1:")
                && (bound.is_none() || !compact)
                && self.folder_preview.is_none()
            {
                project = project.confirm(
                    "workspace.sync",
                    self.t("登记当前项目", "Register current project"),
                );
            }
        } else if !c.base.starts_with("http://127.0.0.1:") {
            project.0.body = self
                .t(
                    "选中本地项目后可查看或更改绑定。",
                    "Select a local project to view or change its binding.",
                )
                .into();
        } else {
            project.0.body.clear();
        }
        if c.base.starts_with("http://127.0.0.1:") {
            let bound_ids: Vec<_> = c.bindings.keys().copied().collect();
            // Keep room for the rest of the dashboard within the IPC frame.
            if bound_ids.len() <= 8192 && serde_json::to_vec(&bound_ids)?.len() <= 24 * 1024 {
                board.1.bound_projects = bound_ids;
                project = project.confirm(
                    "workspace.all",
                    self.t("导入桌面项目", "Import desktop projects"),
                );
            } else {
                project.0.body.push_str(self.t(
                    "\n绑定过多，请单独登记。",
                    "\nToo many bindings; register individually.",
                ));
            }
        }
        if c.base.starts_with("http://127.0.0.1:") {
            project.0.body.push_str(self.t(
                "\n只登记目录，不复制历史。授权设备可访问所有项目。",
                "\nFolders only, no history copied. Paired devices can access all projects.",
            ));
        } else {
            project.0.body.push_str(self.t(
                "\n远程内核只使用所在主机的目录。",
                "\nRemote Core uses folders on its own host.",
            ));
        }
        project.0.body = project.0.body.trim().into();
        if self.choices.edit_binding {
            project.arrange("workspace.sync", &["unbind"]);
        } else if project.0.actions.iter().any(|a| a.id == "workspace.all") {
            project.arrange("workspace.all", &["workspace.sync", "bind.edit"]);
        } else {
            project.arrange("bind.edit", &[]);
        }
        board.append(Left, project);
        Ok(())
    }

    pub fn dashboard(&mut self, c: &Client, pair: Option<View>) -> Result<View> {
        self.online(c, c.info()?, pair)
    }

    pub fn online(&mut self, c: &Client, info: Value, pair: Option<View>) -> Result<View> {
        self.base = None;
        let core = local::discover().filter(|v| v.base == c.base && v.can_manage());
        self.detected = core.clone();
        let version = self.core_version(&info, core.is_some());
        self.network.refresh(core.clone(), &info, self.english);
        let status = if self.network.unavailable() {
            self.t("仅本机已连接", "Connected locally only")
        } else {
            self.t("已连接", "Connected")
        };
        let mut board = View::new("Tap Code", status);
        let pair = if self
            .devices
            .address()
            .is_some_and(|url| url.starts_with("http://") && self.network.direct() != Some(url))
        {
            Some(self.devices.disconnected(self.english))
        } else {
            pair.or_else(|| {
                let id = self.devices.poll()?;
                Some(
                    self.network
                        .show(&mut c.clone(), &mut self.devices, self.english, &id, None)
                        .unwrap_or_else(|e| {
                            View::new(
                                self.t("检查配对", "Check pairing"),
                                clean(&e.to_string(), 180),
                            )
                        }),
                )
            })
        };
        let pairing = self.devices.address().is_some();
        let sessions = c.get("/sessions").ok();
        let listener = info["listenAddress"]
            .as_str()
            .and_then(|addr| addr.parse().ok());
        let mut service = self
            .core_card(Some(&version), true, listener)
            .action("home", self.t("刷新状态", "Refresh status"))
            .action(
                "board.version",
                if self.version_details {
                    self.t("收起版本详情", "Hide version details")
                } else {
                    self.t("版本详情", "Version details")
                },
            );
        if self.rows
            && let Some((count, risk)) = sessions
                .as_ref()
                .and_then(|s| crate::lan::restart_impact(s).ok())
        {
            service.info(
                self.t("活跃会话", "Active sessions"),
                count.to_string(),
                false,
            );
            if risk > 0 {
                service.0.body = if self.english {
                    format!("Restart would end {risk} sessions.")
                } else {
                    format!("重启会结束 {risk} 个会话。")
                };
            }
        } else {
            service
                .0
                .body
                .push_str(&format!("\n{}", self.impact(sessions.as_ref())));
        }
        if self.version_details {
            service.0.body.push_str(&format!(
                "\n{}  {version}\n{}  {}",
                self.t("完整版本", "Full version"),
                self.t("内核地址", "Core URL"),
                c.base
            ));
            #[cfg(windows)]
            if core.is_some() {
                service.0.body.push_str(&format!(
                    "\n{}  {}",
                    self.t("更新仓库", "Update repository"),
                    self.updates.repo()
                ));
            }
        }
        if core.is_some() {
            service = self.network.controls(service, sessions.as_ref(), pairing)?;
            #[cfg(windows)]
            {
                let version = local::installation();
                let switching = self.network.changing();
                self.updates.stage = version.is_some();
                self.updates.idle = !switching
                    && !pairing
                    && sessions
                        .as_ref()
                        .and_then(|v| crate::lan::restart_impact(v).ok())
                        == Some((0, 0));
                self.updates.summary(c);
                if switching || pairing {
                    // Keep staged files but never restart the previous listener for an update.
                    self.updates.switch = None;
                    self.updates.rollback = false;
                }
                if !self.sources.editing {
                    let mut updates = self.update_card(version.as_deref(), true, true);
                    if switching || pairing {
                        updates
                            .0
                            .actions
                            .retain(|a| !matches!(a.id.as_str(), "feed.ready" | "feed.back"));
                    }
                    service.merge_updates(updates);
                }
                service = self.package_controls(service, version.as_deref(), true);
                if !switching && !pairing && self.updates.switch.is_none() {
                    service = service.confirm("component.restart", self.t("重启", "Restart"));
                }
            }
            service = service.confirm("component.stop", self.t("停止内核", "Stop Core"));
        } else {
            service.0.body.push_str(self.t(
                "\n外部服务由所在主机管理。",
                "\nExternal service managed by its host.",
            ));
        }
        service = service.confirm(
            "logout",
            self.t(
                "清除本机连接与项目绑定",
                "Forget local connection and bindings",
            ),
        );
        service.arrange(
            "component.check",
            &[
                "home",
                "board.version",
                "source.edit",
                "source.local",
                "feed.back",
                "component.stop",
                "logout",
            ],
        );
        if self.version_details {
            service.2.menu.retain(|id| id != "board.version");
        }
        service.0.body = service.0.body.trim().to_string();
        board.append(Left, service);
        #[cfg(windows)]
        if core.is_some() && self.sources.editing {
            board.append(Left, self.source_editor());
        }
        self.append_project(&mut board, c)?;
        let mut network = self.network.overview(c, self.rows);
        if self.devices.poll().is_some() {
            network.0.actions.retain(|a| {
                !matches!(
                    a.id.as_str(),
                    "lan.direct" | "lan.https" | "lan.forget" | "board.network"
                )
            });
            network.1.controls.clear();
            network.0.body.push_str(self.t(
                "\n完成或取消配对后可修改连接方式。",
                "\nFinish or cancel pairing to edit the connection.",
            ));
        }
        network.arrange(
            if network.0.actions.iter().any(|a| a.id == "lan.direct") {
                "lan.direct"
            } else {
                "lan.https"
            },
            &["lan.forget"],
        );
        board.append(Right, network);
        if let Some(mut pair) = pair {
            pair.0
                .actions
                .retain(|a| !matches!(a.id.as_str(), "lan.access" | "device.list"));
            board.append(Right, pair);
        }

        let mut devices = self
            .devices
            .overview(c, self.device_page, self.english, self.rows)
            .unwrap_or_else(|e| {
                View::new(
                    self.t("设备暂不可用", "Devices unavailable"),
                    clean(&e.to_string(), 180),
                )
                .action("device.list", self.t("重试", "Retry"))
            });
        devices.0.actions.retain(|a| a.id != "phone");
        board.append(Right, devices);
        board.1.dashboard.as_ref().context("Missing dashboard")?;
        Ok(board)
    }
}

#[test]
fn restart_summary_never_exposes_session_details_or_reports_unknown_as_safe() {
    use crate::lan::check_impact;
    use serde_json::json;
    let app = App::default();
    let rows = json!([
        {"id":"held","status":"running","title":"hidden"},
        {"id":"busy","status":"running","restartEnds":true,"approval":{"detail":"hidden"}},
        {"status":"exited","restartEnds":true},
        {"status":"interrupted"}
    ]);
    assert_eq!(
        app.impact(Some(&rows)),
        "全部项目 · 运行中：2 · 重启即结束：1"
    );
    assert!(check_impact(&rows).is_err());
    assert_eq!(check_impact(&json!([rows[0]])).unwrap(), 1);
    assert_eq!(check_impact(&json!([])).unwrap(), 0);
    for invalid in [
        json!(null),
        json!([{"status":"starting"}]),
        json!([{"status":"running"}]),
        json!([{"status":"running","id":"x","restartEnds":"false"}]),
    ] {
        assert_eq!(app.impact(Some(&invalid)), "无法核对重启影响，请刷新。");
        assert!(check_impact(&invalid).is_err());
    }
}

#[test]
fn stopped_core_keeps_check_next_to_start() {
    let mut card = View::new("", "")
        .confirm("component.start", "Start")
        .confirm("component.check", "Check")
        .action("feed.settings", "Source");
    card.arrange("component.start", &[]);
    assert_eq!(card.2.primary.as_deref(), Some("component.start"));
    assert_eq!(card.2.menu, ["feed.settings"]);
    card = card.confirm("component.update", "Update");
    card.arrange("component.start", &[]);
    assert_eq!(card.2.primary.as_deref(), Some("component.update"));
    assert_eq!(card.2.menu, ["feed.settings", "component.check"]);
}

#[test]
fn only_the_summary_hides_build_metadata() {
    assert_eq!(display_version("dev-0.0.5", false), "0.0.5 · 开发版");
    assert_eq!(
        display_version("pre-0.0.4-fardock.82a5e71", true),
        "0.0.4 · Preview"
    );
    assert_eq!(display_version("v1.7.0", true), "v1.7.0");
    assert_eq!(display_version("custom", false), "custom");
}

#[test]
fn listener_is_visible_in_a_row_or_legacy_text_and_keeps_http_warning() {
    let addr = "192.168.0.8:3001".parse().unwrap();
    let mut app = App {
        rows: true,
        ..App::default()
    };
    let offline = app.core_card(Some("dev-0.0.5"), false, Some(addr));
    assert_eq!(offline.2.rows[0].value, "0.0.5 · 开发版");
    assert_eq!(offline.2.rows[1].value, "已停止");
    assert_eq!(offline.2.rows[2].value, addr.to_string());
    assert!(offline.0.body.contains("HTTP 明文"));
    let running = app.core_card(Some("dev-0.0.5"), true, Some(addr));
    assert_eq!(running.2.rows[1].value, "运行中");
    assert!(running.0.body.is_empty());
    app.rows = false;
    app.english = true;
    let legacy = app.core_card(None, false, Some(addr));
    assert!(legacy.0.body.contains("Listener · 192.168.0.8:3001"));
    assert!(legacy.0.body.contains("unencrypted HTTP"));
    let local = app.core_card(None, false, Some("127.0.0.1:3001".parse().unwrap()));
    assert!(!local.0.body.contains("unencrypted HTTP"));
}

#[cfg(windows)]
#[test]
fn compact_maintenance_never_suggests_a_default_downgrade_on_a_development_core() -> Result<()> {
    let mut app = App::default();
    for running in [true, false] {
        let card = app.package_controls(View::new("", ""), Some("dev-0.0.5"), running);
        assert!(card.1.controls.is_empty());
        assert!(card.0.actions.iter().any(|a| a.id == "source.local"));
        assert!(
            !card
                .0
                .actions
                .iter()
                .any(|a| matches!(a.id.as_str(), "component.install" | "component.update"))
        );
        assert_eq!(
            card.0
                .actions
                .iter()
                .any(|a| a.id == "component.uninstall" && a.confirm),
            !running
        );
    }
    let fresh = app.package_controls(View::new("", ""), None, false);
    assert!(!fresh.0.actions.iter().any(|a| a.id == "component.install"));
    assert!(!fresh.0.body.contains(crate::local::deployment::CURRENT));
    app.updates.manual = true;
    let manual = app.package_controls(View::new("", ""), None, false);
    assert!(
        manual
            .0
            .actions
            .iter()
            .any(|a| a.id == "component.install" && a.confirm)
    );
    app.sources.edit("source.local", None)?;
    let editor = app.source_editor();
    assert!(
        editor
            .1
            .controls
            .iter()
            .any(|c| matches!(c, Control::Path {id, ..} if id == "source.zip"))
    );
    assert!(!editor.0.actions.iter().any(|a| a.id == "source.save"));
    Ok(())
}
