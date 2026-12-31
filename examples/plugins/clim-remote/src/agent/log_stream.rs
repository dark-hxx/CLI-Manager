//! `STREAM_LOG_TAIL`：把 CLI 原生日志按整行推给主控端，供对话模式与统计使用。
use super::{AgentState, locate, pty::PtySession, tailer};
use crate::{user_env, wire};
use anyhow::Result;
use clim_plugin_sdk::bridge::telemetry::{LogSubscribeReq, LogSubscribeResp};
use futures_util::{AsyncReadExt, AsyncWriteExt};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

/// 还没找到日志时多久找一次；找到后只为发现 `/clear` 之类的切换，可以慢一些。
const SEARCH: Duration = Duration::from_secs(2);
const RECHECK: Duration = Duration::from_secs(5);
/// 每隔几次把所有日期的目录都看一遍，用于续聊的旧会话。
const FULL_SEARCH: u32 = 6;

/// 正在推送的日志。
#[derive(Default)]
struct Follow {
    tailer: Option<tailer::LogTailer>,
    file: Option<PathBuf>,
    parent: Option<String>,
    files: u64,
}

impl Follow {
    fn switch(&mut self, found: locate::Found) {
        if self.file.as_ref() == Some(&found.file) {
            return;
        }
        self.files += 1;
        let (file, id) = (found.file.clone(), found.id.clone());
        match &mut self.tailer {
            Some(tailer) => tailer.switch_source(file, self.files, id),
            None => self.tailer = Some(tailer::LogTailer::open(file, self.files, id)),
        }
        self.file = Some(found.file);
        self.parent = Some(found.id);
    }
}

/// 没有 Hook 时按进程证据查找。查进程和文件较慢，放在后台线程，不耽误推送。
struct Search {
    clue: Option<(PathBuf, PathBuf)>,
    job: Option<JoinHandle<Option<locate::Found>>>,
    next: Instant,
    round: u32,
}

impl Search {
    async fn poll(
        &mut self,
        sess: &PtySession,
        tool: &str,
        current: Option<&PathBuf>,
    ) -> Option<locate::Found> {
        let (config, project) = self.clue.as_ref()?;
        if let Some(job) = self.job.take_if(|job| job.is_finished()) {
            let found = job.await.ok().flatten();
            let wait = if found.is_some() || current.is_some() {
                RECHECK
            } else {
                SEARCH
            };
            self.next = Instant::now() + wait;
            return found;
        }
        if self.job.is_none() && Instant::now() >= self.next {
            let clue = locate::Clue {
                tool: tool.to_owned(),
                config: config.clone(),
                project: project.clone(),
                root_pid: sess.root_pid,
                created_ms: sess.created_ms,
                current: current.cloned(),
            };
            self.round = self.round.wrapping_add(1);
            let everywhere = self.round.is_multiple_of(FULL_SEARCH);
            self.job = Some(tokio::task::spawn_blocking(move || {
                locate::find(&clue, everywhere)
            }));
        }
        None
    }
}

pub(super) async fn handle(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
    let req: LogSubscribeReq = wire::read_wire_json(&mut stream).await?;
    let sess = state
        .ptys
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&req.session_id)
        .filter(|sess| !sess.is_exited());
    let Some(sess) = sess else {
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
    let project = state
        .projects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .find(&sess.remote_project_id)
        .map(|project| project.path.clone());
    let mut search = Search {
        clue: user_env::cli_config(&tool).zip(project),
        job: None,
        next: Instant::now(),
        round: 0,
    };
    let hooked = |follow: &Follow| {
        let id = sess.native_parent().or_else(|| req.native_hint.clone())?;
        if follow.parent.as_ref() == Some(&id) {
            return None;
        }
        let file = tailer::locate_native_log(&tool, &id)?;
        Some(locate::Found { id, file })
    };

    let mut follow = Follow::default();
    if let Some(found) = hooked(&follow) {
        follow.switch(found);
    }
    let resp = LogSubscribeResp {
        accepted: true,
        active_file_id: follow.tailer.as_ref().map(|_| follow.files),
        native_parent: follow.parent.clone(),
    };
    wire::write_wire_json(&mut stream, &resp).await?;

    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut probe = [0u8; 64];
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            // 主控端订阅后不再发内容，读到结尾说明它已经离开。
            read = stream.read(&mut probe) => match read {
                Ok(n) if n > 0 => continue,
                _ => return Ok(()),
            },
        }
        let found = if sess.native_parent().is_some() || req.native_hint.is_some() {
            hooked(&follow)
        } else {
            search.poll(&sess, &tool, follow.file.as_ref()).await
        };
        if let Some(found) = found {
            follow.switch(found);
        }
        if let Some(tailer) = &mut follow.tailer {
            while let Ok(Some(frame)) = tailer.poll_frame() {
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
