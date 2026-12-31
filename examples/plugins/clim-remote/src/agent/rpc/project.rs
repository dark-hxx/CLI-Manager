//! `project.*`：新增、编辑、克隆、移动、移除被控端的项目与目录。
//!
//! 命令行运行的被控端直接改插件自己的 `projects.json`；由桌面版带起时项目树归宿主管，
//! 见 `desktop`。
mod browse;
mod desktop;

use super::{Access, Caller, Reply, str_param};
use crate::agent::{
    AgentState,
    projects::{
        ProjectStore, detect_available_tools,
        edit::{CLIS, FolderPatch, Patch},
        rules,
    },
};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::sync::{Arc, MutexGuard, atomic::Ordering};

pub(super) fn access(method: &str) -> Option<Access> {
    match method {
        "project.options"
        | "project.get"
        | "project.create"
        | "project.update"
        | "project.remove"
        | "project.folder.create"
        | "project.folder.update"
        | "project.folder.remove"
        | "project.browse"
        | "project.mkdir" => Some(Access::Control),
        _ => None,
    }
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    mut params: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    let reason = refusal(state);
    if method == "project.options" {
        return Ok(json!({ "options": options(reason) }).into());
    }
    match reason {
        None => {}
        Some("not_authorized") => {
            return Err(rules::refused(
                "对方尚未允许远程编辑项目",
                "Remote project editing is off on the remote computer",
            ));
        }
        Some(_) => {
            return Err(RpcError::new(
                ErrorCode::Unsupported,
                "the remote FarDock does not support editing projects remotely",
            ));
        }
    }
    if state.desktop.load(Ordering::Acquire)
        && !matches!(method, "project.browse" | "project.mkdir")
    {
        return desktop::call(state, method, params).map(Reply::from);
    }
    let result = match method {
        "project.get" => {
            let store = store(state);
            let project = store
                .find(str_param(&params, "remoteProjectId")?)
                .ok_or_else(not_found)?;
            let project = store.view(project);
            drop(store);
            return Ok(json!({ "project": project, "options": options(None) }).into());
        }
        "project.browse" => return browse::list(caller, &params).map(Reply::from),
        "project.mkdir" => return browse::create(&params).map(Reply::from),
        "project.create" => {
            let patch = Patch::parse(params["project"].take())?;
            let mut store = store(state);
            let project = store.create(patch, params["cloneOf"].as_str())?;
            json!({ "project": store.view(&project) })
        }
        "project.update" => {
            let id = str_param(&params, "remoteProjectId")?.to_owned();
            let revision = str_param(&params, "revision")?.to_owned();
            let patch = Patch::parse(params["patch"].take())?;
            let running = running(state, &id);
            let mut store = store(state);
            if running && store.find(&id).is_some_and(|p| patch.moves(p)) {
                return Err(rules::refused(
                    "这个项目还有运行中的终端，结束后才能更改目录",
                    "Close this project's running terminals before changing its folder",
                ));
            }
            let project = store.update(&id, &revision, patch)?;
            json!({ "project": store.view(&project) })
        }
        "project.remove" => {
            let id = str_param(&params, "remoteProjectId")?;
            if running(state, id) {
                return Err(rules::refused(
                    "这个项目还有运行中的终端，结束后才能移除",
                    "Close this project's running terminals before removing it",
                ));
            }
            store(state).remove_entry(id)?;
            json!({})
        }
        "project.folder.create" => {
            let path = folder_path(&params)?;
            let look = json!({ "icon": params["icon"], "color": params["color"] });
            store(state).create_folder(path, FolderPatch::parse(&look)?)?;
            json!({})
        }
        "project.folder.update" => {
            let path = folder_path(&params)?;
            let patch = FolderPatch::parse(&params["patch"])?;
            store(state).update_folder(&path, patch)?;
            json!({})
        }
        "project.folder.remove" => {
            store(state).remove_folder(&folder_path(&params)?)?;
            json!({})
        }
        _ => unreachable!("{method} has no access rule"),
    };
    state.announce_projects();
    Ok(result.into())
}

fn store(state: &AgentState) -> MutexGuard<'_, ProjectStore> {
    state.projects.lock().unwrap_or_else(|e| e.into_inner())
}

fn not_found() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "project not found")
}

fn folder_path(params: &Value) -> Result<Vec<String>, RpcError> {
    params["path"]
        .as_array()
        .filter(|path| !path.is_empty())
        .and_then(|path| path.iter().map(|n| n.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| RpcError::new(ErrorCode::Internal, "missing path"))
}

fn running(state: &AgentState, id: &str) -> bool {
    state
        .ptys
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .list()
        .iter()
        .any(|s| s.remote_project_id == id)
}

/// 现在不能改项目的原因编号。
fn refusal(state: &AgentState) -> Option<&'static str> {
    if !state.desktop.load(Ordering::Acquire) {
        return None;
    }
    if !state.host.supported() {
        return Some("host_outdated");
    }
    match state.host.call("check", json!({})) {
        Ok(_) => None,
        Err(e) if e.code == ErrorCode::Unauthorized as i32 => Some("not_authorized"),
        Err(_) => Some("host_outdated"),
    }
}

fn options(reason: Option<&str>) -> Value {
    let found = detect_available_tools();
    let tools: Vec<_> = CLIS
        .iter()
        .map(|(id, label)| {
            let installed = found.iter().any(|t| t.id == *id);
            json!({ "id": id, "label": label, "installed": installed })
        })
        .collect();
    let shells: Vec<_> = found
        .iter()
        .filter(|t| !t.is_cli)
        .map(|t| json!({ "id": t.id, "label": t.label }))
        .collect();
    json!({
        "writable": reason.is_none(),
        "reason": reason,
        "tools": tools,
        "shells": shells,
        "providers": { "codex": [], "claude": [] },
        // 供应商与代理设置还不能远程修改。
        "supports": ["startupCmd", "env", "pinned"],
    })
}

#[cfg(test)]
mod tests;
