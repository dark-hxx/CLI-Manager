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
    }

    fn arrange(&mut self, primary: &str, menu: &[&str]) {
        let offered = |id: &str| self.0.actions.iter().any(|a| a.id == id);
        self.2.primary = offered(primary).then(|| primary.into());
        self.2.menu = menu
            .iter()
            .filter(|id| offered(id))
            .map(|id| id.to_string())
            .collect();
    }

    pub(super) fn info(&mut self, label: &str, value: impl Into<String>, copy: bool) {
        self.2.rows.push(sdk::DashboardRow {
            label: label.into(),
            value: value.into(),
            copy,
            action: None,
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

    pub fn disconnected_board(&mut self, mut view: View) -> View {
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
            let version = local::installation();
            let running = local::discover().is_some();
            self.updates.stage = running && version.is_some();
            maintenance = self.package_controls(maintenance, version.as_deref(), running);
            if !self.sources.editing {
                let mut updates = self.update_card(version.as_deref(), running, false);
                updates.arrange("component.check", &["feed.back"]);
                if self.updates.short() {
                    maintenance.merge_updates(updates);
                } else {
                    board.append(Right, updates);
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
        view.arrange("authorize", &["logout"]);
        let primary = if maintenance
            .0
            .actions
            .iter()
            .any(|a| a.id == "component.start")
        {
            "component.start"
        } else {
            "component.check"
        };
        maintenance.arrange(primary, &["feed.back", "component.uninstall"]);
        board.append(Left, view);
        board.append(Right, maintenance);
        #[cfg(windows)]
        if self.sources.editing {
            board.append(Right, self.source_editor());
        }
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
            self.t("项目管理", "Projects"),
            bound.map_or_else(
                || self.t("未绑定", "Not bound").into(),
                |b| clean(&b.name, 140),
            ),
        );
        if let Some(local) = self.project {
            project.2.project = true;
            project = self.choices.project_card(c, local, project);
            let choosing = project.0.actions.iter().any(|a| a.id == "bind.apply");
            let compact = !self.choices.edit_binding;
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
        } else {
            project.0.body = self
                .t(
                    "选中本地项目后可查看或更改绑定。",
                    "Select a local project to view or change its binding.",
                )
                .into();
        }
        if c.base.starts_with("http://127.0.0.1:") {
            let bound_ids: Vec<_> = c.bindings.keys().copied().collect();
            // Keep room for the rest of the dashboard within the IPC frame.
            if bound_ids.len() <= 8192 && serde_json::to_vec(&bound_ids)?.len() <= 24 * 1024 {
                board.1.bound_projects = bound_ids;
                project = project.confirm("workspace.all", self.t("批量登记", "Register projects"));
            } else {
                project.0.body.push_str(self.t(
                    "\n绑定过多，请单独登记。",
                    "\nToo many bindings; register individually.",
                ));
            }
        }
        project.0.body.push_str(self.t(
            "\n登记不复制历史。授权设备可访问所有项目。",
            "\nHistory stays in place. Authorized devices can access all Core projects.",
        ));
        project.arrange(
            if bound.is_some() {
                "bind.edit"
            } else {
                "workspace.sync"
            },
            &["unbind"],
        );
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
        let mut board = View::new(
            "Tap Code",
            format!(
                "{}   ·   {}",
                self.t("已连接", "Connected"),
                display_version(&version, self.english)
            ),
        );
        let sessions = c.get("/sessions").ok();
        let mut service = View::new(self.t("内核管理", "Core management"), "")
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
            service.0.body = self.impact(sessions.as_ref());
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
            #[cfg(windows)]
            {
                let version = local::installation();
                self.updates.stage = version.is_some();
                self.updates.summary(c);
                if self.updates.short() && !self.sources.editing {
                    service.merge_updates(self.update_card(version.as_deref(), true, true));
                }
                if self.advanced || self.sources.editing {
                    service = self.package_controls(service, version.as_deref(), true);
                }
                if self.updates.switch.is_none() {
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
        if self.advanced {
            service = service.confirm(
                "logout",
                self.t(
                    "清除本机连接与项目绑定",
                    "Forget local connection and bindings",
                ),
            );
        }
        #[cfg(windows)]
        let editing = core.is_some() && self.sources.editing;
        #[cfg(not(windows))]
        let editing = false;
        if !editing {
            service = service.action(
                "board.advanced",
                if self.advanced {
                    self.t("收起高级设置", "Close advanced settings")
                } else {
                    self.t("高级设置", "Advanced")
                },
            );
        }
        service.arrange(
            "component.check",
            &[
                "home",
                "board.version",
                "feed.back",
                "board.advanced",
                "component.stop",
            ],
        );
        if self.advanced || self.version_details {
            service.2.menu.retain(|id| {
                !(self.advanced && id == "board.advanced"
                    || self.version_details && id == "board.version")
            });
        }
        service.0.body = service.0.body.trim().to_string();
        board.append(Left, service);
        #[cfg(windows)]
        if core.is_some() && self.sources.editing {
            board.append(Left, self.source_editor());
        }
        #[cfg(windows)]
        if core.is_some() && !self.sources.editing && !self.updates.short() {
            let mut updates = self.update_card(local::installation().as_deref(), true, true);
            updates.arrange("component.check", &["feed.back"]);
            board.append(Left, updates);
        }
        self.append_project(&mut board, c)?;
        let pair = pair.or_else(|| {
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
        });
        if self
            .network
            .review
            .as_ref()
            .is_some_and(|(prior, _, _)| Some(prior) != core.as_ref())
        {
            self.network.review = None;
        }
        let mut network = self
            .network
            .overview(c, &info, core, self.english, self.rows)?;
        network
            .0
            .actions
            .retain(|a| !matches!(a.id.as_str(), "lan.access" | "device.list"));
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
        if let Some((_, _, review)) = &self.network.review {
            board.append(Right, review.clone());
        }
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
fn only_the_summary_hides_build_metadata() {
    assert_eq!(display_version("dev-0.0.5", false), "0.0.5 · 开发版");
    assert_eq!(
        display_version("pre-0.0.4-fardock.82a5e71", true),
        "0.0.4 · Preview"
    );
    assert_eq!(display_version("v1.7.0", true), "v1.7.0");
    assert_eq!(display_version("custom", false), "custom");
}
