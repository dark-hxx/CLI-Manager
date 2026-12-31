//! 只在测试里存在的方法，用来检查传输、权限与取消。
use super::{Access, Caller, Reply};
use crate::agent::AgentState;
use clim_plugin_sdk::bridge::RpcError;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// `test.wait` 看到取消标志后置位。
pub static CANCELLED: AtomicBool = AtomicBool::new(false);

pub(super) fn access(method: &str) -> Option<Access> {
    match method {
        "test.echo" | "test.wait" => Some(Access::View),
        "test.change" => Some(Access::Control),
        _ => None,
    }
}

pub(super) fn call(
    _: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    params: Value,
    body: Vec<u8>,
) -> Result<Reply, RpcError> {
    if method == "test.wait" {
        while !caller.cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        CANCELLED.store(true, Ordering::Release);
    }
    Ok(Reply {
        result: json!({ "params": params, "device": caller.device_id }),
        body,
    })
}
