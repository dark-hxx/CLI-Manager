//! 对远程主机发起带正文的调用（`remote.call`）。会阻塞，只能在后台线程用。
use crate::{
    model::Language,
    plugins::remote_bridge::{
        BULK_WINDOW, Bridge, ErrorCode, FLAG_END_STREAM, REMOTE_CALL, REMOTE_CALL_CHUNK,
        REMOTE_CALL_MAX, RpcError, StreamHandle, StreamItem,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    sync::{
        LazyLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// 正在运行的远程插件。读写文件的代码只拿得到路径，靠它找到连接。
static LINKS: LazyLock<RwLock<HashMap<String, Backend>>> = LazyLock::new(Default::default);

/// 看取消标志的间隔。
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone)]
enum Backend {
    Bridge(Bridge),
    #[cfg(test)]
    Fake(std::sync::Arc<FakeRemote>),
}

#[cfg(test)]
type FakeRemote = dyn Fn(&str, Value, &[u8]) -> Result<Reply, RpcError> + Send + Sync;

pub(crate) fn register(plugin_id: &str, bridge: Bridge) {
    let mut links = LINKS.write().unwrap_or_else(|e| e.into_inner());
    links.insert(plugin_id.to_owned(), Backend::Bridge(bridge));
}

/// 插件重启后新连接已登记，旧连接的收尾不能把它删掉。
pub(crate) fn unregister(plugin_id: &str, bridge: &Bridge) {
    let mut links = LINKS.write().unwrap_or_else(|e| e.into_inner());
    if let Some(Backend::Bridge(current)) = links.get(plugin_id)
        && current.same(bridge)
    {
        links.remove(plugin_id);
    }
}

pub(crate) fn bridge(plugin_id: &str) -> Option<Bridge> {
    let links = LINKS.read().unwrap_or_else(|e| e.into_inner());
    match links.get(plugin_id)? {
        Backend::Bridge(bridge) => Some(bridge.clone()),
        #[cfg(test)]
        Backend::Fake(_) => None,
    }
}

/// 用函数代替对端，返回可用于 [`Link::find`] 的插件编号。
#[cfg(test)]
pub(crate) fn fake(
    remote: impl Fn(&str, Value, &[u8]) -> Result<Reply, RpcError> + Send + Sync + 'static,
) -> String {
    let id = format!("test.{}", uuid::Uuid::new_v4().simple());
    let mut links = LINKS.write().unwrap_or_else(|e| e.into_inner());
    links.insert(id.clone(), Backend::Fake(std::sync::Arc::new(remote)));
    id
}

#[derive(Debug, Default)]
pub(crate) struct Reply {
    pub result: Value,
    pub body: Vec<u8>,
}

#[derive(Clone)]
pub(crate) struct Link {
    host_id: String,
    backend: Backend,
}

/// 插件回传的首帧，其后是长度已知的结果与正文。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    ok: bool,
    #[serde(default)]
    error: Option<RpcError>,
    #[serde(default)]
    result_len: usize,
    #[serde(default)]
    body_len: usize,
}

/// 无论怎样离开都关流，对方据此停止未完成的工作。
struct Open(StreamHandle);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Link {
    pub(crate) fn find(plugin_id: &str, host_id: &str) -> Option<Self> {
        let links = LINKS.read().unwrap_or_else(|e| e.into_inner());
        Some(Self {
            host_id: host_id.to_owned(),
            backend: links.get(plugin_id)?.clone(),
        })
    }

    pub(crate) fn call(
        &self,
        method: &str,
        params: Value,
        body: &[u8],
        timeout: Duration,
    ) -> Result<Reply, RpcError> {
        self.call_until(method, params, body, timeout, &AtomicBool::new(false))
    }

    /// `stop` 置位后尽快返回 `Cancelled`，并通知对方停止。
    pub(crate) fn call_until(
        &self,
        method: &str,
        params: Value,
        body: &[u8],
        timeout: Duration,
        stop: &AtomicBool,
    ) -> Result<Reply, RpcError> {
        let bridge = match &self.backend {
            Backend::Bridge(bridge) => bridge,
            #[cfg(test)]
            Backend::Fake(remote) => return remote(method, params, body),
        };
        let params = serde_json::to_vec(&params)
            .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
        if params.len().saturating_add(body.len()) > REMOTE_CALL_MAX {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "request exceeds the size limit",
            ));
        }
        let deadline = Instant::now() + timeout;
        let (stream, _) = bridge
            .open_stream(
                REMOTE_CALL,
                json!({
                    "hostId": self.host_id,
                    "method": method,
                    "paramsLen": params.len(),
                    "bodyLen": body.len(),
                }),
                BULK_WINDOW,
                timeout.min(Duration::from_secs(10)),
            )
            .map_err(open_error)?;
        let stream = Open(stream);
        send(&stream.0, &[&params, body])?;
        let first = recv(&stream.0, deadline, stop)?.ok_or_else(closed)?;
        let head: Head = serde_json::from_slice(&first)
            .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
        if !head.ok {
            return Err(head.error.unwrap_or_else(closed));
        }
        let size = head.result_len.saturating_add(head.body_len);
        if size > REMOTE_CALL_MAX {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "result exceeds the size limit",
            ));
        }
        let mut content = Vec::with_capacity(size);
        while content.len() < size {
            content.extend(recv(&stream.0, deadline, stop)?.ok_or_else(closed)?);
        }
        if content.len() != size {
            return Err(RpcError::new(ErrorCode::Internal, "result length mismatch"));
        }
        let body = content.split_off(head.result_len);
        let result = serde_json::from_slice(&content)
            .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(Reply { result, body })
    }
}

fn closed() -> RpcError {
    RpcError::new(ErrorCode::HostOffline, "connection closed before the reply")
}

fn lost(err: io::Error) -> RpcError {
    RpcError::new(ErrorCode::HostOffline, err.to_string())
}

/// 旧版插件不认识 `remote.call`，只会回通用错误。
fn open_error(err: anyhow::Error) -> RpcError {
    match err.downcast::<RpcError>() {
        Ok(err) if err.message.starts_with("unsupported stream method") => {
            RpcError::new(ErrorCode::Unsupported, err.message)
        }
        Ok(err) => err,
        Err(err) => RpcError::new(ErrorCode::HostOffline, format!("{err:#}")),
    }
}

fn send(stream: &StreamHandle, parts: &[&[u8]]) -> Result<(), RpcError> {
    let mut chunks = parts
        .iter()
        .flat_map(|part| part.chunks(REMOTE_CALL_CHUNK))
        .peekable();
    while let Some(chunk) = chunks.next() {
        let flags = if chunks.peek().is_none() {
            FLAG_END_STREAM
        } else {
            0
        };
        stream.send_data(chunk.to_vec(), flags).map_err(lost)?;
    }
    Ok(())
}

/// 下一块内容；对方已关流时返回 `None`。
fn recv(
    stream: &StreamHandle,
    deadline: Instant,
    stop: &AtomicBool,
) -> Result<Option<Vec<u8>>, RpcError> {
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(RpcError::new(ErrorCode::Cancelled, "cancelled"));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(RpcError::new(ErrorCode::HostOffline, "request timed out"));
        }
        match stream.recv_timeout(left.min(POLL)) {
            Ok(StreamItem::Data { payload, .. }) => return Ok(Some(payload)),
            Ok(StreamItem::Closed(_)) => return Ok(None),
            Err(err) if err.kind() == io::ErrorKind::TimedOut => {}
            Err(err) => return Err(lost(err)),
        }
    }
}

/// 给用户看的说明；没有专门说法的错误保留原文。
pub(crate) fn explain(err: &RpcError, lang: Language) -> String {
    let known = [
        (
            ErrorCode::HostOffline,
            "远程主机未连接",
            "The remote computer is not connected",
        ),
        (
            ErrorCode::ReadOnly,
            "对方只允许这台电脑观看，不能修改",
            "This computer is view-only on the remote side",
        ),
        (
            ErrorCode::Unsupported,
            "对方的「局域网远程」插件版本较旧，请先更新",
            "Update the LAN Remote plugin on the remote computer first",
        ),
        (
            ErrorCode::PathForbidden,
            "这个位置不在共享项目内",
            "This location is outside the shared project",
        ),
        (
            ErrorCode::NotFound,
            "对方已找不到这一项",
            "This item no longer exists on the remote computer",
        ),
        (
            ErrorCode::Conflict,
            "内容已在对方电脑上改动，没有写入",
            "Changed on the remote computer in the meantime; nothing was written",
        ),
        (
            ErrorCode::AlreadyExists,
            "已有同名项目",
            "An item with this name already exists",
        ),
    ];
    match known.into_iter().find(|(code, ..)| err.is(*code)) {
        Some((_, zh, en)) => lang.t(zh, en).to_owned(),
        None => err.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::remote_bridge::{Frame, FrameKind};
    use std::{io::pipe, thread};

    /// 按协议应答一次调用的最小插件。
    fn plugin(
        reply: impl FnOnce(Value, Vec<u8>) -> Result<(Value, Vec<u8>), RpcError> + Send + 'static,
    ) -> (Link, thread::JoinHandle<Option<FrameKind>>) {
        let (host_in, mut out) = pipe().unwrap();
        let (mut input, host_out) = pipe().unwrap();
        let bridge = Bridge::over(host_in, host_out).unwrap();
        let worker = thread::spawn(move || {
            let mut send = |id, kind, flags, payload| {
                let frame = Frame {
                    stream_id: id,
                    kind,
                    flags,
                    payload,
                };
                frame.encode(&mut out).unwrap();
            };
            let open = Frame::decode(&mut input).unwrap();
            let id = open.stream_id;
            let req: Value = serde_json::from_slice(&open.payload).unwrap();
            assert_eq!(req["method"], REMOTE_CALL);
            let accepted = serde_json::to_vec(&json!({ "id": 0, "result": {} })).unwrap();
            send(id, FrameKind::Resp, 0, accepted);
            let mut content = Vec::new();
            loop {
                let frame = Frame::decode(&mut input).unwrap();
                if frame.kind == FrameKind::Close {
                    return Some(FrameKind::Close);
                }
                let size = frame.payload.len() as u32;
                send(id, FrameKind::Window, 0, size.to_be_bytes().to_vec());
                content.extend(frame.payload);
                if frame.flags & FLAG_END_STREAM != 0 {
                    break;
                }
            }
            let body = content.split_off(req["params"]["paramsLen"].as_u64().unwrap() as usize);
            let params = serde_json::from_slice(&content).unwrap();
            match reply(params, body) {
                // 不应答，等宿主放弃时关流。
                Err(err) if err.is(ErrorCode::Cancelled) => loop {
                    let kind = Frame::decode(&mut input).ok()?.kind;
                    if kind == FrameKind::Close {
                        return Some(kind);
                    }
                },
                Err(error) => {
                    let head = json!({ "ok": false, "error": error });
                    let head = serde_json::to_vec(&head).unwrap();
                    send(id, FrameKind::Data, FLAG_END_STREAM, head);
                }
                Ok((result, body)) => {
                    let mut content = serde_json::to_vec(&result).unwrap();
                    let head = json!({
                        "ok": true, "resultLen": content.len(), "bodyLen": body.len(),
                    });
                    send(id, FrameKind::Data, 0, serde_json::to_vec(&head).unwrap());
                    content.extend(body);
                    for chunk in content.chunks(REMOTE_CALL_CHUNK) {
                        send(id, FrameKind::Data, 0, chunk.to_vec());
                    }
                    send(id, FrameKind::Close, 0, Vec::new());
                }
            }
            None
        });
        let link = Link {
            host_id: "h".into(),
            backend: Backend::Bridge(bridge),
        };
        (link, worker)
    }

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_call_carries_bodies_larger_than_the_window() {
        let sent: Vec<u8> = (0..2_500_000u32).map(|i| (i % 253) as u8).collect();
        let (link, worker) = plugin(|params, body| Ok((json!({ "got": params }), body)));
        let reply = link
            .call("files.write", json!({ "a": 1 }), &sent, LONG)
            .unwrap();
        assert_eq!(reply.result["got"]["a"], 1);
        assert!(reply.body == sent);
        worker.join().unwrap();
    }

    #[test]
    fn remote_errors_keep_their_code() {
        let (link, _worker) = plugin(|_, _| Err(RpcError::new(ErrorCode::Conflict, "changed")));
        let err = link
            .call("files.write", Value::Null, b"", LONG)
            .unwrap_err();
        assert!(err.is(ErrorCode::Conflict));
        assert_ne!(explain(&err, Language::English), "changed");
    }

    #[test]
    fn giving_up_closes_the_stream_so_the_remote_side_can_stop() {
        let silent = |_, _| Err(RpcError::new(ErrorCode::Cancelled, ""));
        let (link, worker) = plugin(silent);
        let stop = AtomicBool::new(false);
        let err = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(150));
                stop.store(true, Ordering::Release);
            });
            link.call_until("files.search", Value::Null, b"", LONG, &stop)
                .unwrap_err()
        });
        assert!(err.is(ErrorCode::Cancelled));
        assert_eq!(worker.join().unwrap(), Some(FrameKind::Close));

        let (link, worker) = plugin(silent);
        let short = Duration::from_millis(200);
        let err = link
            .call("files.search", Value::Null, b"", short)
            .unwrap_err();
        assert!(err.is(ErrorCode::HostOffline), "{err}");
        assert_eq!(worker.join().unwrap(), Some(FrameKind::Close));
    }
}
