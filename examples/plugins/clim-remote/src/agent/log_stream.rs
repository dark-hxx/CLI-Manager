//! `STREAM_LOG_TAIL`：把 CLI 原生日志按整行推给主控端，供对话模式与统计使用。
use super::{AgentState, tailer};
use crate::wire;
use anyhow::Result;
use clim_plugin_sdk::bridge::telemetry::{LogSubscribeReq, LogSubscribeResp};
use futures_util::AsyncWriteExt;
use std::{sync::Arc, time::Duration};

pub(super) async fn handle(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
    let req: LogSubscribeReq = wire::read_wire_json(&mut stream).await?;
    let Some(sess) = state
        .ptys
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&req.session_id)
    else {
        let resp = LogSubscribeResp {
            accepted: false,
            active_file_id: None,
            native_parent: None,
        };
        let _ = wire::write_wire_json(&mut stream, &resp).await;
        return Ok(());
    };
    let tool = if req.tool.is_empty() {
        sess.tool.clone()
    } else {
        req.tool.clone()
    };
    let mut next_file_id = 1u64;
    let mut active_parent: Option<String> = None;
    let mut tailer: Option<tailer::LogTailer> = None;

    let initial_parent = sess.native_parent().or(req.native_hint.clone());
    if let Some(ref p) = initial_parent
        && let Some(path) = tailer::locate_native_log(&tool, p)
    {
        tailer = Some(tailer::LogTailer::open(path, next_file_id, p.clone()));
        active_parent = Some(p.clone());
        next_file_id += 1;
    }

    let resp = LogSubscribeResp {
        accepted: true,
        active_file_id: tailer.as_ref().map(|_| next_file_id - 1),
        native_parent: active_parent.clone(),
    };
    wire::write_wire_json(&mut stream, &resp).await?;

    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let current_parent = sess.native_parent().or_else(|| req.native_hint.clone());
        if let Some(ref p) = current_parent
            && active_parent.as_deref() != Some(p.as_str())
            && let Some(path) = tailer::locate_native_log(&tool, p)
        {
            match &mut tailer {
                Some(t) => t.switch_source(path, next_file_id, p.clone()),
                None => tailer = Some(tailer::LogTailer::open(path, next_file_id, p.clone())),
            }
            active_parent = Some(p.clone());
            next_file_id += 1;
        }
        if let Some(ref mut t) = tailer {
            while let Ok(Some(frame)) = t.poll_frame() {
                if wire::write_wire_frame(&mut stream, &frame).await.is_err() {
                    return Ok(());
                }
            }
        }
        if sess.is_exited() {
            break;
        }
    }
    let _ = stream.close().await;
    Ok(())
}
