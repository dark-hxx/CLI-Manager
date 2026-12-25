//! The host supplies the consent text, never the plugin. A poll or control
//! with the same id cannot exercise a button grant.
use super::capabilities::{MANAGED, PROJECTS};
use crate::model::{Language, Settings, Tool};
#[cfg(windows)]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde_json::{Value, json};

const MAX_EXCHANGE_BYTES: usize = 60 * 1024;

/// The exact, non-secret rows approved by the user. Never take paths from plugin text.
pub(super) struct SyncScope(Vec<Value>);

impl SyncScope {
    pub(super) fn capture(prefs: &Settings, project: Option<u64>, action: &str) -> Result<Self> {
        ensure!(
            matches!(action, "workspace.sync" | "workspace.all"),
            "Invalid sync action"
        );
        let rows = Exchange::capture(prefs, project, Some(action))
            .projects
            .ok_or_else(|| anyhow::anyhow!("没有可同步的本地项目 / No eligible local projects"))?;
        ensure!(
            serde_json::to_vec(&rows)?.len() <= MAX_EXCHANGE_BYTES,
            "项目过多，请单独同步 / Too many projects; sync individually"
        );
        let Value::Array(rows) = rows else {
            anyhow::bail!("Invalid project list")
        };
        ensure!(
            rows.iter().all(|row| {
                row["path"]
                    .as_str()
                    .is_some_and(|path| super::contributions::label(path, MAX_EXCHANGE_BYTES))
            }),
            "目录无法安全显示，请检查项目路径 / Check project paths"
        );
        Ok(Self(rows))
    }

    pub(super) fn describe(&self, plugin: &str, lang: Language) -> String {
        let rows = &self.0;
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
        Exchange::capture(prefs, project, Some(action))
            .projects
            .as_ref()
            .and_then(Value::as_array)
            == Some(&self.0)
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
        "component.check" => lang.t("连接官方发布源检查内核更新？", "Check the official release source?"),
        "component.install" => lang.t("下载并安装已核验的本机内核？不会自动启动。", "Download and install the verified local Core without starting it?"),
        "component.update" => lang.t("升级已停止的本机内核？保留数据。", "Upgrade the stopped local Core, preserving data?"),
        "component.uninstall" => lang.t("卸载本机内核、移除自启动和 PATH 入口？保留配置与数据。", "Remove Core, its startup task and PATH entry? Keep configuration and data."),
        "component.start" => lang.t(
            "启动本机服务？将沿用已有网络监听。",
            "Start local service with existing network access?",
        ),
        "component.stop" => lang.t(
            "停止本机服务并断开设备？",
            "Stop local service and disconnect devices?",
        ),
        "component.restart" | "component.listen" => lang.t(
            "重启本机服务？所有设备将短暂断开。",
            "Restart local service? All devices will disconnect.",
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
    pub projects: Option<Value>,
    pub routes: Option<[Option<u64>; 2]>,
}
impl Exchange {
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
            let route = |tool| p.provider(tool).or_else(|| prefs.default_provider(tool));
            if Some(p.id) == project {
                result.routes = Some([route(Tool::Codex), route(Tool::Claude)]);
            }
            if matches!(action, Some("workspace.route" | "workspace.resume")) {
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
            cfg!(windows) && m.id == "fardock.tap-code" && m.requests(super::capabilities::IMPORT),
            "未批准配置导入 / Profile import not approved"
        );
        return Ok(true);
    }
    if action.starts_with("workspace.") {
        ensure!(m.requests(PROJECTS), "Missing workspace.projects.v1");
        let rows = exchange
            .projects
            .take()
            .ok_or_else(|| anyhow::anyhow!("请选择本地项目 / Select a local project"))?;
        ensure!(
            serde_json::to_vec(&rows)?.len() <= MAX_EXCHANGE_BYTES,
            "项目过多，请单独同步 / Too many projects; sync individually"
        );
        params["exchange"] = rows;
        return Ok(false);
    }
    ensure!(
        m.requests(MANAGED) && cfg!(windows) && m.id == "fardock.tap-code",
        "未批准此服务 / Component not approved"
    );
    params["component"] = json!(true);
    Ok(true)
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
        let result = exchange
            .import
            .context("请选择本地项目 / Select a local project")
            .flatten()
            .and_then(|import| {
                let provider = import.provider_id();
                let profile = import.execute(reply["request"].take())?;
                Ok(json!({"profile":profile,"provider":provider}))
            });
        let params = result.unwrap_or_else(|e| json!({"error":e.to_string()}));
        return process.invoke("profileResult", params, None);
    }
    let progress = exchange.progress;
    if reply != json!({"service":"managed"}) {
        return Ok(reply);
    }
    #[cfg(windows)]
    {
        let report = |stage| {
            if let Some(tx) = &progress {
                let _ = tx.send(stage);
            }
        };
        if action == "component.check" {
            report("check_update");
            let message = crate::platform::component::check_update(&exchange.proxy)
                .unwrap_or_else(|e| format!("检查失败 / Check failed: {e}"));
            return process.invoke("componentStatus", json!({"status":message}), None);
        }
        let result = crate::platform::component::execute(action, &report, &exchange.proxy);
        let failed = result.is_err();
        if matches!(
            action,
            "component.start" | "component.stop" | "component.restart" | "component.listen"
        ) {
            report(if failed { "recover" } else { "verify" });
        }
        let callback = |p: &mut super::runtime::Process, r: Result<()>| {
            p.invoke(
                "componentResult",
                json!({"error":r.err().map(|e| e.to_string())}),
                None,
            )
        };
        reply = callback(process, result)?;
        if failed
            && matches!(action, "component.listen" | "component.restart")
            && reply == json!({"service":"recover"})
        {
            reply = callback(
                process,
                crate::platform::component::execute(
                    "component.start",
                    &|_| report("recover"),
                    &exchange.proxy,
                ),
            )?;
        }
        Ok(reply)
    }
    #[cfg(not(windows))]
    {
        let _ = (process, action, progress, &mut reply);
        anyhow::bail!("Component unavailable")
    }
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
    m.requires = vec![PROJECTS.into(), MANAGED.into()];
    assert!(authorize(&m, "workspace.sync", false, &mut grants(), &mut params).is_err());
    assert!(authorize(&m, "component.restart", true, &mut grants(), &mut params).is_err());
    assert_eq!(params, json!({}));
    assert!(!authorize(&m, "workspace.sync", true, &mut grants(), &mut params).unwrap());
    assert_eq!(params, json!({"exchange":[{"id":1}]}));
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
