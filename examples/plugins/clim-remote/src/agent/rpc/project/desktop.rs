//! 由桌面版带起时，改动交给宿主写进真实项目树，再把已共享的部分同步回清单。
use super::{folder_path, not_found, options, running, store};
use crate::agent::{
    AgentState,
    projects::{
        edit::{FolderPatch, Patch},
        host::HostTree,
        rules, strip_win_verbatim,
    },
    rpc::str_param,
};
use clim_plugin_sdk::bridge::RpcError;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn call(
    state: &Arc<AgentState>,
    method: &str,
    params: Value,
) -> Result<Value, RpcError> {
    let mut ask = json!({});
    let mut id = None;
    match method {
        "project.get" | "project.update" | "project.remove" => {
            let remote_id = str_param(&params, "remoteProjectId")?;
            ask["projectId"] = json!(host_id(state, remote_id)?);
            id = Some(remote_id.to_owned());
        }
        "project.create" => {
            if let Some(source) = params["cloneOf"].as_str() {
                ask["cloneOf"] = json!(host_id(state, source)?);
            }
            // 宿主也会校验；先在这里挡下不能共享的目录，免得建好了却共享不过来。
            Patch::parse(params["project"].clone())?;
            shared_target(state, &params["project"]["group"])?;
            ask["project"] = params["project"].clone();
        }
        _ => {
            let look = match method {
                "project.folder.update" => params["patch"].clone(),
                _ => json!({ "icon": params["icon"], "color": params["color"] }),
            };
            FolderPatch::parse(&look)?;
            shared_target(state, &look["parent"])?;
            ask = params.clone();
            ask["path"] = json!(shared_folder(state, method, &folder_path(&params)?)?);
        }
    }
    if method == "project.get" {
        let id = id.unwrap_or_default();
        let project = view(state, &id, &ask["projectId"])?;
        return Ok(json!({ "project": project, "options": options(None) }));
    }
    if method == "project.update" {
        Patch::parse(params["patch"].clone())?;
        shared_target(state, &params["patch"]["group"])?;
        ask["patch"] = params["patch"].clone();
        ask["revision"] = params["revision"].clone();
    }
    if let Some(id) = &id
        && running(state, id)
        && (method == "project.remove" || moves(state, id, &params["patch"]))
    {
        return Err(rules::refused(
            "这个项目还有运行中的终端，结束后才能移除或更改目录",
            "Close this project's running terminals before removing it or changing its folder",
        ));
    }
    let asked = {
        let store = store(state);
        ask["shared"] = json!({
            "projects": store.bound_projects(),
            "folders": store.bound_folders(),
        });
        store.bound_folders()
    };
    let done = state.host.call(method, ask)?;
    let saved = sync(state, method, &mut id, &done, &asked);
    state.announce_projects();
    saved?;
    match id.filter(|_| method != "project.remove") {
        // 改动已经生效，读不到最新内容时只给编号。
        Some(id) => {
            let project = view(state, &id, &done["projectId"]);
            Ok(json!({ "project": project.unwrap_or_else(|_| json!({ "id": id })) }))
        }
        None => Ok(json!({})),
    }
}

/// 宿主改好之后更新清单。
fn sync(
    state: &AgentState,
    method: &str,
    id: &mut Option<String>,
    done: &Value,
    asked: &[u64],
) -> Result<(), RpcError> {
    let mut store = store(state);
    let path = done["path"].as_str().unwrap_or_default();
    match (method, &*id) {
        ("project.create", _) => {
            let host_id = done["projectId"].as_u64().ok_or_else(not_found)?;
            *id = Some(store.adopt(host_id, path)?);
        }
        ("project.update", Some(id)) => store.set_path(id, path)?,
        ("project.remove", Some(id)) => store.remove_entry(id)?,
        _ => {}
    }
    store
        .follow_tree(&HostTree::parse(&done["tree"])?, asked)
        .map(|_| ())
}

/// 只能改动已共享的项目，编号由清单换算，主控端不能指定宿主的编号。
fn host_id(state: &AgentState, id: &str) -> Result<u64, RpcError> {
    store(state)
        .find(id)
        .ok_or_else(not_found)?
        .host_project_id
        .ok_or_else(|| {
            rules::refused(
                "这个项目不在对方的项目树里，请在那台电脑上重新共享",
                "This project is not in the remote project tree; share it again from that computer",
            )
        })
}

/// 同样只能改动对端看得到的目录；新建时检查上一级。
fn shared_folder(
    state: &AgentState,
    method: &str,
    path: &[String],
) -> Result<Vec<String>, RpcError> {
    let known = match method {
        "project.folder.create" => &path[..path.len() - 1],
        _ => path,
    };
    let visible = store(state).remote_folders();
    if !known.is_empty() && !visible.iter().any(|f| f.path == known) {
        return Err(not_found());
    }
    Ok(path.to_vec())
}

/// 移动或新建到的目录也必须已共享，否则能借此探出没有共享的目录。
fn shared_target(state: &AgentState, group: &Value) -> Result<(), RpcError> {
    let Some(path) = group.as_array().filter(|path| !path.is_empty()) else {
        return Ok(());
    };
    let visible = store(state).remote_folders();
    if visible.iter().any(|f| json!(f.path) == json!(path)) {
        return Ok(());
    }
    Err(not_found())
}

fn moves(state: &AgentState, id: &str, patch: &Value) -> bool {
    let Some(path) = patch["path"].as_str() else {
        return false;
    };
    store(state)
        .find(id)
        .is_some_and(|p| strip_win_verbatim(&p.path) != path.trim())
}

fn view(state: &AgentState, id: &str, host_id: &Value) -> Result<Value, RpcError> {
    let mut reply = state
        .host
        .call("project.get", json!({ "projectId": host_id }))?;
    let mut project = reply["project"].take();
    project["id"] = json!(id);
    Ok(project)
}
