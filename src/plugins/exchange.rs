//! The host supplies the consent text, never the plugin. A poll or control
//! with the same id cannot exercise a button grant.
use super::capabilities::{MANAGED, PACKAGE, PROJECTS, SELECTION};
use crate::model::{Language, Settings, Tool};
#[cfg(windows)]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde_json::{Value, json};

const MAX_EXCHANGE_BYTES: usize = 60 * 1024;

/// Keep the captured rows local until approval. A plugin may report binding
/// status for a project ID but cannot supply paths or preselect anything.
pub(super) struct SyncScope {
    pub rows: std::sync::Arc<[Value]>,
    pub choices: Option<Vec<ProjectChoice>>,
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
        let rows = Exchange::capture(prefs, project, Some(action))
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
                    "仅向 {plugin} 分享勾选项目的编号、名称和目录，并在本机 Core 登记和绑定。已授权设备可访问这些目录和历史；跳过已有冲突。"
                )
            } else {
                format!(
                    "Share only selected IDs, names and paths with {plugin} and bind them on this Core. Authorized devices can access these folders and history. Conflicts are skipped."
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
                "向 {plugin} 分享以下 {count} 个项目的编号、名称和目录，并在本机 Core 登记和绑定。\n已授权设备可访问这些目录及历史；不会覆盖冲突绑定。\n\n{paths}"
            )
        } else {
            format!(
                "Share {count} project IDs, names and paths with {plugin} and bind them on this local Core.\nAuthorized devices can access these folders and their history. Conflicting bindings will be skipped.\n\n{paths}"
            )
        }
    }

    pub(super) fn matches(&self, prefs: &Settings, project: Option<u64>, action: &str) -> bool {
        self.valid_selection()
            && Exchange::capture(prefs, project, Some(action))
                .projects
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|rows| rows.as_slice() == self.rows.as_ref())
    }
}

pub(super) fn notice(id: &str, lang: Language) -> Option<&'static str> {
    Some(match id {
        "workspace.all" => lang.t(
            "分享所有本地项目的编号、名称和目录？不含文件内容。",
            "Share all local project IDs, names and paths? No file contents.",
        ),
        "workspace.sync" => lang.t(
            "分享当前项目的编号、名称和目录？不含文件内容。",
            "Share this project ID, name and path? No file contents.",
        ),
        "workspace.route.codex" | "workspace.route.claude" => lang.t(
            "分享此工具当前的本地供应商编号和名称，关联所选配置并启用跟随？同一供应商的旧关联将被替换，不传密钥。",
            "Share this tool’s local provider ID and name, replace its mapping and follow it? No keys are shared.",
        ),
        "workspace.route" => lang.t(
            "分享当前项目供应商编号和名称？不含密钥。",
            "Share this project's provider IDs and names? No keys.",
        ),
        "workspace.resume" => lang.t(
            "核对项目供应商编号并续聊？未运行的会话将启动 CLI。",
            "Check provider IDs and resume? An inactive session will launch its CLI.",
        ),
        "workspace.import.codex" | "workspace.import.claude" => lang.t(
            "复制此供应商配置和当前密钥到本机 Core？将持久保存为新 Profile，授权设备可能读取。",
            "Copy settings and active key to a new local Core profile? Paired devices may read saved credentials.",
        ),
        "component.check" => lang.t("允许插件通过 GitHub 检查组件更新？", "Allow the plugin to check GitHub for updates?"),
        "component.install" => lang.t("允许插件从 GitHub 下载、核验并安装本机组件？", "Allow the plugin to download, verify and install the local component from GitHub?"),
        "component.update" => lang.t("允许插件从 GitHub 更新已停止的本机组件？保留数据。", "Allow the plugin to update the stopped component from GitHub, keeping data?"),
        "component.uninstall" => lang.t("允许插件卸载本机组件并移除相关启动项和 PATH 入口？保留配置与数据。", "Allow the plugin to remove the component, its startup and PATH entries, keeping configuration and data?"),
        "component.start" => lang.t(
            "允许插件以当前账户独立启动服务？沿用已有监听，退出应用后仍运行。仅允许可信插件。",
            "Run this plugin independently as you? Service stays online after exit. Only allow trusted plugins.",
        ),
        "component.stop" => lang.t(
            "停止本机服务并断开设备？",
            "Stop local service and disconnect devices?",
        ),
        "component.restart" | "component.listen" => lang.t(
            "允许插件以当前账户独立重启服务？设备将短暂断开，退出应用后仍运行。仅允许可信插件。",
            "Restart independently as you? Devices briefly disconnect. Service stays online after exit. Trusted plugins only.",
        ),
        _ => return None,
    })
}
#[derive(Default)]
pub(super) struct Exchange {
    pub progress: Option<std::sync::mpsc::Sender<&'static str>>,
    #[cfg(windows)]
    pub proxy: crate::connections::MarketProxy,
    #[cfg(windows)]
    pub import: Option<Result<super::profile_import::Import>>,
    #[cfg(windows)]
    imports: Vec<super::profile_import::Import>,
    #[cfg(windows)]
    target: Option<&'static super::profile_import::Target>,
    selected_projects: bool,
    pub projects: Option<Value>,
    pub routes: Option<[Option<u64>; 2]>,
}
impl Exchange {
    pub(super) fn approved_projects(rows: Value) -> Self {
        Self {
            projects: Some(rows),
            selected_projects: true,
            ..Self::default()
        }
    }

    #[cfg(windows)]
    pub(super) fn approved_imports(prefs: &Settings, action: &str, ids: Vec<u64>) -> Result<Self> {
        use super::profile_import::{Import, PROFILE_LIMIT};
        let tool = match action {
            "workspace.import.codex" => Tool::Codex,
            "workspace.import.claude" => Tool::Claude,
            _ => anyhow::bail!("Invalid import action"),
        };
        ensure!(
            (1..=PROFILE_LIMIT).contains(&ids.len())
                && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len(),
            "Invalid provider selection"
        );
        let imports = ids
            .into_iter()
            .map(|id| Import::capture_selected(prefs, tool, id))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            imports,
            ..Self::default()
        })
    }

    pub fn capture(prefs: &Settings, project: Option<u64>, action: Option<&str>) -> Self {
        let mut result = Self {
            #[cfg(windows)]
            proxy: if matches!(
                action,
                Some("component.install" | "component.update" | "component.check")
            ) {
                prefs.connections.market_proxy()
            } else {
                Default::default()
            },
            ..Default::default()
        };
        #[cfg(windows)]
        if let Some(id) = project
            && let Some(kind) = action.and_then(|s| s.strip_prefix("workspace.import."))
        {
            let tool = match kind {
                "codex" => crate::model::Tool::Codex,
                "claude" => crate::model::Tool::Claude,
                _ => return result,
            };
            result.import = Some(super::profile_import::Import::capture(prefs, id, tool));
        }
        let mut rows = vec![];
        for p in prefs.projects.iter().filter(|p| {
            p.ssh.is_none() && (Some(p.id) == project || action == Some("workspace.all"))
        }) {
            let route = |tool| {
                p.provider(tool)
                    .or_else(|| prefs.default_provider(tool))
                    .filter(|id| prefs.provider_enabled(*id))
            };
            if Some(p.id) == project {
                result.routes = Some([route(Tool::Codex), route(Tool::Claude)]);
            }
            if let Some(id @ ("workspace.route.codex" | "workspace.route.claude")) = action {
                let tool = if id.ends_with(".codex") {
                    Tool::Codex
                } else {
                    Tool::Claude
                };
                let Some(provider) = prefs
                    .provider(p, tool)
                    .filter(|v| prefs.can_route(tool, v.id))
                else {
                    continue;
                };
                let mut row = json!({"id":p.id});
                row[tool.command()] = json!({"id":provider.id,"name":provider.name});
                rows.push(row);
            } else if matches!(action, Some("workspace.route" | "workspace.resume")) {
                let reference = |tool| {
                    route(tool).map(|id| {
                        let mut value = json!({"id":id});
                        if action == Some("workspace.route") {
                            value["name"] =
                                json!(prefs.provider(p, tool).map_or("—", |r| r.name.as_str()));
                        }
                        value
                    })
                };
                rows.push(json!({"id":p.id,"codex":reference(Tool::Codex),"claude":reference(Tool::Claude)}));
            } else if matches!(action, Some("workspace.sync" | "workspace.all"))
                && let Some(path) = p.path.to_str()
            {
                rows.push(json!({"id":p.id,"path":path,"name":p.name}));
            }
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
    if action.starts_with("workspace.import.") {
        ensure!(
            cfg!(windows) && m.requests(super::capabilities::IMPORT),
            "未批准配置导入 / Profile import not approved"
        );
        #[cfg(windows)]
        {
            exchange.target = Some(
                super::profile_import::approved(&m.id)
                    .context("未批准的交付目标 / Unapproved provider target")?,
            );
            ensure!(
                m.requests(SELECTION) != exchange.imports.is_empty(),
                "请逐项授权供应商 / Confirm each provider"
            );
        }
        return Ok(true);
    }
    if action.starts_with("workspace.") {
        ensure!(m.requests(PROJECTS), "Missing workspace.projects.v1");
        if action.starts_with("workspace.route.") {
            ensure!(
                exchange.projects.is_some(),
                "项目未配置可用的本地供应商 / No usable local provider for this project"
            );
        }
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
        "component.check" | "component.install" | "component.update" | "component.uninstall"
    ) {
        ensure!(
            cfg!(windows) && m.requires.iter().any(|cap| cap == PACKAGE),
            "请升级插件后管理组件 / Update the plugin to manage packages"
        );
        if action == "component.uninstall"
            && let Some(tx) = &exchange.progress
        {
            let _ = tx.send("uninstall");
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
    if let Some(tx) = &exchange.progress {
        let _ = tx.send(stage);
    }
    params["component"] = json!(true);
    // Stopping needs no independent worker.
    Ok(action != "component.stop")
}

// Each item has its own consent. Stop on the first failure; an ambiguous
// write must not be retried or hide the IDs that were already created.
#[cfg(windows)]
fn import_results<T>(items: Vec<T>, mut create: impl FnMut(T) -> Result<String>) -> Value {
    let mut profiles = vec![];
    let total = items.len();
    for item in items {
        match create(item) {
            Ok(id) => profiles.push(id),
            Err(e) => {
                let message = format!("{} / {total} · {e}", profiles.len());
                return json!({"profiles": profiles,"error":message});
            }
        }
    }
    json!({"profiles": profiles})
}

#[cfg(windows)]
#[test]
fn selected_import_stops_on_uncertain_write_and_does_not_share_sources() {
    let mut calls = vec![];
    let result = import_results(vec![22, 33, 44], |provider| {
        calls.push(provider);
        ensure!(provider == 22, "ambiguous");
        Ok("new-core-id".into())
    });
    assert_eq!(calls, [22, 33]);
    assert_eq!(
        result,
        json!({"profiles":["new-core-id"],"error":"1 / 3 · ambiguous"})
    );
}

pub(super) fn manage(
    process: &mut super::runtime::Process,
    action: &str,
    exchange: Exchange,
    mut reply: Value,
) -> Result<Value> {
    #[cfg(windows)]
    if action.starts_with("workspace.import.") {
        if reply["service"] != "importProfile" {
            return Ok(reply);
        }
        let target = exchange.target.context("Missing approved target")?;
        if !exchange.imports.is_empty() {
            let request = reply["request"].take();
            let params = import_results(exchange.imports, |import| {
                import.execute(request.clone(), target)
            });
            return process.invoke("profileResult", params, None);
        }
        let result = exchange
            .import
            .context("请选择本地项目 / Select a local project")
            .flatten()
            .and_then(|import| {
                let provider = import.provider_id();
                let profile = import.execute(reply["request"].take(), target)?;
                Ok(json!({"profile":profile,"provider":provider}))
            });
        let params = result.unwrap_or_else(|e| json!({"error":e.to_string()}));
        return process.invoke("profileResult", params, None);
    }
    #[cfg(windows)]
    if matches!(
        action,
        "component.check" | "component.install" | "component.update" | "component.uninstall"
    ) {
        // Never route package replies (including legacy Manage) to the service launcher.
        if reply["service"] != "githubRelease" {
            return Ok(reply);
        }
        ensure!(action != "component.uninstall", "Unexpected download");
        let report = |stage| {
            if let Some(tx) = &exchange.progress {
                let _ = tx.send(stage);
            }
        };
        let check = action == "component.check";
        report(if check { "check_update" } else { "download" });
        let download = crate::platform::github_release::fetch(&exchange.proxy, action, reply);
        // Drop the host-owned file only after the synchronous callback finishes.
        let params = match &download {
            Ok(path) => {
                if !check {
                    report(if action == "component.install" {
                        "install"
                    } else {
                        "update"
                    });
                }
                json!({"path":path.to_str().context("Invalid temporary path")?})
            }
            Err(err) => json!({"error":err.to_string()}),
        };
        return process.invoke("releaseFile", params, None);
    }
    #[cfg(not(windows))]
    let _ = (process, action, exchange, &mut reply);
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
    m.requires.push(super::capabilities::IMPORT.into());
    for id in [
        "workspace.import.codex",
        "workspace.import.claude",
        "component.install",
        "component.update",
        "component.uninstall",
        "component.check",
    ] {
        let mut request = json!({});
        assert!(authorize(&m, id, true, &mut grants(), &mut request).is_err());
        let mut trusted = m.clone();
        trusted.id = "fardock.tap-code".into();
        assert!(authorize(&trusted, id, false, &mut grants(), &mut request).is_err());
        #[cfg(windows)]
        {
            if id.starts_with("component.") {
                assert!(authorize(&trusted, id, true, &mut grants(), &mut request).is_err());
                trusted.id = "test.independent".into();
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
            }
            assert!(authorize(&trusted, id, true, &mut grants(), &mut request).unwrap());
            if id.starts_with("workspace.import.") {
                assert_eq!(request, json!({}));
            } else {
                assert_eq!(request, json!({"component":true}));
            }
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
    let snapshot = Exchange::capture(&prefs, Some(13), Some("workspace.sync"));
    assert_eq!(snapshot.routes, Some([Some(23), None]));
    let rows = snapshot.projects.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(!rows.to_string().contains("SECRET"));
    assert!(rows[0].get("codex").is_none());
    let route = Exchange::capture(&prefs, Some(13), Some("workspace.resume"))
        .projects
        .unwrap();
    assert_eq!(route, json!([{"id":13,"codex":{"id":23},"claude":null}]));
    assert_eq!(
        Exchange::capture(&prefs, None, Some("workspace.all"))
            .projects
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(Exchange::capture(&prefs, Some(12), None).projects.is_none());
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
