//! 桌面版被控端向宿主提出的项目树请求。
//!
//! 桥接协议里宿主只会调用插件，所以这里用事件提出请求，宿主再用
//! `workspace.project_write_result` 带着同一个编号把结果交回来。
use super::projects::rules::refused;
use clim_plugin_sdk::bridge::{BridgeSender, ErrorCode, RpcError};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const EVENT: &str = "workspace.project_write";
/// 主控端最多等 30 秒，这里要先给出说明。
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
const READ_TIMEOUT: Duration = Duration::from_secs(5);

type Reply = Result<Value, RpcError>;
type Send = Box<dyn Fn(Value) -> bool + std::marker::Send + Sync>;

#[derive(Default)]
pub struct HostLink {
    send: Mutex<Option<Send>>,
    pending: Mutex<HashMap<String, mpsc::Sender<Reply>>>,
    /// 宿主说过它认识这个请求。旧宿主会忽略事件，不问就等只会白等到超时。
    supported: AtomicBool,
}

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

impl HostLink {
    pub fn attach(&self, sender: BridgeSender) {
        self.attach_with(move |data| sender.emit_event(EVENT, data).is_ok());
    }

    pub(super) fn attach_with(
        &self,
        send: impl Fn(Value) -> bool + std::marker::Send + Sync + 'static,
    ) {
        *lock(&self.send) = Some(Box::new(send));
    }

    pub fn set_supported(&self) {
        self.supported.store(true, Ordering::Release);
    }

    pub fn supported(&self) -> bool {
        self.supported.load(Ordering::Acquire)
    }

    /// 等宿主执行完。调用时不能持有项目清单的锁，也不能在桥接循环里调用。
    pub fn call(&self, op: &str, mut params: Value) -> Reply {
        let id = uuid::Uuid::new_v4().simple().to_string();
        params["op"] = json!(op);
        params["requestId"] = json!(id);
        let (tx, rx) = mpsc::channel();
        lock(&self.pending).insert(id.clone(), tx);
        let sent = lock(&self.send).as_ref().is_some_and(|send| send(params));
        let reads = matches!(op, "check" | "project.get" | "project.launch");
        let timeout = if reads { READ_TIMEOUT } else { WRITE_TIMEOUT };
        let reply = if sent {
            rx.recv_timeout(timeout).ok()
        } else {
            None
        };
        lock(&self.pending).remove(&id);
        reply.unwrap_or_else(|| {
            Err(refused(
                "对方的 FarDock 没有及时响应，请刷新后确认是否已生效",
                "FarDock on the remote computer did not respond in time; refresh to see whether the change was applied",
            ))
        })
    }

    pub fn complete(&self, mut params: Value) {
        let waiting = params["requestId"]
            .as_str()
            .and_then(|id| lock(&self.pending).remove(id));
        let Some(waiting) = waiting else {
            return;
        };
        let reply = match params["error"].take() {
            Value::Null => Ok(params["result"].take()),
            error => Err(serde_json::from_value(error)
                .unwrap_or_else(|_| RpcError::new(ErrorCode::Internal, "invalid host reply"))),
        };
        let _ = waiting.send(reply);
    }
}
