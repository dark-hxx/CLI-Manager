//! `workspace.*`：共享项目列表与会话结束。
use super::{Access, Caller, Reply, str_param};
use crate::agent::AgentState;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn access(method: &str) -> Option<Access> {
    match method {
        "workspace.list_projects" => Some(Access::View),
        "workspace.terminate_session" => Some(Access::Control),
        _ => None,
    }
}

pub(super) fn call(
    state: &Arc<AgentState>,
    _: &Caller,
    method: &str,
    params: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    match method {
        "workspace.list_projects" => Ok(json!({ "projects": state.remote_projects() }).into()),
        "workspace.terminate_session" => {
            let sid = str_param(&params, "sessionId")?;
            let killed = state
                .ptys
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .kill(sid);
            if !killed {
                return Err(RpcError::new(
                    ErrorCode::SessionNotFound,
                    "session not found",
                ));
            }
            state.attachments.cleanup_session(sid);
            Ok(json!({}).into())
        }
        _ => unreachable!("{method} has no access rule"),
    }
}
