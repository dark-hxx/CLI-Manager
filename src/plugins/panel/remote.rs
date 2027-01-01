//! 远程工作区插件的桥接：主机列表、会话、日志流与附件上传。
use crate::plugins::remote_bridge::{StreamHandle, StreamItem};
use crate::workspace::Workspace;
use gpui::{AppContext as _, Context};
use std::time::Duration;

const RENAME_HOST: &str = "workspace.rename_host";

/// 共享项目的同步进度。
pub(super) struct Shared {
    revision: u64,
    busy: bool,
}

const SHARED_PROJECTS: &str = "workspace.shared_projects";

/// 把日志帧写进缓冲，直到流关闭或标签关闭。
fn follow_log(
    stream: &StreamHandle,
    buffer: &std::sync::Weak<std::sync::RwLock<crate::remote::RemoteLogBuffer>>,
    notify: &async_channel::Sender<()>,
) {
    loop {
        let item = stream.recv_timeout(Duration::from_secs(1));
        let Some(buffer) = buffer.upgrade() else {
            return;
        };
        match item {
            Ok(StreamItem::Data { payload, .. }) => {
                if buffer
                    .write()
                    .is_ok_and(|mut log| log.apply_frame(&payload))
                {
                    let _ = notify.try_send(());
                }
            }
            Ok(StreamItem::Closed(_)) => return,
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => return,
        }
    }
}

impl Workspace {
    /// 本机项目树变化后，把已共享项目的名称、文件夹、图标等同步给远程插件。
    ///
    /// 先向插件取已共享的编号，只发送这些项目，未共享的项目不离开宿主。旧版插件不认识这个
    /// 请求，忽略即可，用户仍可重新共享。
    pub(super) fn sync_shared_projects(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self.workspace_revision() else {
            return;
        };
        for id in self.plugins.remote_watched.clone() {
            if self
                .plugins
                .remote_shared
                .get(&id)
                .is_some_and(|s| s.busy || s.revision == revision)
            {
                continue;
            }
            let Some(bridge) = crate::remote::link::bridge(&id) else {
                continue;
            };
            let state = Shared {
                revision,
                busy: true,
            };
            self.plugins.remote_shared.insert(id.clone(), state);
            let asking = bridge.clone();
            let ask = cx.background_spawn(async move {
                let reply = asking
                    .call(
                        SHARED_PROJECTS,
                        serde_json::json!({ "projectWrite": true }),
                        Duration::from_secs(5),
                    )
                    .ok()?;
                let ids = |key: &str| {
                    serde_json::from_value::<Vec<u64>>(reply[key].clone()).unwrap_or_default()
                };
                Some((ids("projectIds"), ids("folderIds")))
            });
            cx.spawn(async move |view, cx| {
                if let Some((projects, folders)) = ask
                    .await
                    .filter(|(projects, folders)| !projects.is_empty() || !folders.is_empty())
                    && let Ok(mut params) = view.read_with(cx, |ui, _| {
                        crate::plugins::exchange::shared_tree(&ui.prefs, &projects, &folders)
                    })
                {
                    // 插件据此区分「目录已删除」和「询问之后才新建」。
                    params["askedFolders"] = serde_json::json!(folders);
                    cx.background_spawn(async move {
                        let _ = bridge.call(SHARED_PROJECTS, params, Duration::from_secs(10));
                    })
                    .await;
                }
                let _ = view.update(cx, |ui, _| {
                    if let Some(s) = ui.plugins.remote_shared.get_mut(&id) {
                        s.busy = false;
                    }
                });
            })
            .detach();
        }
    }

    pub(crate) fn sync_remote_bridges(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let active: Vec<(String, crate::plugins::remote_bridge::Bridge)> = host
            .lock()
            .ok()
            .map(|h| h.remote_workspace_plugins())
            .unwrap_or_default();
        let live_ids: std::collections::HashSet<String> =
            active.iter().map(|(id, _)| id.clone()).collect();
        let removed: Vec<String> = self
            .plugins
            .remote_watched
            .iter()
            .filter(|id| !live_ids.contains(*id))
            .cloned()
            .collect();
        for id in removed {
            self.plugins.remote_watched.remove(&id);
            self.plugins.remote_shared.remove(&id);
            self.remote.clear_plugin(&id);
        }
        for (plugin_id, bridge) in active {
            if !self.plugins.remote_watched.insert(plugin_id.clone()) {
                continue;
            }
            crate::remote::link::register(&plugin_id, bridge.clone());
            let rx = bridge.subscribe_events();
            let pid_init = plugin_id.clone();
            let b_init = bridge.clone();
            let init_hosts = cx.background_spawn(async move {
                let hosts = b_init
                    .call(
                        "workspace.list_hosts",
                        serde_json::json!({}),
                        Duration::from_secs(5),
                    )
                    .ok()?;
                serde_json::from_value::<Vec<crate::remote::RemoteHost>>(hosts["hosts"].clone())
                    .ok()
            });
            cx.spawn(async move |view, cx| {
                if let Some(hosts) = init_hosts.await {
                    let _ = view.update(cx, |ui, cx| {
                        ui.remote.set_hosts(&pid_init, hosts);
                        cx.notify();
                    });
                }
                while let Ok(ev) = rx.recv().await {
                    let _ = view.update(cx, |ui, cx| ui.on_remote_event(&plugin_id, ev, cx));
                }
                crate::remote::link::unregister(&plugin_id, &bridge);
                let _ = view.update(cx, |ui, cx| {
                    ui.plugins.remote_watched.remove(&plugin_id);
                    ui.plugins.remote_shared.remove(&plugin_id);
                    ui.remote.clear_plugin(&plugin_id);
                    ui.sync_remote_hosts(&plugin_id);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(crate) fn remote_connect_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.connect_host",
            serde_json::json!({ "hostId": host_id }),
            cx,
        );
    }

    pub(crate) fn remote_disconnect_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.disconnect_host",
            serde_json::json!({ "hostId": host_id }),
            cx,
        );
    }

    /// 名称存在插件里，成功后由 `workspace.hosts_changed` 带回；留空恢复对方的电脑名。
    pub(crate) fn remote_rename_host(
        &mut self,
        plugin_id: String,
        host_id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            RENAME_HOST,
            serde_json::json!({ "hostId": host_id, "name": name }),
            cx,
        );
    }

    /// 主机列表变化后，让已打开的标签跟着换名，并收起已不存在的主机的改名框。
    pub(crate) fn sync_remote_hosts(&mut self, plugin_id: &str) {
        for tab in &mut self.tabs {
            let Some(meta) = tab.remote.as_mut().filter(|m| m.plugin_id == plugin_id) else {
                continue;
            };
            let Some(host) = self.remote.find_host(plugin_id, &meta.host_id) else {
                continue;
            };
            if host.label == meta.host_label {
                continue;
            }
            let title = |label: &str| format!("{} ({label})", meta.project_name);
            // 用户自己改过的标签名不动。
            if tab.title.as_deref() == Some(title(&meta.host_label).as_str()) {
                tab.title = Some(title(&host.label));
            }
            tab.shell_label = format!("{} · {}", host.label, meta.tool_name);
            meta.host_label = host.label.clone();
        }
        if self
            .tree_edit
            .as_ref()
            .and_then(|e| e.remote.as_ref())
            .is_some_and(|e| {
                e.plugin_id == plugin_id && self.remote.find_host(plugin_id, &e.host_id).is_none()
            })
        {
            self.tree_edit = None;
            self.preedit.clear();
        }
    }

    pub(crate) fn remote_terminate_session(
        &mut self,
        plugin_id: String,
        host_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.call_remote_rpc(
            plugin_id,
            "workspace.terminate_session",
            serde_json::json!({ "hostId": host_id, "sessionId": session_id }),
            cx,
        );
    }

    pub(crate) fn fetch_remote_git_branch(
        &mut self,
        tab_id: u64,
        plugin_id: String,
        host_id: String,
        remote_project_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let work = cx.background_spawn(async move {
            let bridge = host_arc
                .lock()
                .ok()
                .and_then(|h| h.plugin_bridge(&plugin_id).cloned())?;
            let resp = bridge
                .call(
                    "telemetry.git_branch",
                    serde_json::json!({
                        "hostId": host_id,
                        "remoteProjectId": remote_project_id,
                    }),
                    Duration::from_secs(10),
                )
                .ok()?;
            resp["branch"].as_str().map(str::to_owned)
        });
        cx.spawn(async move |view, cx| {
            let branch = work.await;
            let _ = view.update(cx, |ui, cx| {
                if let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Some(meta) = &mut tab.remote
                {
                    meta.git_branch = branch;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_remote_log_stream(
        &mut self,
        tab_id: u64,
        plugin_id: String,
        host_id: String,
        session_id: String,
        tool_name: String,
        log_buffer: std::sync::Arc<std::sync::RwLock<crate::remote::RemoteLogBuffer>>,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let buf_weak = std::sync::Arc::downgrade(&log_buffer);
        let (notify_tx, notify_rx) = async_channel::bounded::<()>(1);
        std::thread::Builder::new()
            .name(format!("remote-log-{tab_id}"))
            .spawn(move || {
                // 断线或插件重启后重新订阅，标签关闭（缓冲释放）才结束。重连后对方从头发一遍。
                while buf_weak.strong_count() > 0 {
                    let bridge = host_arc
                        .lock()
                        .ok()
                        .and_then(|h| h.plugin_bridge(&plugin_id).cloned());
                    if let Some(bridge) = bridge
                        && let Ok((stream, resp)) = bridge.open_stream(
                            "telemetry.subscribe_log",
                            serde_json::json!({
                                "hostId": host_id,
                                "sessionId": session_id,
                                "tool": tool_name,
                            }),
                            crate::plugins::remote_bridge::BULK_WINDOW,
                            Duration::from_secs(10),
                        )
                    {
                        // 会话已结束。
                        if resp["accepted"].as_bool() != Some(true) {
                            return;
                        }
                        follow_log(&stream, &buf_weak, &notify_tx);
                        stream.close(None);
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            })
            .ok();
        cx.spawn(async move |view, cx| {
            while notify_rx.recv().await.is_ok() {
                if view
                    .update(cx, |ui, cx| {
                        ui.refresh_linked_estimate();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn remote_upload_attachment(
        &self,
        plugin_id: &str,
        host_id: &str,
        session_id: &str,
        name: &str,
        bytes: &[u8],
    ) -> anyhow::Result<String> {
        anyhow::ensure!(
            bytes.len() <= crate::remote::REMOTE_IMAGE_MAX_BYTES,
            "attachment exceeds 20 MiB limit"
        );
        let host_arc = self
            .plugins
            .host
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Plugin host unavailable"))?;
        let bridge = host_arc
            .lock()
            .ok()
            .and_then(|h| h.plugin_bridge(plugin_id).cloned())
            .ok_or_else(|| anyhow::anyhow!("Plugin bridge unavailable"))?;
        let (stream, resp) = bridge.open_stream(
            "telemetry.upload_attachment",
            serde_json::json!({
                "hostId": host_id,
                "sessionId": session_id,
                "name": name,
            }),
            crate::plugins::remote_bridge::BULK_WINDOW,
            Duration::from_secs(10),
        )?;
        anyhow::ensure!(
            resp["accepted"].as_bool() == Some(true),
            "upload stream rejected"
        );
        const CHUNK: usize = 512 * 1024;
        if bytes.is_empty() {
            stream.send_data(Vec::new(), crate::plugins::remote_bridge::FLAG_END_STREAM)?;
        } else {
            let chunks: Vec<&[u8]> = bytes.chunks(CHUNK).collect();
            for (i, ch) in chunks.iter().enumerate() {
                let flag = if i + 1 == chunks.len() {
                    crate::plugins::remote_bridge::FLAG_END_STREAM
                } else {
                    0
                };
                stream.send_data(ch.to_vec(), flag)?;
            }
        }
        match stream.recv()? {
            crate::plugins::remote_bridge::StreamItem::Data { payload, .. } => {
                let v: serde_json::Value = serde_json::from_slice(&payload)?;
                if v["ok"].as_bool() == Some(true)
                    && let Some(path) = v["remotePath"].as_str()
                {
                    return Ok(path.to_owned());
                }
                anyhow::bail!(
                    "{}",
                    v["error"]["message"].as_str().unwrap_or("upload failed")
                )
            }
            crate::plugins::remote_bridge::StreamItem::Closed(_) => {
                anyhow::bail!("upload stream closed before reply")
            }
        }
    }

    fn call_remote_rpc(
        &mut self,
        plugin_id: String,
        method: &'static str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(host_arc) = self.plugins.host.clone() else {
            return;
        };
        let work = cx.background_spawn(async move {
            let bridge = host_arc
                .lock()
                .ok()
                .and_then(|h| h.plugin_bridge(&plugin_id).cloned())
                .ok_or_else(|| anyhow::anyhow!("Plugin bridge unavailable"))?;
            bridge.call(method, params, Duration::from_secs(10))
        });
        cx.spawn(async move |view, cx| {
            if let Err(err) = work.await {
                let _ = view.update(cx, |ui, cx| {
                    let message = format!("{err:#}");
                    // 旧版插件不认识改名请求。
                    let outdated =
                        method == RENAME_HOST && message.contains("unknown bridge method");
                    let message = if outdated {
                        ui.t(
                            "请先更新「局域网远程」插件，再修改主机名称",
                            "Update the LAN Remote plugin to rename hosts",
                        )
                        .to_owned()
                    } else {
                        message
                    };
                    ui.show(message, cx);
                });
            }
        })
        .detach();
    }
}
