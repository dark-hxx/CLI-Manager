//! `STREAM_BULK`：附件上传、对话图片回传，以及带二进制正文的远程调用。
use super::{
    AgentState, helpers,
    rpc::{self, Reply},
};
use crate::wire;
use anyhow::Result;
use clim_plugin_sdk::bridge::{ErrorCode, REMOTE_CALL_MAX, RpcError};
use futures_util::{AsyncReadExt, AsyncWriteExt};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::Ordering};
use tokio::sync::Semaphore;

pub(super) async fn handle(
    state: Arc<AgentState>,
    mut stream: yamux::Stream,
    device_id: Option<String>,
    calls: Arc<Semaphore>,
) -> Result<()> {
    let header: Value = wire::read_wire_json(&mut stream).await?;
    match header["op"].as_str().unwrap_or("") {
        wire::BULK_OP_CALL => {
            let header: wire::CallHeader = serde_json::from_value(header)?;
            handle_call(state, &mut stream, device_id, calls, header).await?;
        }
        "upload_attachment" => {
            // 附件会写到本机磁盘，「仅观看」设备不能上传。
            let read_only = header["readOnly"].as_bool().unwrap_or(false);
            if state.caller(device_id, read_only).read_only {
                let error = rpc::read_only_error();
                let _ = wire::write_wire_json(&mut stream, &json!({ "ok": false, "error": error }))
                    .await;
                let _ = stream.close().await;
                return Ok(());
            }
            let sid = header["sessionId"].as_str().unwrap_or("");
            let name = header["name"].as_str().unwrap_or("attachment.bin");
            let mut bytes = Vec::new();
            loop {
                let Ok(frame) = wire::read_wire_frame(&mut stream).await else {
                    break;
                };
                let Some((&flags, body)) = frame.split_first() else {
                    break;
                };
                if bytes.len() + body.len() > helpers::MAX_ATTACHMENT_BYTES {
                    let _ = wire::write_wire_json(
                        &mut stream,
                        &json!({
                            "ok": false,
                            "error": RpcError::new(
                                ErrorCode::LimitExceeded,
                                "attachment exceeds 20 MiB limit",
                            )
                        }),
                    )
                    .await;
                    let _ = stream.close().await;
                    return Ok(());
                }
                bytes.extend_from_slice(body);
                if flags & wire::BULK_FLAG_END != 0 {
                    break;
                }
            }
            let reply = match state.attachments.save(sid, name, &bytes) {
                Ok(remote_path) => json!({ "ok": true, "remotePath": remote_path }),
                Err(error) => json!({ "ok": false, "error": error }),
            };
            let _ = wire::write_wire_json(&mut stream, &reply).await;
        }
        "fetch_transcript_image" => {
            let pid = header["remoteProjectId"].as_str().unwrap_or("");
            let sid = header["sessionId"].as_str().unwrap_or("");
            let ref_key = header["refKey"].as_str().unwrap_or("");
            let root = state
                .projects
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .find(pid)
                .map(|p| p.path.clone());
            let Some(root) = root else {
                let _ = wire::write_wire_json(
                    &mut stream,
                    &json!({
                        "ok": false,
                        "error": RpcError::new(ErrorCode::PathForbidden, "project not found")
                    }),
                )
                .await;
                let _ = stream.close().await;
                return Ok(());
            };
            let tmp_dir = state.attachments.session_dir(sid);
            match helpers::fetch_transcript_image(&root, &tmp_dir, ref_key) {
                Ok(data) => {
                    wire::write_wire_json(&mut stream, &json!({ "ok": true, "size": data.len() }))
                        .await?;
                    const CHUNK: usize = 512 * 1024;
                    if data.is_empty() {
                        wire::write_wire_frame(&mut stream, &[wire::BULK_FLAG_END]).await?;
                    } else {
                        let chunks: Vec<&[u8]> = data.chunks(CHUNK).collect();
                        for (i, ch) in chunks.iter().enumerate() {
                            let flag = if i + 1 == chunks.len() {
                                wire::BULK_FLAG_END
                            } else {
                                0
                            };
                            let mut frame = Vec::with_capacity(1 + ch.len());
                            frame.push(flag);
                            frame.extend_from_slice(ch);
                            wire::write_wire_frame(&mut stream, &frame).await?;
                        }
                    }
                }
                Err(error) => {
                    let _ =
                        wire::write_wire_json(&mut stream, &json!({ "ok": false, "error": error }))
                            .await;
                }
            }
        }
        other => {
            let _ = wire::write_wire_json(
                &mut stream,
                &json!({
                    "ok": false,
                    "error": RpcError::new(ErrorCode::Internal, format!("unknown bulk op: {other}"))
                }),
            )
            .await;
        }
    }
    let _ = stream.close().await;
    Ok(())
}

/// 执行一次 `remote.call`。主控端提前关流或断线时置取消标志，不再回结果。
async fn handle_call(
    state: Arc<AgentState>,
    stream: &mut yamux::Stream,
    device_id: Option<String>,
    calls: Arc<Semaphore>,
    header: wire::CallHeader,
) -> Result<()> {
    let caller = state.caller(device_id, header.read_only);
    let size = header.params_len.saturating_add(header.body_len);
    if size > REMOTE_CALL_MAX {
        return reply_call(
            stream,
            Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "request exceeds the size limit",
            )),
        )
        .await;
    }
    let mut params = wire::read_content(stream, size).await?;
    let body = params.split_off(header.params_len);
    let params: Value = serde_json::from_slice(&params)?;
    let _permit = calls.acquire().await?;
    let cancel = caller.cancel.clone();
    let mut work = tokio::task::spawn_blocking(move || {
        rpc::dispatch(&state, &caller, &header.method, params, body)
    });
    // 请求发完后主控端不再发数据，此时读到任何结果都说明它已放弃。
    let mut probe = [0u8; 1];
    let done = tokio::select! {
        done = &mut work => done,
        _ = stream.read(&mut probe) => {
            cancel.store(true, Ordering::Release);
            // 等它真正停下再放出并发名额。
            let _ = work.await;
            return Ok(());
        }
    };
    let done = done.unwrap_or_else(|_| {
        Err(RpcError::new(
            ErrorCode::Internal,
            "the request handler stopped unexpectedly",
        ))
    });
    reply_call(stream, done).await
}

async fn reply_call(stream: &mut yamux::Stream, done: Result<Reply, RpcError>) -> Result<()> {
    let encoded = done.and_then(|reply| {
        let result = serde_json::to_vec(&reply.result)
            .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
        if result.len().saturating_add(reply.body.len()) > REMOTE_CALL_MAX {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "result exceeds the size limit",
            ));
        }
        Ok((result, reply.body))
    });
    match encoded {
        Ok((result, body)) => {
            let head = wire::CallReply {
                ok: true,
                error: None,
                result_len: result.len(),
                body_len: body.len(),
            };
            wire::write_wire_json(stream, &head).await?;
            wire::write_content(stream, &[&result, &body]).await?;
        }
        Err(error) => {
            let head = wire::CallReply {
                ok: false,
                error: Some(error),
                result_len: 0,
                body_len: 0,
            };
            wire::write_wire_json(stream, &head).await?;
        }
    }
    Ok(())
}
