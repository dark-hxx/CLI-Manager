//! 宿主桥接 → 主控端 → TLS → 被控端的整条链路，宿主一侧用最小实现代替。
mod git;

use super::*;
use crate::agent::{AgentState, admin_ipc::AdminReq, rpc::testing, serve_on_listener};
use clim_plugin_sdk::bridge::{
    BULK_WINDOW, Frame, FrameKind, REMOTE_CALL_CHUNK, TERM_WINDOW,
    terminal_v2::{TerminalOpenMode, TerminalOpenReq},
};
use std::{
    io::{PipeReader, PipeWriter, pipe},
    sync::atomic::AtomicU32,
};
use tokio::net::TcpListener;

/// 按协议收发的最小宿主：发 DATA 前等额度，收 DATA 后补窗。
struct FakeHost {
    out: PipeWriter,
    input: PipeReader,
    next_stream: AtomicU32,
}

impl FakeHost {
    fn send(&mut self, stream_id: u32, kind: FrameKind, flags: u8, payload: Vec<u8>) {
        Frame {
            stream_id,
            kind,
            flags,
            payload,
        }
        .encode(&mut self.out)
        .unwrap();
    }

    /// 下一帧与某条流有关的内容；事件等其他帧跳过。
    fn recv(&mut self, stream_id: u32) -> Frame {
        loop {
            let frame = Frame::decode(&mut self.input).unwrap();
            if frame.stream_id == stream_id {
                return frame;
            }
        }
    }

    /// 打开一条流，返回流编号与应答。
    fn open(&mut self, method: &str, params: Value) -> (u32, Value) {
        let id = self.next_stream.fetch_add(2, Ordering::Relaxed);
        let req = json!({ "id": 0, "method": method, "params": params });
        self.send(id, FrameKind::Req, 0, serde_json::to_vec(&req).unwrap());
        let reply = self.recv(id);
        assert_eq!(reply.kind, FrameKind::Resp);
        (id, serde_json::from_slice(&reply.payload).unwrap())
    }

    /// 不开流的普通请求；期间推送的事件跳过。
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = u64::from(self.next_stream.fetch_add(2, Ordering::Relaxed));
        let req = json!({ "id": id, "method": method, "params": params });
        self.send(0, FrameKind::Req, 0, serde_json::to_vec(&req).unwrap());
        loop {
            let frame = self.recv(0);
            if frame.kind == FrameKind::Resp {
                let reply: Value = serde_json::from_slice(&frame.payload).unwrap();
                assert_eq!(reply["id"], id);
                return reply;
            }
        }
    }

    /// 发送内容并收下全部回传，返回拼好的 DATA（到结束标志或对端关流为止）。
    fn exchange(&mut self, id: u32, window: u32, content: &[u8]) -> Vec<Vec<u8>> {
        let mut credit = window;
        let mut chunks = content.chunks(REMOTE_CALL_CHUNK).peekable();
        if chunks.peek().is_none() {
            self.send(id, FrameKind::Data, FLAG_END_STREAM, Vec::new());
        }
        let mut got = Vec::new();
        loop {
            while let Some(chunk) = chunks.next_if(|c| c.len() as u32 <= credit) {
                credit -= chunk.len() as u32;
                let flags = if chunks.peek().is_none() {
                    FLAG_END_STREAM
                } else {
                    0
                };
                self.send(id, FrameKind::Data, flags, chunk.to_vec());
            }
            let frame = self.recv(id);
            match frame.kind {
                FrameKind::Window => {
                    credit += u32::from_be_bytes(frame.payload.try_into().unwrap());
                }
                FrameKind::Data => {
                    let size = frame.payload.len() as u32;
                    self.send(id, FrameKind::Window, 0, size.to_be_bytes().to_vec());
                    got.push(frame.payload);
                    if frame.flags & FLAG_END_STREAM != 0 {
                        return got;
                    }
                }
                FrameKind::Close => return got,
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn call(
        &mut self,
        host_id: &str,
        method: &str,
        params: Value,
        body: &[u8],
    ) -> Result<(Value, Vec<u8>), RpcError> {
        let mut content = serde_json::to_vec(&params).unwrap();
        let params_len = content.len();
        content.extend_from_slice(body);
        let (id, reply) = self.open(
            REMOTE_CALL,
            json!({
                "hostId": host_id,
                "method": method,
                "paramsLen": params_len,
                "bodyLen": body.len(),
            }),
        );
        assert_eq!(reply["result"]["accepted"], true, "{reply}");
        let got = self.exchange(id, BULK_WINDOW, &content);
        let head: wire::CallReply = serde_json::from_slice(&got[0]).unwrap();
        if let Some(error) = head.error {
            return Err(error);
        }
        let mut result = got[1..].concat();
        let body = result.split_off(head.result_len);
        assert_eq!(body.len(), head.body_len);
        Ok((serde_json::from_slice(&result).unwrap(), body))
    }
}

struct Linked {
    agent: Arc<AgentState>,
    engine: ClientEngine,
    host: FakeHost,
    host_id: String,
    project_id: String,
    _dirs: [tempfile::TempDir; 3],
}

/// 配对并连上一台真实被控端，桥接两端用匿名管道对接。
async fn linked() -> Result<Linked> {
    let dirs = [
        tempfile::tempdir()?,
        tempfile::tempdir()?,
        tempfile::tempdir()?,
    ];
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let agent = AgentState::load(dirs[0].path(), listener.local_addr()?)?;
    let project_id = agent
        .projects
        .lock()
        .unwrap()
        .add(dirs[1].path(), Some("demo".into()), false)?
        .id;
    let server = agent.clone();
    tokio::spawn(async move { serve_on_listener(server, listener).await });
    let pair = agent.handle_admin(AdminReq {
        method: "pair".into(),
        params: json!({ "ttl": 120 }),
    });
    let uri = pair.result.unwrap()["uri"].as_str().unwrap().to_owned();
    let engine = ClientEngine::load(dirs[2].path())?;
    let pairing = engine.clone();
    let saved = tokio::task::spawn_blocking(move || pairing.pair_and_save(&uri, None)).await??;
    tokio::time::timeout(Duration::from_secs(5), async {
        while engine.saved_hosts()[0].state != RemoteHostState::Online {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    let (from_host, out) = pipe()?;
    let (input, to_host) = pipe()?;
    let client = BridgeClient::over(from_host, to_host)?;
    let serving = engine.clone();
    thread::spawn(move || serving.serve_bridge_loop(client));
    Ok(Linked {
        agent,
        engine,
        host: FakeHost {
            out,
            input,
            next_stream: AtomicU32::new(1),
        },
        host_id: saved.host_id,
        project_id,
        _dirs: dirs,
    })
}

/// 宿主一侧是阻塞读写，放到单独线程里跑。
async fn with_host(test: fn(&mut Linked)) -> Result<()> {
    let mut linked = linked().await?;
    tokio::time::timeout(
        Duration::from_secs(30),
        tokio::task::spawn_blocking(move || {
            test(&mut linked);
            linked.engine.disconnect_host(&linked.host_id);
        }),
    )
    .await??;
    Ok(())
}

#[tokio::test]
async fn calls_carry_more_than_the_flow_window_in_both_directions() -> Result<()> {
    with_host(|t| {
        let body: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
        // 参数超过单条控制帧上限也要能带过去。
        let long = "长".repeat(400 * 1024);
        let (result, back) = t
            .host
            .call(&t.host_id, "test.echo", json!({ "text": long }), &body)
            .unwrap();
        assert_eq!(result["params"]["text"], long);
        assert!(result["device"].is_string());
        assert!(back == body, "body changed on the way");

        let (_, empty) = t
            .host
            .call(&t.host_id, "test.echo", Value::Null, b"")
            .unwrap();
        assert!(empty.is_empty());
    })
    .await
}

#[tokio::test]
async fn view_only_devices_cannot_start_upload_or_change_anything() -> Result<()> {
    with_host(|t| {
        t.agent.default_read_only.store(true, Ordering::Release);
        let refused = ErrorCode::ReadOnly as i32;
        t.host
            .call(&t.host_id, "test.echo", Value::Null, b"")
            .unwrap();
        let err = t
            .host
            .call(&t.host_id, "test.change", Value::Null, b"")
            .unwrap_err();
        assert_eq!(err.code, refused);

        let open = TerminalOpenReq {
            host_id: t.host_id.clone(),
            remote_project_id: t.project_id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: if cfg!(windows) { "cmd" } else { "sh" }.into(),
                resume_native_id: None,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        };
        let open = serde_json::to_value(open).unwrap();
        let (_, reply) = t.host.open("terminal.open", open);
        assert_eq!(reply["error"]["code"], refused, "{reply}");
        assert!(t.agent.ptys.lock().unwrap().list().is_empty());

        let (id, reply) = t.host.open(
            "telemetry.upload_attachment",
            json!({ "hostId": t.host_id, "sessionId": "s", "name": "a.png" }),
        );
        assert_eq!(reply["result"]["accepted"], true, "{reply}");
        let got = t.host.exchange(id, BULK_WINDOW, b"\x89PNG\r\n\x1a\nx");
        let done: Value = serde_json::from_slice(&got.concat()).unwrap();
        assert_eq!(done["error"]["code"], refused, "{done}");
    })
    .await
}

/// 主控端自己把主机设成「仅观看」时，请求在被控端同样按只读处理。
#[tokio::test]
async fn a_host_marked_view_only_locally_is_enforced_by_the_remote_side() -> Result<()> {
    with_host(|t| {
        {
            let mut st = t.engine.state.lock().unwrap();
            st.hosts.get_mut(&t.host_id).unwrap().saved.read_only = true;
        }
        let err = t
            .host
            .call(&t.host_id, "test.change", Value::Null, b"")
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::ReadOnly as i32);
        assert!(t.engine.saved_hosts()[0].read_only);
    })
    .await
}

#[tokio::test]
async fn closing_the_stream_cancels_the_remote_work() -> Result<()> {
    with_host(|t| {
        let (id, _) = t.host.open(
            REMOTE_CALL,
            json!({ "hostId": t.host_id, "method": "test.wait", "paramsLen": 4, "bodyLen": 0 }),
        );
        t.host
            .send(id, FrameKind::Data, FLAG_END_STREAM, b"null".to_vec());
        thread::sleep(Duration::from_millis(100));
        assert!(!testing::CANCELLED.load(Ordering::Acquire));
        t.host.send(id, FrameKind::Close, 0, Vec::new());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !testing::CANCELLED.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "still running");
            thread::sleep(Duration::from_millis(5));
        }
    })
    .await
}

#[tokio::test]
async fn older_peers_and_unknown_methods_are_reported_as_unsupported() -> Result<()> {
    with_host(|t| {
        let unsupported = ErrorCode::Unsupported as i32;
        let err = t
            .host
            .call(&t.host_id, "test.nope", Value::Null, b"")
            .unwrap_err();
        assert_eq!(err.code, unsupported);
        {
            let mut st = t.engine.state.lock().unwrap();
            // 旧版对端的握手里没有能力列表。
            st.hosts.get_mut(&t.host_id).unwrap().features.clear();
        }
        let err = t
            .host
            .call(&t.host_id, "test.echo", Value::Null, b"")
            .unwrap_err();
        assert_eq!(err.code, unsupported);
        let err = t
            .host
            .call("missing", "test.echo", Value::Null, b"")
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::HostOffline as i32);
    })
    .await
}

/// 终端输入累计超过初始窗口后曾经停住，因为插件从不补窗。
#[tokio::test]
async fn terminal_input_keeps_flowing_past_the_initial_window() -> Result<()> {
    with_host(|t| {
        let open = TerminalOpenReq {
            host_id: t.host_id.clone(),
            remote_project_id: t.project_id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: if cfg!(windows) { "cmd" } else { "sh" }.into(),
                resume_native_id: None,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        };
        let (id, reply) = t
            .host
            .open("terminal.open", serde_json::to_value(open).unwrap());
        let session = reply["result"]["sessionId"].as_str().unwrap().to_owned();
        let mut credit = TERM_WINDOW;
        let mut sent = 0;
        // 被控端会忽略未知类型的帧，用它累计字节，不依赖 Shell 的处理速度。
        let filler = [b'?'; 4096];
        while sent < 2 * TERM_WINDOW {
            if credit < filler.len() as u32 {
                let frame = t.host.recv(id);
                match frame.kind {
                    FrameKind::Window => {
                        credit += u32::from_be_bytes(frame.payload.try_into().unwrap());
                    }
                    FrameKind::Data => {
                        let size = frame.payload.len() as u32;
                        t.host
                            .send(id, FrameKind::Window, 0, size.to_be_bytes().to_vec());
                    }
                    other => panic!("unexpected {other:?}"),
                }
                continue;
            }
            t.host.send(id, FrameKind::Data, 0, filler.to_vec());
            credit -= filler.len() as u32;
            sent += filler.len() as u32;
        }
        t.agent.ptys.lock().unwrap().kill(&session);
    })
    .await
}

#[tokio::test]
async fn reattaching_replays_more_than_the_flow_window() -> Result<()> {
    with_host(|t| {
        let mut req = TerminalOpenReq {
            host_id: t.host_id.clone(),
            remote_project_id: t.project_id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: if cfg!(windows) { "cmd" } else { "sh" }.into(),
                resume_native_id: None,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        };
        let (_, reply) = t
            .host
            .open("terminal.open", serde_json::to_value(&req).unwrap());
        let session = reply["result"]["sessionId"].as_str().unwrap().to_owned();
        let filler: Vec<u8> = (0..TERM_WINDOW + 50_000).map(|i| (i % 251) as u8).collect();
        let sess = t.agent.ptys.lock().unwrap().get(&session).unwrap();
        sess.fill_replay(&filler);
        req.mode = TerminalOpenMode::Attach {
            session_id: session.clone(),
            last_acked_seq: 0,
        };
        let (id, reply) = t
            .host
            .open("terminal.open", serde_json::to_value(&req).unwrap());
        assert_eq!(reply["result"]["truncated"], false, "{reply}");
        let mut output = Vec::new();
        while !output.ends_with(&filler) {
            let frame = t.host.recv(id);
            assert_eq!(frame.kind, FrameKind::Data);
            let size = frame.payload.len() as u32;
            t.host
                .send(id, FrameKind::Window, 0, size.to_be_bytes().to_vec());
            if frame.payload[0] == b'O' {
                output.extend_from_slice(&frame.payload[9..]);
                let seq = u64::from_be_bytes(frame.payload[1..9].try_into().unwrap());
                assert_eq!(seq, output.len() as u64);
            }
        }
        t.agent.ptys.lock().unwrap().kill(&session);
    })
    .await
}

#[tokio::test]
async fn host_can_refresh_shared_projects_over_the_bridge() -> Result<()> {
    with_host(|t| {
        // 没有接上被控端时说明不支持。
        let reply = t.host.request("workspace.shared_projects", json!({}));
        assert_eq!(reply["error"]["code"], ErrorCode::Unsupported as i32);

        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let agent = EmbeddedAgent::start_auto(dir.path()).unwrap();
        agent.stop_listener();
        let row = |group: &str| json!({ "id": 7, "name": "api", "group": [group] });
        let mut first = clim_plugin_sdk::ProjectRef::deserialize(row("Old")).unwrap();
        first.path = work.path().display().to_string();
        assert_eq!(agent.add_projects_with_meta(&[first]), 1);
        t.engine.attach_agent(agent);

        let reply = t.host.request("workspace.shared_projects", json!({}));
        assert_eq!(reply["result"]["projectIds"], json!([7]));
        let rows = json!({ "projects": [row("New")] });
        let reply = t.host.request("workspace.shared_projects", rows);
        assert_eq!(reply["result"]["projectIds"], json!([7]));
        let saved = std::fs::read_to_string(dir.path().join("projects.json")).unwrap();
        assert!(saved.contains("New") && !saved.contains("Old"));
    })
    .await
}
