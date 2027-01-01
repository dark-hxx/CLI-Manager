//! The host supplies the consent text, never the plugin. A poll or control
//! with the same id cannot exercise a button grant.
use super::capabilities::{MANAGED, PACKAGE, PROJECTS, SELECTION, UPGRADE};
use crate::{
    model::{Language, Settings},
    settings::{
        DEFAULT_COMPONENT_DOWNLOAD_TIMEOUT, MAX_COMPONENT_DOWNLOAD_TIMEOUT,
        MIN_COMPONENT_DOWNLOAD_TIMEOUT,
    },
};
#[cfg(windows)]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const MAX_EXCHANGE_BYTES: usize = 60 * 1024;

#[derive(Clone, Debug, Default)]
pub(crate) struct TransferStats {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpOutcome {
    Cancelled,
    Failed(String),
}

pub(crate) struct ComponentProgress {
    stage: Mutex<&'static str>,
    stats: Mutex<TransferStats>,
    outcome: Mutex<Option<OpOutcome>>,
    cancel: AtomicBool,
    cancellable: AtomicBool,
    pub timeout_secs: u16,
}

impl ComponentProgress {
    pub(crate) fn new(stage: &'static str, cancellable: bool, timeout_secs: u16) -> Self {
        Self {
            stage: Mutex::new(stage),
            stats: Mutex::new(TransferStats::default()),
            outcome: Mutex::new(None),
            cancel: AtomicBool::new(false),
            cancellable: AtomicBool::new(cancellable),
            timeout_secs,
        }
    }

    pub(crate) fn stage(&self) -> &'static str {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn set_stage(&self, stage: &'static str, cancellable: bool) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = stage;
        self.cancellable.store(cancellable, Ordering::Release);
        if matches!(stage, "download" | "check_update") {
            *self.stats.lock().unwrap_or_else(|e| e.into_inner()) = TransferStats::default();
        }
    }

    pub(crate) fn stats(&self) -> TransferStats {
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_stats(&self, downloaded: u64, total: Option<u64>, speed_bps: u64) {
        let mut s = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        s.downloaded = downloaded;
        s.total = total;
        s.speed_bps = speed_bps;
    }

    pub(crate) fn is_cancellable(&self) -> bool {
        self.cancellable.load(Ordering::Acquire)
    }

    pub(crate) fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    #[cfg(windows)]
    pub(crate) fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    pub(crate) fn set_outcome(&self, outcome: OpOutcome) {
        *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
    }

    pub(crate) fn outcome(&self) -> Option<OpOutcome> {
        self.outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Keep the captured rows local until approval. A plugin may report binding
/// status for a project ID but cannot supply paths or preselect anything.
pub(super) struct SyncScope {
    pub rows: std::sync::Arc<[Value]>,
    pub choices: Option<Vec<ProjectChoice>>,
    pub collapsed_folders: std::collections::HashSet<u64>,
}

/// 项目在对端显示所需的信息，不含目录。
fn listing(prefs: &Settings, p: &crate::model::Project) -> serde_json::Map<String, Value> {
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), json!(p.id));
    obj.insert("name".into(), json!(p.name));
    let mut group = Vec::new();
    let mut cur = p.parent;
    for _ in 0..8 {
        let Some(folder) = cur.and_then(|id| prefs.folder(id)) else {
            break;
        };
        group.push(folder.name.clone());
        cur = folder.parent;
    }
    group.reverse();
    if !group.is_empty() {
        obj.insert("group".into(), json!(group));
    }
    if let Some(tool) = p.default_app().and_then(crate::remote::remote_tool_key) {
        obj.insert("tool".into(), json!(tool));
    }
    if let Some(ref ic) = p.icon {
        obj.insert("icon".into(), json!(ic));
    }
    if let Some(color) = p.color {
        obj.insert("color".into(), json!(color));
    }
    obj
}

/// 已共享项目的最新显示信息，按项目树的顺序。`shared` 以外的项目不会出现。
pub(super) fn shared_listing(prefs: &Settings, shared: &[u64]) -> Vec<Value> {
    crate::tree::picker::ordered(prefs, None, true)
        .into_iter()
        .filter_map(|item| match item.node {
            crate::tree::picker::Node::Project(p) if p.ssh.is_none() && shared.contains(&p.id) => {
                Some(Value::Object(listing(prefs, p)))
            }
            _ => None,
        })
        .collect()
}

/// 从顶层开始的各级目录名称，空为顶层。
pub(crate) fn folder_path(prefs: &Settings, folder: Option<u64>) -> Vec<String> {
    let mut path = Vec::new();
    let mut cur = folder;
    for _ in 0..prefs.folders.len() {
        let Some(folder) = cur.and_then(|id| prefs.folder(id)) else {
            break;
        };
        path.push(folder.name.clone());
        cur = folder.parent;
    }
    path.reverse();
    path
}

/// 已共享的项目，加上它们所在的目录和单独共享的目录，父目录在前。
pub(crate) fn shared_tree(prefs: &Settings, projects: &[u64], folders: &[u64]) -> Value {
    let mut rows = shared_listing(prefs, projects);
    let mut wanted = std::collections::HashSet::new();
    let mut pinned = Vec::new();
    let parents: Vec<_> = projects
        .iter()
        .filter_map(|id| prefs.project(*id)?.parent)
        .collect();
    for id in folders.iter().chain(&parents) {
        let mut cur = Some(*id);
        while let Some(folder) = cur.and_then(|id| prefs.folder(id)) {
            if !wanted.insert(folder.id) {
                break;
            }
            cur = folder.parent;
        }
    }
    for row in &mut rows {
        let Some(p) = row["id"].as_u64().and_then(|id| prefs.project(id)) else {
            continue;
        };
        if p.parent.is_some() {
            row["group"] = json!(folder_path(prefs, p.parent));
        }
        if p.pinned {
            pinned.push(p.id);
        }
    }
    let folders: Vec<_> = crate::tree::picker::ordered(prefs, None, false)
        .into_iter()
        .filter_map(|item| match item.node {
            crate::tree::picker::Node::Folder(f) if wanted.contains(&f.id) => Some(json!({
                "id": f.id,
                "path": folder_path(prefs, Some(f.id)),
                "icon": f.icon,
                "color": f.color,
            })),
            _ => None,
        })
        .collect();
    json!({ "projects": rows, "pinned": pinned, "folders": folders })
}

pub(super) struct ProjectChoice {
    pub bound: bool,
    pub available: Option<bool>,
    pub selected: bool,
    pub search: String,
    bytes: usize,
}

impl SyncScope {
    pub(super) fn capture(prefs: &Settings, project: Option<u64>, action: &str) -> Result<Self> {
        ensure!(
            matches!(action, "workspace.sync" | "workspace.all"),
            "Invalid sync action"
        );
        let rows = Exchange::capture(prefs, project, action)
            .projects
            .ok_or_else(|| anyhow::anyhow!("没有可同步的本地项目 / No eligible local projects"))?;
        let Value::Array(rows) = rows else {
            anyhow::bail!("Invalid project list")
        };
        ensure!(
            rows.iter().all(|row| {
                row["path"]
                    .as_str()
                    .is_some_and(|path| super::contributions::label(path, MAX_EXCHANGE_BYTES))
                    && serde_json::to_vec(row)
                        .is_ok_and(|bytes| bytes.len() + 2 <= MAX_EXCHANGE_BYTES)
            }),
            "目录无法安全显示，请检查项目路径 / Check project paths"
        );
        Ok(Self {
            rows: rows.into(),
            choices: None,
            collapsed_folders: std::collections::HashSet::new(),
        })
    }

    pub(super) fn prepare_picker(&mut self, bound: &[u64]) {
        let bound = bound
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        self.choices = Some(
            self.rows
                .iter()
                .map(|row| {
                    let name = row["name"].as_str().unwrap_or_default();
                    let path = row["path"].as_str().unwrap_or_default();
                    ProjectChoice {
                        bound: row["id"].as_u64().is_some_and(|id| bound.contains(&id)),
                        available: None,
                        selected: false,
                        search: format!("{name}\n{path}").to_lowercase(),
                        bytes: serde_json::to_vec(row).map_or(MAX_EXCHANGE_BYTES, |v| v.len()),
                    }
                })
                .collect(),
        );
    }

    pub(super) fn valid_selection(&self) -> bool {
        let Some(choices) = &self.choices else {
            return true;
        };
        // Brackets + comma-separated objects. The protocol limit applies to
        // what the user shares, not to all projects in a large workspace.
        let mut bytes = 1;
        for c in choices.iter().filter(|c| c.selected) {
            bytes += c.bytes + 1;
            if c.available != Some(true) || bytes > MAX_EXCHANGE_BYTES {
                return false;
            }
        }
        bytes > 1
    }

    pub(super) fn into_projects(self) -> Value {
        Value::Array(
            self.rows
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    self.choices.as_ref().is_none_or(|choices| {
                        choices
                            .get(*i)
                            .is_some_and(|c| c.selected && c.available == Some(true))
                    })
                })
                .map(|(_, row)| row.clone())
                .collect(),
        )
    }

    pub(super) fn describe(&self, plugin: &str, lang: Language) -> String {
        if self.choices.is_some() {
            return if lang == Language::Chinese {
                format!(
                    "仅向 {plugin} 分享勾选项目的编号、名称、目录、所属文件夹、默认工具、图标和颜色，之后这些信息有变化会自动同步。已授权设备可访问这些目录和历史；可随时在面板中调整。"
                )
            } else {
                format!(
                    "Share only selected projects with {plugin}: ID, name, path, folder names, default tool, icon and color. Later changes to these details sync automatically. Authorized devices can access these folders and history; you can adjust this anytime."
                )
            };
        }
        let rows = &self.rows;
        let paths = rows
            .iter()
            .filter_map(|row| row["path"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let count = rows.len();
        if lang == Language::Chinese {
            format!(
                "向 {plugin} 分享以下 {count} 个项目的编号、名称、目录、所属文件夹、默认工具、图标和颜色，并在本机 Core 登记和绑定；之后这些信息有变化会自动同步。\n已授权设备可访问这些目录及历史；不会覆盖冲突绑定。\n\n{paths}"
            )
        } else {
            format!(
                "Share {count} projects (ID, name, path, folder names, default tool, icon and color) with {plugin} and bind them on this local Core. Later changes to these details sync automatically.\nAuthorized devices can access these folders and their history. Conflicting bindings will be skipped.\n\n{paths}"
            )
        }
    }

    pub(super) fn matches(&self, prefs: &Settings, project: Option<u64>, action: &str) -> bool {
        self.valid_selection()
            && Exchange::capture(prefs, project, action)
                .projects
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|rows| rows.as_slice() == self.rows.as_ref())
    }
}

pub(super) fn notice(id: &str, lang: Language) -> Option<&'static str> {
    Some(match id {
        "workspace.all" => lang.t(
            "分享所有本地项目的编号、名称、目录、所属文件夹、默认工具、图标和颜色？之后有变化会自动同步，不含文件内容。",
            "Share the ID, name, path, folder names, default tool, icon and color of all local projects? Later changes sync automatically. No file contents.",
        ),
        "workspace.sync" => lang.t(
            "分享当前项目的编号、名称、目录、所属文件夹、默认工具、图标和颜色？之后有变化会自动同步，不含文件内容。",
            "Share this project's ID, name, path, folder names, default tool, icon and color? Later changes sync automatically. No file contents.",
        ),
        "workspace.resume" => lang.t(
            "分享当前项目编号并续聊？未运行的会话将启动 CLI。",
            "Share the current project ID and resume? An inactive session will launch its CLI.",
        ),
        "component.upgrade" => lang.t("从所选 GitHub 来源下载、核验并更新组件，随后独立重启服务？设备会短暂断开，退出应用后服务仍运行。仅允许可信插件和来源。", "Download, verify and update from the selected GitHub source, then restart independently? Devices briefly disconnect. Service stays online after exit. Trusted plugins and sources only."),
        "component.check" => lang.t("允许插件通过 GitHub 检查组件更新？", "Allow the plugin to check GitHub for updates?"),
        "component.install" => lang.t("允许插件从所选来源下载、核验并安装本机组件？仅使用可信来源。", "Download, verify and install from the selected source? Trusted sources only."),
        "component.update" => lang.t("允许插件从所选来源更新已停止的本机组件？保留数据。仅使用可信来源。", "Update the stopped component from the selected source and keep data? Trusted sources only."),
        "component.uninstall" => lang.t("允许插件卸载本机组件并移除相关启动项和 PATH 入口？保留配置与数据。", "Allow the plugin to remove the component, its startup and PATH entries, keeping configuration and data?"),
        "component.start" => lang.t(
            "允许插件以当前账户独立启动服务？沿用已有监听，退出应用后仍运行。仅允许可信插件。",
            "Run this plugin independently as you? Service stays online after exit. Only allow trusted plugins.",
        ),
        "component.stop" => lang.t(
            "本机服务将停止，已连接的设备会断开连接。",
            "The local service will stop and connected devices will disconnect.",
        ),
        "component.restart" | "component.listen" => lang.t(
            "允许插件以当前账户独立重启服务？设备将短暂断开，退出应用后仍运行。仅允许可信插件。",
            "Restart independently as you? Devices briefly disconnect. Service stays online after exit. Trusted plugins only.",
        ),
        _ => return None,
    })
}
pub(super) struct Exchange {
    pub progress: Option<Arc<ComponentProgress>>,
    pub timeout_secs: u16,
    #[cfg(windows)]
    pub proxy: crate::connections::MarketProxy,
    selected_projects: bool,
    pub projects: Option<Value>,
}

impl Default for Exchange {
    fn default() -> Self {
        Self {
            progress: None,
            timeout_secs: DEFAULT_COMPONENT_DOWNLOAD_TIMEOUT,
            #[cfg(windows)]
            proxy: Default::default(),
            selected_projects: false,
            projects: None,
        }
    }
}
impl Exchange {
    pub(super) fn approved_projects(rows: Value) -> Self {
        Self {
            projects: Some(rows),
            selected_projects: true,
            ..Self::default()
        }
    }

    pub fn capture(prefs: &Settings, project: Option<u64>, action: &str) -> Self {
        let mut result = Self {
            timeout_secs: prefs.appearance.general.component_download_timeout.clamp(
                MIN_COMPONENT_DOWNLOAD_TIMEOUT,
                MAX_COMPONENT_DOWNLOAD_TIMEOUT,
            ),
            #[cfg(windows)]
            proxy: if matches!(
                action,
                "component.install" | "component.update" | "component.check" | "component.upgrade"
            ) {
                prefs.connections.market_proxy()
            } else {
                Default::default()
            },
            ..Default::default()
        };
        let mut rows = vec![];
        let mut seen = std::collections::HashSet::new();
        let mut push_project = |p: &crate::model::Project| {
            if p.ssh.is_some() || !(Some(p.id) == project || action == "workspace.all") {
                return;
            }
            if !seen.insert(p.id) {
                return;
            }
            if action == "workspace.resume" {
                rows.push(json!({"id":p.id}));
            } else if matches!(action, "workspace.sync" | "workspace.all")
                && let Some(path) = p.path.to_str()
            {
                let mut obj = listing(prefs, p);
                obj.insert("path".into(), json!(path));
                rows.push(Value::Object(obj));
            }
        };
        for item in crate::tree::picker::ordered(prefs, None, true) {
            if let crate::tree::picker::Node::Project(p) = item.node {
                push_project(p);
            }
        }
        for p in &prefs.projects {
            push_project(p);
        }
        if !rows.is_empty() {
            result.projects = Some(Value::Array(rows))
        }
        result
    }
}

pub(super) fn authorize(
    m: &super::Manifest,
    action: &str,
    confirmed: bool,
    exchange: &mut Exchange,
    params: &mut Value,
) -> Result<bool> {
    if notice(action, Language::Chinese).is_none() {
        return Ok(false);
    }
    ensure!(confirmed, "必须确认操作 / Confirm the action first");
    if action.starts_with("workspace.") {
        ensure!(m.requests(PROJECTS), "Missing workspace.projects.v1");
        let rows = exchange
            .projects
            .take()
            .ok_or_else(|| anyhow::anyhow!("请选择本地项目 / Select a local project"))?;
        if action == "workspace.all" && m.requests(SELECTION) {
            ensure!(
                exchange.selected_projects && rows.as_array().is_some_and(|v| !v.is_empty()),
                "请勾选同步项目 / Select projects to sync"
            );
        }
        ensure!(
            serde_json::to_vec(&rows)?.len() <= MAX_EXCHANGE_BYTES,
            "项目过多，请单独同步 / Too many projects; sync individually"
        );
        params["exchange"] = rows;
        return Ok(false);
    }
    if matches!(
        action,
        "component.check"
            | "component.install"
            | "component.update"
            | "component.uninstall"
            | "component.upgrade"
    ) {
        if action == "component.upgrade" {
            ensure!(
                m.requests(UPGRADE) && m.requires.iter().any(|cap| cap == MANAGED),
                "Missing upgrade or service capability"
            );
        }
        ensure!(
            cfg!(windows) && m.requires.iter().any(|cap| cap == PACKAGE),
            "请升级插件后管理组件 / Update the plugin to manage packages"
        );
        if action == "component.uninstall"
            && let Some(progress) = &exchange.progress
        {
            progress.set_stage("uninstall", false);
        }
        params["component"] = json!(true);
        return Ok(true);
    }
    ensure!(
        cfg!(windows) && m.requires.iter().any(|cap| cap == MANAGED),
        "请升级插件后管理服务 / Update the plugin to manage services"
    );
    let stage = match action {
        "component.start" => "start",
        "component.stop" => "stop",
        "component.restart" | "component.listen" => "restart",
        _ => anyhow::bail!("Unknown service action"),
    };
    if let Some(progress) = &exchange.progress {
        progress.set_stage(stage, false);
    }
    params["component"] = json!(true);
    // Stopping needs no independent worker.
    Ok(action != "component.stop")
}

pub(super) fn manage(
    process: &mut super::runtime::Process,
    action: &str,
    exchange: &Exchange,
    reply: Value,
) -> Result<Value> {
    #[cfg(windows)]
    if matches!(
        action,
        "component.check"
            | "component.install"
            | "component.update"
            | "component.uninstall"
            | "component.upgrade"
    ) {
        // The only upgrade continuation is a fresh ticket AFTER a successful asset transfer.
        if reply["service"] != "githubRelease" {
            ensure!(
                reply["service"] != "componentV2",
                "Unexpected service ticket"
            );
            return Ok(reply);
        }
        ensure!(action != "component.uninstall", "Unexpected download");
        let check = action == "component.check";
        if let Some(progress) = &exchange.progress {
            progress.set_stage(if check { "check_update" } else { "download" }, true);
        }
        let fallback_cancel = AtomicBool::new(false);
        let cancel = exchange
            .progress
            .as_deref()
            .map(ComponentProgress::cancel_flag)
            .unwrap_or(&fallback_cancel);
        let on_progress = |downloaded: u64, total: Option<u64>, speed_bps: u64| {
            if let Some(progress) = &exchange.progress {
                progress.set_stats(downloaded, total, speed_bps);
            }
        };
        let download = crate::platform::github_release::fetch(
            &exchange.proxy,
            action,
            reply,
            crate::platform::github_release::FetchOptions {
                timeout_secs: exchange.timeout_secs,
                cancel,
                on_progress: &on_progress,
            },
        );
        // Drop the host-owned file only after the synchronous callback finishes.
        let params = match &download {
            Ok(path) => {
                if !check
                    && let Some(progress) = &exchange.progress
                {
                    progress.set_stage(
                        if action == "component.install" {
                            "install"
                        } else {
                            "update"
                        },
                        false,
                    );
                }
                json!({"path":path.to_str().context("Invalid temporary path")?})
            }
            Err(err) => {
                if let Some(progress) = &exchange.progress {
                    progress.set_stage("check", false);
                    let outcome = match err {
                        crate::platform::github_release::FetchError::Cancelled => {
                            OpOutcome::Cancelled
                        }
                        _ => OpOutcome::Failed(err.to_string()),
                    };
                    progress.set_outcome(outcome);
                }
                json!({"error":err.to_string()})
            }
        };
        let response = process.invoke("releaseFile", params, None)?;
        if response["service"] == "componentV2" {
            ensure!(
                action == "component.upgrade" && download.is_ok(),
                "Unexpected restart"
            );
            if let Some(progress) = &exchange.progress {
                progress.set_stage("restart", false);
            }
        }
        return Ok(response);
    }
    #[cfg(not(windows))]
    let _ = (process, action, exchange, &reply);
    Ok(reply)
}

#[test]
fn reserved_actions_require_manifest_and_explicit_button_grant() {
    let mut m: super::Manifest = serde_json::from_value(json!({
        "id":"demo.panel","name":"Demo","type":"native","version":"1.0.0",
        "target":"windows-x64","apiVersion":1,"entry":"bin/plugin.exe",
        "files":{},"permissions":[]
    }))
    .unwrap();
    let mut params = json!({});
    let grants = || Exchange {
        projects: Some(json!([{"id":1}])),
        ..Default::default()
    };
    assert!(authorize(&m, "workspace.sync", true, &mut grants(), &mut params).is_err());
    m.requires = vec![PROJECTS.into(), "runtime.component.v1".into()];
    assert!(authorize(&m, "workspace.sync", false, &mut grants(), &mut params).is_err());
    assert!(authorize(&m, "component.restart", true, &mut grants(), &mut params).is_err());
    #[cfg(windows)]
    {
        let mut service = m.clone();
        service.requires = vec![
            MANAGED.into(),
            super::capabilities::PANEL.into(),
            super::services::CAPABILITY.into(),
        ];
        service.validate_declarations().unwrap();
        let mut upgrade = service.clone();
        let approved = |m: &super::Manifest, confirm| {
            authorize(
                m,
                "component.upgrade",
                confirm,
                &mut grants(),
                &mut json!({}),
            )
            .is_ok()
        };
        upgrade.optional.push(UPGRADE.into());
        assert!(!approved(&upgrade, true));
        upgrade.requires.push(PACKAGE.into());
        assert!(!approved(&upgrade, false));
        assert!(approved(&upgrade, true));
        upgrade.optional.clear();
        assert!(!approved(&upgrade, true));
        upgrade.optional.push(UPGRADE.into());
        upgrade.requires.retain(|c| c != MANAGED);
        assert!(!approved(&upgrade, true));
        for id in [
            "component.start",
            "component.stop",
            "component.restart",
            "component.listen",
        ] {
            let mut frame = json!({});
            assert!(authorize(&service, id, false, &mut grants(), &mut frame).is_err());
            assert_eq!(
                authorize(&service, id, true, &mut grants(), &mut frame).unwrap(),
                id != "component.stop"
            );
            assert_eq!(frame, json!({"component":true}));
        }
        assert!(
            authorize(
                &service,
                "component.install",
                true,
                &mut grants(),
                &mut json!({})
            )
            .is_err()
        );
    }
    assert_eq!(params, json!({}));
    assert!(!authorize(&m, "workspace.sync", true, &mut grants(), &mut params).unwrap());
    assert_eq!(params, json!({"exchange":[{"id":1}]}));
    m.requires.push(SELECTION.into());
    let mut request = json!({});
    assert!(authorize(&m, "workspace.all", true, &mut grants(), &mut request).is_err());
    let mut approved = Exchange::approved_projects(json!([{"id":13}]));
    assert!(authorize(&m, "workspace.all", true, &mut approved, &mut request).is_ok());
    assert_eq!(request, json!({"exchange":[{"id":13}]}));
    assert!(authorize(&m, "workspace.all", true, &mut approved, &mut request).is_err());
    m.requires.pop();
    assert!(!super::capabilities::supports("provider.import.v1"));
    for id in [
        "workspace.import.codex",
        "workspace.route",
        "workspace.route.claude",
    ] {
        let mut request = json!({});
        assert!(!authorize(&m, id, true, &mut grants(), &mut request).unwrap());
        assert_eq!(request, json!({}));
    }
    for id in [
        "component.install",
        "component.update",
        "component.uninstall",
        "component.check",
    ] {
        let mut request = json!({});
        assert!(authorize(&m, id, true, &mut grants(), &mut request).is_err());
        #[cfg(windows)]
        {
            let mut trusted = m.clone();
            trusted.requires.push(PACKAGE.into());
            assert!(authorize(&trusted, id, false, &mut grants(), &mut request).is_err());
            assert!(
                authorize(
                    &trusted,
                    "component.start",
                    true,
                    &mut grants(),
                    &mut request
                )
                .is_err()
            );
            assert!(authorize(&trusted, id, true, &mut grants(), &mut request).unwrap());
            assert_eq!(request, json!({"component":true}));
        }
    }
}

#[test]
fn project_exchange_never_serializes_launch_secrets() {
    let mut prefs = Settings::default();
    let mut project: crate::model::Project = serde_json::from_value(json!({
        "id":12,"name":"demo","path":"local","codex":22,"env":"SECRET","startup_cmd":"SECRET"
    }))
    .unwrap();
    prefs.projects = vec![project.clone()];
    project.id = 13;
    project.codex = Some(23);
    prefs.projects.push(project.clone());
    project.id = 14;
    project.ssh = Some("hidden".into());
    prefs.projects.push(project);
    let snapshot = Exchange::capture(&prefs, Some(13), "workspace.sync");
    let rows = snapshot.projects.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(!rows.to_string().contains("SECRET"));
    assert!(rows[0].get("codex").is_none());
    let route = Exchange::capture(&prefs, Some(13), "workspace.resume")
        .projects
        .unwrap();
    assert_eq!(route, json!([{"id":13}]));
    assert_eq!(
        Exchange::capture(&prefs, None, "workspace.all")
            .projects
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        Exchange::capture(&prefs, Some(12), "workspace.route")
            .projects
            .is_none()
    );
    // 自动同步只带已共享的项目，且不带目录。
    prefs.order = vec![12, 13, 14];
    let listed = shared_listing(&prefs, &[13, 14, 999]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], 13);
    assert!(listed[0].get("path").is_none());
    let scope = SyncScope::capture(&prefs, Some(13), "workspace.all").unwrap();
    let warning = scope.describe("demo", Language::Chinese);
    assert!(
        warning.contains("2 个项目") && warning.contains("local") && !warning.contains("SECRET")
    );
    assert!(scope.matches(&prefs, Some(13), "workspace.all"));
    assert!(!scope.matches(&prefs, Some(13), "workspace.sync"));
    prefs.projects[0].path = "other".into();
    assert!(!scope.matches(&prefs, Some(13), "workspace.all"));
    prefs.projects[0].path = "hidden\nother".into();
    assert!(SyncScope::capture(&prefs, Some(13), "workspace.all").is_err());
    prefs.projects[0].path = "x".repeat(MAX_EXCHANGE_BYTES).into();
    assert!(SyncScope::capture(&prefs, Some(13), "workspace.all").is_err());
}
