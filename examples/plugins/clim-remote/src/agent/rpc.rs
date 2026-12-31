//! 主控端可调用的方法：按前缀分组，每个方法必须声明「仅观看」设备能否使用。
//!
//! 权限只在这里判断，主控端的按钮置灰只是提示。新增方法时先给出 [`Access`]，
//! 没有声明的方法一律拒绝。
mod files;
mod git;
mod project;
pub mod system;
mod telemetry;
#[cfg(test)]
pub mod testing;
mod usage;
mod workspace;

use super::AgentState;
use crate::wire;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// 只读取内容，「仅观看」设备可用。
    View,
    /// 会改动被控端或执行程序。
    Control,
}

/// 一次调用的来源与取消标志。
#[derive(Clone)]
pub struct Caller {
    pub device_id: Option<String>,
    pub read_only: bool,
    /// 主控端放弃等待或断线后置位，耗时操作要定期查看。
    pub cancel: Arc<AtomicBool>,
}

impl Caller {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

#[derive(Debug, Default)]
pub struct Reply {
    pub result: Value,
    /// 二进制正文，只有 `remote.call` 能带回。
    pub body: Vec<u8>,
}

impl From<Value> for Reply {
    fn from(result: Value) -> Self {
        Self {
            result,
            body: Vec::new(),
        }
    }
}

type Call = fn(&Arc<AgentState>, &Caller, &str, Value, Vec<u8>) -> Result<Reply, RpcError>;

struct Group {
    prefix: &'static str,
    /// 握手时声明的能力名；早期就有的方法没有。
    feature: Option<&'static str>,
    access: fn(&str) -> Option<Access>,
    call: Call,
}

const GROUPS: &[Group] = &[
    Group {
        prefix: "workspace.",
        feature: None,
        access: workspace::access,
        call: workspace::call,
    },
    Group {
        prefix: "telemetry.",
        feature: None,
        access: telemetry::access,
        call: telemetry::call,
    },
    Group {
        prefix: "project.",
        feature: Some("projects.v1"),
        access: project::access,
        call: project::call,
    },
    Group {
        prefix: "git.",
        feature: Some("git.v1"),
        access: git::access,
        call: git::call,
    },
    Group {
        prefix: "files.",
        feature: Some("files.v1"),
        access: files::access,
        call: files::call,
    },
    Group {
        prefix: "usage.",
        feature: Some("usage.v1"),
        access: usage::access,
        call: usage::call,
    },
    Group {
        prefix: "system.",
        feature: Some("system.v1"),
        access: system::access,
        call: system::call,
    },
    #[cfg(test)]
    Group {
        prefix: "test.",
        feature: None,
        access: testing::access,
        call: testing::call,
    },
];

/// 握手时告诉主控端的能力列表。
pub fn features() -> Vec<String> {
    std::iter::once(wire::FEATURE_CALL)
        .chain(GROUPS.iter().filter_map(|g| g.feature))
        .map(str::to_owned)
        .collect()
}

pub fn dispatch(
    state: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    params: Value,
    body: Vec<u8>,
) -> Result<Reply, RpcError> {
    let known = GROUPS
        .iter()
        .find(|g| method.starts_with(g.prefix))
        .and_then(|g| Some((g, (g.access)(method)?)));
    let Some((group, access)) = known else {
        return Err(RpcError::new(
            ErrorCode::Unsupported,
            format!("unknown RPC method: {method}"),
        ));
    };
    if access == Access::Control && caller.read_only {
        return Err(read_only_error());
    }
    (group.call)(state, caller, method, params, body)
}

pub fn read_only_error() -> RpcError {
    RpcError::new(ErrorCode::ReadOnly, "this device is view-only")
}

impl AgentState {
    /// 被控端认定的只读状态，与主控端自己的请求无关。
    pub fn device_read_only(&self, device_id: Option<&str>) -> bool {
        self.default_read_only.load(Ordering::Acquire)
            || device_id.is_some_and(|id| {
                self.devices
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_read_only(id)
            })
    }

    pub fn caller(&self, device_id: Option<String>, requested_read_only: bool) -> Caller {
        Caller {
            read_only: requested_read_only || self.device_read_only(device_id.as_deref()),
            device_id,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 参数 `remoteProjectId` 对应的共享项目目录。
    pub fn project_root(&self, params: &Value) -> Result<PathBuf, RpcError> {
        let id = str_param(params, "remoteProjectId")?;
        self.projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .find(id)
            .map(|p| p.path.clone())
            .ok_or_else(|| RpcError::new(ErrorCode::PathForbidden, "project not found"))
    }

    /// 向所有已连接的主控端推送事件；`data` 须是对象，这里补上 `hostId`。
    /// 调用前须释放本结构内的锁。
    pub fn emit(&self, event: &str, mut data: Value) {
        if self.hooks_tx.receiver_count() == 0 {
            return;
        }
        data["hostId"] = json!(self.host_id);
        let _ = self.hooks_tx.send(wire::WireEvent {
            event: event.into(),
            data,
        });
    }
}

pub fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, RpcError> {
    params[key]
        .as_str()
        .ok_or_else(|| RpcError::new(ErrorCode::Internal, format!("missing {key}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(dir: &std::path::Path) -> Arc<AgentState> {
        AgentState::load(dir, "127.0.0.1:0".parse().unwrap()).unwrap()
    }

    fn viewer() -> Caller {
        Caller {
            device_id: None,
            read_only: true,
            cancel: Arc::default(),
        }
    }

    /// 「仅观看」设备曾经可以直接结束对方的会话。
    #[test]
    fn view_only_callers_cannot_change_the_remote_machine() {
        let dir = tempfile::tempdir().unwrap();
        let state = agent(dir.path());
        let err = dispatch(
            &state,
            &viewer(),
            "workspace.terminate_session",
            json!({ "sessionId": "s" }),
            Vec::new(),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ReadOnly as i32);
        dispatch(
            &state,
            &viewer(),
            "workspace.list_projects",
            json!({}),
            Vec::new(),
        )
        .unwrap();
    }

    #[test]
    fn unknown_methods_are_refused_even_with_a_known_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let state = agent(dir.path());
        for method in ["workspace.nope", "nope", ""] {
            let err = dispatch(
                &state,
                &state.caller(None, false),
                method,
                json!({}),
                Vec::new(),
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::Unsupported as i32, "{method}");
        }
    }

    #[test]
    fn the_host_wide_default_and_the_request_both_make_a_caller_view_only() {
        let dir = tempfile::tempdir().unwrap();
        let state = agent(dir.path());
        assert!(!state.caller(None, false).read_only);
        assert!(state.caller(None, true).read_only);
        state.default_read_only.store(true, Ordering::Release);
        assert!(state.caller(None, false).read_only);
    }
}
