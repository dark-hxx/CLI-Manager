//! `remote.call`：把宿主的一次请求（参数＋二进制正文）转成一条 `STREAM_BULK`，再把结果带回。
//!
//! 每次调用独占一条流，互不排队。应答先发一帧 [`wire::CallReply`]，成功时其后是内容帧。
use super::{ClientEngine, ClientState, UploadProxy, open_remote_stream};
use crate::wire;
use clim_plugin_sdk::bridge::{
    BULK_WINDOW, BridgeSender, ErrorCode, FLAG_END_STREAM, REMOTE_CALL_CHUNK, REMOTE_CALL_MAX,
    RpcError,
};
use futures_util::AsyncWriteExt;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{self, UnboundedReceiver};

struct Request {
    host_id: String,
    method: String,
    params_len: usize,
    body_len: usize,
}

impl ClientEngine {
    pub(super) fn handle_bridge_call(&self, sender: &BridgeSender, stream_id: u32, params: Value) {
        let size = |key: &str| params[key].as_u64().unwrap_or(0) as usize;
        let req = Request {
            host_id: params["hostId"].as_str().unwrap_or("").to_owned(),
            method: params["method"].as_str().unwrap_or("").to_owned(),
            params_len: size("paramsLen"),
            body_len: size("bodyLen"),
        };
        if req.params_len.saturating_add(req.body_len) > REMOTE_CALL_MAX {
            let err = RpcError::new(ErrorCode::LimitExceeded, "request exceeds the size limit");
            let _ = sender.respond_err(stream_id, 0, err);
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uploads
            .insert(stream_id, UploadProxy { tx });
        sender.set_initial_credit(stream_id, BULK_WINDOW);
        // 先应答，宿主才会开始发内容。
        let _ = sender.respond_ok(stream_id, 0, json!({ "accepted": true }));
        let state = self.state.clone();
        let sender = sender.clone();
        self.rt.spawn(async move {
            let failed = match run(&state, &sender, stream_id, req, rx).await {
                Ok(()) => None,
                Err(Stop::Cancelled) => None,
                Err(Stop::Failed(err)) => Some(err),
            };
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .uploads
                .remove(&stream_id);
            if let Some(error) = failed {
                send_reply(
                    &sender,
                    stream_id,
                    &wire::CallReply {
                        ok: false,
                        error: Some(error),
                        result_len: 0,
                        body_len: 0,
                    },
                );
            }
            let _ = sender.close_stream(stream_id, None);
        });
    }
}

enum Stop {
    /// 宿主已关流，不需要再回结果。
    Cancelled,
    Failed(RpcError),
}

impl From<RpcError> for Stop {
    fn from(err: RpcError) -> Self {
        Self::Failed(err)
    }
}

fn lost(err: std::io::Error) -> Stop {
    Stop::Failed(RpcError::new(
        ErrorCode::HostOffline,
        format!("connection lost during the request: {err}"),
    ))
}

fn send_reply(sender: &BridgeSender, stream_id: u32, reply: &wire::CallReply) {
    if let Ok(bytes) = serde_json::to_vec(reply) {
        let flags = if reply.ok { 0 } else { FLAG_END_STREAM };
        let _ = sender.send_data(stream_id, bytes, flags);
    }
}

async fn run(
    state: &Arc<Mutex<ClientState>>,
    sender: &BridgeSender,
    stream_id: u32,
    req: Request,
    mut rx: UnboundedReceiver<(Vec<u8>, bool)>,
) -> Result<(), Stop> {
    let read_only = {
        let st = state.lock().unwrap_or_else(|e| e.into_inner());
        let host = st
            .hosts
            .get(&req.host_id)
            .filter(|h| h.stream_tx.is_some())
            .ok_or_else(|| RpcError::new(ErrorCode::HostOffline, "host is not connected"))?;
        if !host.features.iter().any(|f| f == wire::FEATURE_CALL) {
            return Err(RpcError::new(
                ErrorCode::Unsupported,
                "the remote computer needs a newer LAN Remote plugin",
            )
            .into());
        }
        host.saved.read_only
    };
    let mut remote = open_remote_stream(state, &req.host_id).await?;
    let total = req.params_len + req.body_len;
    remote.write_all(&[wire::STREAM_BULK]).await.map_err(lost)?;
    let header = wire::CallHeader {
        op: wire::BULK_OP_CALL.into(),
        method: req.method,
        read_only,
        params_len: req.params_len,
        body_len: req.body_len,
    };
    wire::write_wire_json(&mut remote, &header)
        .await
        .map_err(lost)?;

    let mut sent = 0;
    loop {
        let (chunk, end) = rx.recv().await.ok_or(Stop::Cancelled)?;
        sent += chunk.len();
        if sent > total || (end && sent != total) {
            return Err(RpcError::new(ErrorCode::Internal, "request length mismatch").into());
        }
        let mut frame = Vec::with_capacity(1 + chunk.len());
        frame.push(if end { wire::BULK_FLAG_END } else { 0 });
        frame.extend_from_slice(&chunk);
        wire::write_wire_frame(&mut remote, &frame)
            .await
            .map_err(lost)?;
        if end {
            break;
        }
    }

    // 宿主关流会移除 `uploads` 里的发送端，`rx` 随之结束；丢掉 `remote` 就是通知对方取消。
    let reply: wire::CallReply = tokio::select! {
        reply = wire::read_wire_json(&mut remote) => reply.map_err(lost)?,
        _ = rx.recv() => return Err(Stop::Cancelled),
    };
    let size = reply.result_len.saturating_add(reply.body_len);
    if !reply.ok {
        send_reply(sender, stream_id, &reply);
        return Ok(());
    }
    if size > REMOTE_CALL_MAX {
        return Err(
            RpcError::new(ErrorCode::LimitExceeded, "result exceeds the size limit").into(),
        );
    }
    let content = tokio::select! {
        content = wire::read_content(&mut remote, size) => content.map_err(lost)?,
        _ = rx.recv() => return Err(Stop::Cancelled),
    };
    send_reply(sender, stream_id, &reply);
    let mut chunks = content.chunks(REMOTE_CALL_CHUNK).peekable();
    if chunks.peek().is_none() {
        let _ = sender.send_data(stream_id, Vec::new(), FLAG_END_STREAM);
    }
    while let Some(chunk) = chunks.next() {
        let flags = if chunks.peek().is_none() {
            FLAG_END_STREAM
        } else {
            0
        };
        let _ = sender.send_data(stream_id, chunk.to_vec(), flags);
    }
    Ok(())
}
