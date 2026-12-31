//! `telemetry.*`：远程对话与终端输入框要用的只读信息。
use super::{Access, Caller, Reply, git, str_param};
use crate::agent::{AgentState, helpers};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn access(method: &str) -> Option<Access> {
    matches!(
        method,
        "telemetry.git_branch"
            | "telemetry.mention_paths"
            | "telemetry.read_cli_history"
            | "telemetry.read_model_catalog"
    )
    .then_some(Access::View)
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    params: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    let limit = |default| params["limit"].as_u64().unwrap_or(default) as usize;
    let result = match method {
        "telemetry.git_branch" => {
            let root = state.project_root(&params)?;
            json!({ "branch": git::current_branch(&root, &caller.cancel) })
        }
        "telemetry.mention_paths" => {
            let prefix = params["prefix"].as_str().unwrap_or("");
            let root = state.project_root(&params)?;
            let (paths, truncated) = helpers::mention_paths(&root, prefix, limit(2000))?;
            json!({ "paths": paths, "truncated": truncated })
        }
        "telemetry.read_cli_history" => {
            let sid = str_param(&params, "sessionId")?;
            let tool = state
                .ptys
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(sid)
                .map(|s| s.tool.clone())
                .ok_or_else(|| RpcError::new(ErrorCode::SessionNotFound, "session not found"))?;
            json!({ "entries": helpers::read_cli_history(&tool, limit(200))? })
        }
        "telemetry.read_model_catalog" => {
            let tool = params["tool"].as_str().unwrap_or("");
            json!({ "rawJson": helpers::read_model_catalog(tool)? })
        }
        _ => unreachable!("{method} has no access rule"),
    };
    Ok(result.into())
}
