//! `STREAM_TERMINAL`：启动或接回被控端 PTY，并转发输入、输出与控制权。
use super::{
    AgentState, hooks,
    launch::{self, Launch},
    pty, rpc,
};
use crate::wire;
use anyhow::Result;
use clim_plugin_sdk::bridge::{
    ErrorCode, RpcError,
    terminal_v2::{TerminalOpenMode, TerminalOpenReq, TerminalOpenResp},
};
use futures_util::AsyncWriteExt;
use serde_json::json;
use std::{sync::Arc, time::Duration};

pub(super) async fn handle(
    state: Arc<AgentState>,
    mut stream: yamux::Stream,
    device_id: Option<String>,
) -> Result<()> {
    let req: TerminalOpenReq = wire::read_wire_json(&mut stream).await?;
    let read_only = req.read_only || state.device_read_only(device_id.as_deref());
    let launch = match &req.mode {
        // 桌面版要问宿主取启动配置，不能占着异步线程等。
        TerminalOpenMode::Spawn { tool, .. } if !read_only => {
            let (state, id, tool) = (state.clone(), req.remote_project_id.clone(), tool.clone());
            tokio::task::spawn_blocking(move || launch::prepare(&state, &id, &tool)).await?
        }
        _ => Ok(Launch::default()),
    };
    let opened = launch.and_then(|launch| open(&state, req, read_only, launch));
    let (sess, mut grant) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            wire::write_wire_json(&mut stream, &json!({ "error": error })).await?;
            let _ = stream.close().await;
            return Ok(());
        }
    };

    let open_resp = TerminalOpenResp {
        session_id: sess.session_id.clone(),
        start_seq: grant.start_seq,
        truncated: grant.truncated,
        writable: grant.writable,
        conn_state: "connected".into(),
        tool: sess.tool.clone(),
    };
    wire::write_wire_json(&mut stream, &open_resp).await?;

    for frame in wire::output_frames(grant.head_seq, &grant.replay) {
        wire::write_wire_frame(&mut stream, &frame).await?;
    }

    let cid = grant.client_id;
    let mut proc_tick = tokio::time::interval(Duration::from_secs(2));
    proc_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    proc_tick.tick().await;
    let mut input = wire::FrameReader::default();
    let mut probe: Option<tokio::task::JoinHandle<()>> = None;
    // 合并输出时多取出来的那个事件，下一轮先处理。
    let mut held = None;
    let probe_cli = matches!(sess.tool.as_str(), "claude" | "codex" | "agy");
    loop {
        tokio::select! {
            _ = proc_tick.tick(), if probe_cli => {
                // 扫描全部进程要几十毫秒，不能在这里等，否则输入输出会定时停顿。结果走事件通道。
                if probe.as_ref().is_none_or(|task| task.is_finished()) {
                    let s = sess.clone();
                    probe = Some(tokio::task::spawn_blocking(move || {
                        s.refresh_process_state();
                    }));
                }
            }
            ev = next_event(&mut held, &mut grant.rx) => {
                let Some(ev) = ev else { break };
                let payload = match ev {
                    pty::PtyEvent::Output { mut seq, mut bytes } => {
                        // 已经排队的连续输出合成一帧，减少发送和重绘次数；不为凑满而等待。
                        while bytes.len() < wire::OUTPUT_CHUNK {
                            match grant.rx.try_recv() {
                                Ok(pty::PtyEvent::Output { seq: next, bytes: more }) => {
                                    seq = next;
                                    bytes.extend_from_slice(&more);
                                }
                                Ok(other) => {
                                    held = Some(other);
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        let mut p = Vec::with_capacity(9 + bytes.len());
                        p.push(b'O');
                        p.extend_from_slice(&seq.to_be_bytes());
                        p.extend_from_slice(&bytes);
                        p
                    }
                    pty::PtyEvent::Control(enabled) => vec![b'C', u8::from(enabled)],
                    pty::PtyEvent::State(st) => {
                        let mut p = vec![b'S'];
                        p.extend_from_slice(&serde_json::to_vec(&st)?);
                        p
                    }
                    pty::PtyEvent::Process(ps) => {
                        let mut p = vec![b'P'];
                        p.extend_from_slice(&serde_json::to_vec(&ps)?);
                        p
                    }
                    pty::PtyEvent::Exit(code) => {
                        let mut p = Vec::with_capacity(5);
                        p.push(b'X');
                        p.extend_from_slice(&code.to_be_bytes());
                        p
                    }
                };
                if wire::write_wire_frame(&mut stream, &payload).await.is_err() {
                    break;
                }
            }
            frame_res = input.frame(&mut stream) => {
                let Ok(frame) = frame_res else { break };
                let Some((&tag, body)) = frame.split_first() else { break };
                match tag {
                    b'I' => {
                        let _ = sess.write_input(cid, body);
                    }
                    // 尺寸对所有接入者生效，「仅观看」设备不能改。
                    b'R' if body.len() == 4 && !read_only => {
                        let cols = u16::from_be_bytes([body[0], body[1]]);
                        let rows = u16::from_be_bytes([body[2], body[3]]);
                        let _ = sess.resize(cols, rows);
                    }
                    b'K' => {
                        if read_only {
                            let _ = wire::write_wire_frame(&mut stream, &[b'C', 0]).await;
                        } else {
                            let _ = sess.take_control(cid);
                        }
                    }
                    b'D' => break,
                    b'T' => {
                        if sess.terminate_by_client(cid).is_ok() {
                            state.attachments.cleanup_session(&sess.session_id);
                            break;
                        }
                    }
                    b'A' => {}
                    _ => {}
                }
            }
        }
    }
    sess.detach(cid);
    Ok(())
}

/// 放在 `select!` 里可以随时取消：取出事件后没有等待点，不会丢事件。
async fn next_event(
    held: &mut Option<pty::PtyEvent>,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<pty::PtyEvent>,
) -> Option<pty::PtyEvent> {
    match held.take() {
        Some(event) => Some(event),
        None => rx.recv().await,
    }
}

fn open(
    state: &AgentState,
    req: TerminalOpenReq,
    read_only: bool,
    mut launch: Launch,
) -> Result<(Arc<pty::PtySession>, pty::AttachGrant), RpcError> {
    let (tool, session_id, last_acked_seq) = match req.mode {
        TerminalOpenMode::Attach {
            session_id,
            last_acked_seq,
        } => (None, Some(session_id), Some(last_acked_seq)),
        TerminalOpenMode::Spawn { tool, .. } => (Some(tool), None, None),
    };
    let mut ptys = state.ptys.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(id) = session_id {
        let sess = ptys
            .get(&id)
            .ok_or_else(|| RpcError::new(ErrorCode::SessionNotFound, "session not found"))?;
        let grant = sess.attach_with_mode(last_acked_seq, read_only);
        return Ok((sess, grant));
    }
    // 「仅观看」设备只能接到已有会话，不能在本机启动程序。
    if read_only {
        return Err(rpc::read_only_error());
    }
    let root = state
        .projects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .find(&req.remote_project_id)
        .map(|p| p.path.clone())
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, "project not found"))?;
    if !state.admin_endpoint.is_empty() {
        launch
            .env
            .push((hooks::ENV_ADMIN_IPC.into(), state.admin_endpoint.clone()));
    }
    let sess = ptys
        .spawn(
            req.remote_project_id,
            &root,
            tool.unwrap_or_default(),
            req.cols,
            req.rows,
            launch,
        )
        .map_err(|e| RpcError::new(ErrorCode::Internal, format!("{e:#}")))?;
    let grant = sess.attach_with_mode(None, read_only);
    Ok((sess, grant))
}
