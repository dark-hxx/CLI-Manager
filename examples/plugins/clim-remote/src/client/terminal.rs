//! `terminal.open`：把一条宿主终端流接到被控端，断网后自动按序号续传。
use super::{ClientEngine, ClientState, TerminalProxy};
use crate::wire;
use clim_plugin_sdk::bridge::{
    BridgeSender, ErrorCode, RpcError, TERM_WINDOW,
    terminal_v2::{TerminalOpenMode, TerminalOpenReq, TerminalOpenResp, TerminalStateUpdate},
};
use futures_util::AsyncWriteExt;
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

impl ClientEngine {
    pub(super) fn handle_bridge_terminal_open(
        &self,
        sender: &BridgeSender,
        stream_id: u32,
        params: Value,
    ) {
        let mut req: TerminalOpenReq = match serde_json::from_value(params) {
            Ok(r) => r,
            Err(e) => {
                let _ = sender.respond_err(
                    stream_id,
                    0,
                    RpcError::new(ErrorCode::Internal, format!("invalid terminal.open: {e}")),
                );
                return;
            }
        };
        if self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hosts
            .get(&req.host_id)
            .is_some_and(|h| h.saved.read_only)
        {
            req.read_only = true;
        }
        let (inbound_tx, inbound_rx) = mpsc::unbounded_channel();
        let closed = Arc::new(AtomicBool::new(false));
        let session_id = Arc::new(Mutex::new(match &req.mode {
            TerminalOpenMode::Attach { session_id, .. } => Some(session_id.clone()),
            TerminalOpenMode::Spawn { .. } => None,
        }));
        let last_acked_seq = Arc::new(AtomicU64::new(match &req.mode {
            TerminalOpenMode::Attach { last_acked_seq, .. } => *last_acked_seq,
            TerminalOpenMode::Spawn { .. } => 0,
        }));
        let proxy = TerminalProxy {
            bridge_stream_id: stream_id,
            host_id: req.host_id.clone(),
            remote_project_id: req.remote_project_id.clone(),
            session_id: session_id.clone(),
            last_acked_seq: last_acked_seq.clone(),
            inbound_tx,
            closed: closed.clone(),
        };
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .terminals
            .insert(stream_id, proxy);
        sender.set_initial_credit(stream_id, TERM_WINDOW);

        let state_c = self.state.clone();
        let sender_c = sender.clone();
        self.rt.spawn(async move {
            proxy_terminal_loop(
                state_c,
                sender_c,
                stream_id,
                req,
                session_id,
                last_acked_seq,
                inbound_rx,
                closed,
            )
            .await;
        });
    }
}

#[allow(clippy::too_many_arguments)]
async fn proxy_terminal_loop(
    state: Arc<Mutex<ClientState>>,
    sender: BridgeSender,
    bridge_stream_id: u32,
    initial_req: TerminalOpenReq,
    session_id: Arc<Mutex<Option<String>>>,
    last_acked_seq: Arc<AtomicU64>,
    mut inbound_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    closed: Arc<AtomicBool>,
) {
    let mut first = true;
    while !closed.load(Ordering::Acquire) {
        let stream_tx = {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.hosts
                .get(&initial_req.host_id)
                .and_then(|h| h.stream_tx.clone())
        };
        let Some(stream_tx) = stream_tx else {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "host not connected"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        };
        let (rep_tx, rep_rx) = oneshot::channel();
        if stream_tx.send(rep_tx).is_err() {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "host stream closed"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let Ok(Ok(mut remote)) = rep_rx.await else {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "failed to open remote stream"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        };

        let open_req = if first {
            initial_req.clone()
        } else {
            let Some(sid) = session_id.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
                break;
            };
            TerminalOpenReq {
                host_id: initial_req.host_id.clone(),
                remote_project_id: initial_req.remote_project_id.clone(),
                mode: TerminalOpenMode::Attach {
                    session_id: sid,
                    last_acked_seq: last_acked_seq.load(Ordering::Acquire),
                },
                cols: initial_req.cols,
                rows: initial_req.rows,
                read_only: initial_req.read_only,
            }
        };

        if remote.write_all(&[wire::STREAM_TERMINAL]).await.is_err()
            || wire::write_wire_json(&mut remote, &open_req).await.is_err()
        {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "terminal open write failed"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let resp = match read_open_reply(&mut remote).await {
            Ok(r) => r,
            Err(err) => {
                if first {
                    let _ = sender.respond_err(bridge_stream_id, 0, err);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        *session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(resp.session_id.clone());

        if first {
            let _ = sender.respond_ok(
                bridge_stream_id,
                0,
                serde_json::to_value(&resp).unwrap_or(Value::Null),
            );
            first = false;
        } else {
            let update = TerminalStateUpdate {
                conn_state: "connected".into(),
                role: if resp.writable { "writer" } else { "reader" }.into(),
                truncated: resp.truncated,
                reason: None,
            };
            let mut s_frame = vec![b'S'];
            s_frame.extend_from_slice(&serde_json::to_vec(&update).unwrap_or_default());
            let _ = sender.send_data(bridge_stream_id, s_frame, 0);
            let _ = sender.send_data(bridge_stream_id, vec![b'C', u8::from(resp.writable)], 0);
        }

        let mut exited = false;
        let mut user_closed = false;
        let mut output = wire::FrameReader::default();
        loop {
            tokio::select! {
                in_msg = inbound_rx.recv() => {
                    let Some(payload) = in_msg else {
                        user_closed = true;
                        break;
                    };
                    if payload.first() == Some(&b'D') || payload.first() == Some(&b'T') {
                        let _ = wire::write_wire_frame(&mut remote, &payload).await;
                        user_closed = true;
                        break;
                    }
                    if wire::write_wire_frame(&mut remote, &payload).await.is_err() {
                        break;
                    }
                }
                out_msg = output.frame(&mut remote) => {
                    let Ok(payload) = out_msg else { break };
                    if payload.first() == Some(&b'X') {
                        exited = true;
                    }
                    if forward(&sender, bridge_stream_id, payload).is_err() {
                        user_closed = true;
                        break;
                    }
                    if exited {
                        break;
                    }
                }
            }
        }
        if exited || user_closed || closed.load(Ordering::Acquire) {
            break;
        }
        // Network dropped mid-session: IMMEDIATELY freeze host input queue and signal reconnect.
        let _ = sender.send_data(bridge_stream_id, vec![b'C', 0], 0);
        let update = TerminalStateUpdate {
            conn_state: "reconnecting".into(),
            role: "reader".into(),
            truncated: false,
            reason: Some("connection interrupted".into()),
        };
        let mut s_frame = vec![b'S'];
        s_frame.extend_from_slice(&serde_json::to_vec(&update).unwrap_or_default());
        let _ = sender.send_data(bridge_stream_id, s_frame, 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .terminals
        .remove(&bridge_stream_id);
    let _ = sender.close_stream(bridge_stream_id, None);
}

/// 旧版被控端接回会话时把全部历史放进一帧，超过宿主窗口就永远发不出去，在这里拆开。
fn forward(sender: &BridgeSender, stream_id: u32, payload: Vec<u8>) -> std::io::Result<()> {
    if payload.len() > 9 + wire::OUTPUT_CHUNK
        && payload[0] == b'O'
        && let Some(seq) = payload[1..].first_chunk::<8>()
    {
        for frame in wire::output_frames(u64::from_be_bytes(*seq), &payload[9..]) {
            sender.send_data(stream_id, frame, 0)?;
        }
        return Ok(());
    }
    sender.send_data(stream_id, payload, 0)
}

/// 被控端拒绝打开时回 `{"error": …}`；旧版本直接断开，读到的是连接错误。
async fn read_open_reply(remote: &mut yamux::Stream) -> Result<TerminalOpenResp, RpcError> {
    let failed =
        |e: String| RpcError::new(ErrorCode::HostOffline, format!("terminal open failed: {e}"));
    let mut reply: Value = wire::read_wire_json(remote)
        .await
        .map_err(|e| failed(e.to_string()))?;
    if let Ok(err) = serde_json::from_value::<RpcError>(reply["error"].take()) {
        return Err(err);
    }
    serde_json::from_value(reply).map_err(|e| failed(e.to_string()))
}
