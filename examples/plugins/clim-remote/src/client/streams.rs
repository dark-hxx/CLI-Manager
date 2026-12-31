//! 日志订阅、附件上传与对话图片回传三种桥接流。
use super::{ClientEngine, UploadProxy, open_remote_stream};
use crate::wire;
use clim_plugin_sdk::bridge::{
    BULK_WINDOW, BridgeSender, ErrorCode, FLAG_END_STREAM, RpcError,
    telemetry::{LogSubscribeReq, LogSubscribeResp},
};
use futures_util::AsyncWriteExt;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;

impl ClientEngine {
    pub(super) fn handle_bridge_log_subscribe(
        &self,
        sender: &BridgeSender,
        stream_id: u32,
        params: Value,
    ) {
        let req: LogSubscribeReq = match serde_json::from_value(params) {
            Ok(r) => r,
            Err(e) => {
                let _ = sender.respond_err(
                    stream_id,
                    0,
                    RpcError::new(
                        ErrorCode::Internal,
                        format!("invalid telemetry.subscribe_log: {e}"),
                    ),
                );
                return;
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .log_cancels
            .insert(stream_id, cancel.clone());
        sender.set_initial_credit(stream_id, BULK_WINDOW);
        let state_c = self.state.clone();
        let sender_c = sender.clone();
        self.rt.spawn(async move {
            let mut remote = match open_remote_stream(&state_c, &req.host_id).await {
                Ok(s) => s,
                Err(err) => {
                    let _ = sender_c.respond_err(stream_id, 0, err);
                    state_c
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .log_cancels
                        .remove(&stream_id);
                    return;
                }
            };
            if remote.write_all(&[wire::STREAM_LOG_TAIL]).await.is_err()
                || wire::write_wire_json(&mut remote, &req).await.is_err()
            {
                let _ = sender_c.respond_err(
                    stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "log subscribe write failed"),
                );
                state_c
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .log_cancels
                    .remove(&stream_id);
                return;
            }
            let resp: LogSubscribeResp = match wire::read_wire_json(&mut remote).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = sender_c.respond_err(
                        stream_id,
                        0,
                        RpcError::new(ErrorCode::HostOffline, format!("log subscribe failed: {e}")),
                    );
                    state_c
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .log_cancels
                        .remove(&stream_id);
                    return;
                }
            };
            let _ = sender_c.respond_ok(
                stream_id,
                0,
                serde_json::to_value(&resp).unwrap_or(Value::Null),
            );
            if !resp.accepted {
                state_c
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .log_cancels
                    .remove(&stream_id);
                let _ = sender_c.close_stream(stream_id, None);
                return;
            }
            // 日志可能很久没有新内容，定时醒来看主控端是否已经不要了。
            let mut input = wire::FrameReader::default();
            while !cancel.load(Ordering::Acquire) {
                let wait = std::time::Duration::from_millis(500);
                let Ok(read) = tokio::time::timeout(wait, input.frame(&mut remote)).await else {
                    continue;
                };
                match read {
                    Ok(frame) => {
                        if sender_c.send_data(stream_id, frame, 0).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            state_c
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .log_cancels
                .remove(&stream_id);
            let _ = sender_c.close_stream(stream_id, None);
        });
    }

    pub(super) fn handle_bridge_upload_attachment(
        &self,
        sender: &BridgeSender,
        stream_id: u32,
        params: Value,
    ) {
        let host_id = params["hostId"].as_str().unwrap_or("").to_owned();
        let session_id = params["sessionId"].as_str().unwrap_or("").to_owned();
        let name = params["name"]
            .as_str()
            .unwrap_or("attachment.bin")
            .to_owned();
        let read_only = self.view_only(&host_id);
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uploads
            .insert(stream_id, UploadProxy { tx });
        sender.set_initial_credit(stream_id, BULK_WINDOW);
        let state_c = self.state.clone();
        let sender_c = sender.clone();
        self.rt.spawn(async move {
            let mut remote = match open_remote_stream(&state_c, &host_id).await {
                Ok(s) => s,
                Err(err) => {
                    let _ = sender_c.respond_err(stream_id, 0, err);
                    state_c
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .uploads
                        .remove(&stream_id);
                    return;
                }
            };
            let header = json!({
                "op": "upload_attachment",
                "sessionId": session_id,
                "name": name,
                "readOnly": read_only,
            });
            if remote.write_all(&[wire::STREAM_BULK]).await.is_err()
                || wire::write_wire_json(&mut remote, &header).await.is_err()
            {
                let _ = sender_c.respond_err(
                    stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "bulk upload header failed"),
                );
                state_c
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .uploads
                    .remove(&stream_id);
                return;
            }
            // Respond immediately so host Bridge::open_stream does not deadlock
            // waiting for RESP before streaming upload DATA chunks.
            let _ = sender_c.respond_ok(stream_id, 0, json!({ "accepted": true }));
            while let Some((chunk, end)) = rx.recv().await {
                let mut frame = Vec::with_capacity(1 + chunk.len());
                frame.push(if end { wire::BULK_FLAG_END } else { 0 });
                frame.extend_from_slice(&chunk);
                if wire::write_wire_frame(&mut remote, &frame).await.is_err() {
                    break;
                }
                if end {
                    break;
                }
            }
            state_c
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .uploads
                .remove(&stream_id);
            let result_json = match wire::read_wire_json::<_, Value>(&mut remote).await {
                Ok(resp) => resp,
                Err(e) => json!({
                    "ok": false,
                    "error": RpcError::new(ErrorCode::HostOffline, format!("upload reply failed: {e}"))
                }),
            };
            if let Ok(bytes) = serde_json::to_vec(&result_json) {
                let _ = sender_c.send_data(stream_id, bytes, FLAG_END_STREAM);
            }
            let _ = sender_c.close_stream(stream_id, None);
        });
    }

    pub(super) fn handle_bridge_fetch_image(
        &self,
        sender: &BridgeSender,
        stream_id: u32,
        params: Value,
    ) {
        let host_id = params["hostId"].as_str().unwrap_or("").to_owned();
        let remote_project_id = params["remoteProjectId"].as_str().unwrap_or("").to_owned();
        let session_id = params["sessionId"].as_str().unwrap_or("").to_owned();
        let ref_key = params["refKey"].as_str().unwrap_or("").to_owned();
        sender.set_initial_credit(stream_id, BULK_WINDOW);
        let state_c = self.state.clone();
        let sender_c = sender.clone();
        self.rt.spawn(async move {
            let mut remote = match open_remote_stream(&state_c, &host_id).await {
                Ok(s) => s,
                Err(err) => {
                    let _ = sender_c.respond_err(stream_id, 0, err);
                    return;
                }
            };
            let header = json!({
                "op": "fetch_transcript_image",
                "remoteProjectId": remote_project_id,
                "sessionId": session_id,
                "refKey": ref_key,
            });
            if remote.write_all(&[wire::STREAM_BULK]).await.is_err()
                || wire::write_wire_json(&mut remote, &header).await.is_err()
            {
                let _ = sender_c.respond_err(
                    stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "fetch image header failed"),
                );
                return;
            }
            match wire::read_wire_json::<_, Value>(&mut remote).await {
                Ok(resp) if resp["ok"].as_bool() == Some(true) => {
                    let _ = sender_c.respond_ok(
                        stream_id,
                        0,
                        json!({ "size": resp["size"].as_u64().unwrap_or(0) }),
                    );
                }
                Ok(resp) => {
                    let err: RpcError = serde_json::from_value(resp["error"].clone())
                        .unwrap_or_else(|_| RpcError::new(ErrorCode::PathForbidden, "image error"));
                    let _ = sender_c.respond_err(stream_id, 0, err);
                    return;
                }
                Err(e) => {
                    let _ = sender_c.respond_err(
                        stream_id,
                        0,
                        RpcError::new(ErrorCode::HostOffline, format!("fetch image failed: {e}")),
                    );
                    return;
                }
            }
            loop {
                let Ok(frame) = wire::read_wire_frame(&mut remote).await else {
                    break;
                };
                let Some((&flags, body)) = frame.split_first() else {
                    break;
                };
                let bridge_flag = if flags & wire::BULK_FLAG_END != 0 {
                    FLAG_END_STREAM
                } else {
                    0
                };
                if sender_c
                    .send_data(stream_id, body.to_vec(), bridge_flag)
                    .is_err()
                {
                    break;
                }
                if bridge_flag != 0 {
                    break;
                }
            }
            let _ = sender_c.close_stream(stream_id, None);
        });
    }
}
