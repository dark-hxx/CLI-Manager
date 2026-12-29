//! Headless remote agent CLI (`serve`, `pair`, `projects`, `devices`,
//! `sessions`, `hooks`, `hook-callback`) and TLS 1.3 + yamux server loop.
pub mod admin_ipc;
pub mod devices;
pub mod helpers;
pub mod hooks;
pub mod projects;
pub mod pty;
pub mod tailer;

use crate::{
    tls::{self, IdentityKey},
    wire::{
        self, ClientHello, ControlMsg, PairReq, PairResp, PairUri, ServerHello, WireEvent,
        WireRpcReq, WireRpcResp,
    },
};
use anyhow::{Context, Result, bail, ensure};
use clim_plugin_sdk::bridge::{
    ErrorCode, RpcError,
    telemetry::{LogSubscribeReq, LogSubscribeResp},
    terminal_v2::{TerminalOpenMode, TerminalOpenReq, TerminalOpenResp},
};
use futures_util::{AsyncReadExt, AsyncWriteExt};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::broadcast,
};
use tokio_rustls::TlsAcceptor;
use tokio_util::compat::TokioAsyncReadCompatExt;

pub struct AgentState {
    pub host_id: String,
    pub host_label: String,
    pub bind_addr: SocketAddr,
    pub identity: IdentityKey,
    pub projects: Mutex<projects::ProjectStore>,
    pub devices: Mutex<devices::DeviceStore>,
    pub pairing: Mutex<devices::PairingManager>,
    pub ptys: Mutex<pty::PtyManager>,
    pub attachments: helpers::AttachmentStore,
    pub hooks_tx: broadcast::Sender<WireEvent>,
}

impl AgentState {
    pub fn load(data_dir: &Path, bind_addr: SocketAddr) -> Result<Arc<Self>> {
        tls::ensure_crypto_ready()?;
        fs_ensure_dir(data_dir)?;
        let identity = IdentityKey::load_or_create(&data_dir.join("identity.key"))?;
        let host_id = format!("h-{}", identity.fingerprint_short());
        let host_label = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "clim-host".into());
        let projects = projects::ProjectStore::load(data_dir)?;
        let devices = devices::DeviceStore::load(data_dir)?;
        let (hooks_tx, _) = broadcast::channel(128);
        Ok(Arc::new(Self {
            host_id,
            host_label,
            bind_addr,
            identity,
            projects: Mutex::new(projects),
            devices: Mutex::new(devices),
            pairing: Mutex::new(devices::PairingManager::default()),
            ptys: Mutex::new(pty::PtyManager::default()),
            attachments: helpers::AttachmentStore::new(data_dir),
            hooks_tx,
        }))
    }

    pub fn handle_admin(&self, req: admin_ipc::AdminReq) -> admin_ipc::AdminResp {
        let res: Result<Value> = (|| match req.method.as_str() {
            "pair" => {
                let ttl = req.params["ttl"].as_u64().unwrap_or(120);
                let ch = self
                    .pairing
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .start(Duration::from_secs(ttl))
                    .map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.message))?;
                let uri = PairUri {
                    addr: self.bind_addr.to_string(),
                    fingerprint_hex: self.identity.fingerprint_hex(),
                    code: ch.code.clone(),
                };
                Ok(json!({
                    "code": ch.code,
                    "addr": self.bind_addr.to_string(),
                    "fingerprint": self.identity.fingerprint_hex(),
                    "fingerprintShort": self.identity.fingerprint_short(),
                    "expiresAtMs": ch.expires_at_ms,
                    "uri": uri.format(),
                }))
            }
            "projects.list" => Ok(serde_json::to_value(
                self.projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .list(),
            )?),
            "projects.add" => {
                let dir = req.params["dir"].as_str().context("missing dir")?;
                let name = req.params["name"].as_str().map(str::to_owned);
                let allow_root = req.params["allowRoot"].as_bool().unwrap_or(false);
                let added = self
                    .projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .add(Path::new(dir), name, allow_root)?;
                Ok(serde_json::to_value(added)?)
            }
            "projects.remove" => {
                let id = req.params["id"].as_str().context("missing id")?;
                let ok = self
                    .projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(id)?;
                ensure!(ok, "project not found: {id}");
                Ok(json!({"removed": id}))
            }
            "devices.list" => Ok(serde_json::to_value(
                self.devices
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .list(),
            )?),
            "devices.revoke" => {
                let id = req.params["id"].as_str().context("missing id")?;
                let ok = self
                    .devices
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .revoke(id)?;
                ensure!(ok, "device not found: {id}");
                Ok(json!({"revoked": id}))
            }
            "sessions.list" => Ok(serde_json::to_value(
                self.ptys.lock().unwrap_or_else(|e| e.into_inner()).list(),
            )?),
            "sessions.kill" => {
                let id = req.params["id"].as_str().context("missing id")?;
                let ok = self.ptys.lock().unwrap_or_else(|e| e.into_inner()).kill(id);
                ensure!(ok, "session not found: {id}");
                self.attachments.cleanup_session(id);
                Ok(json!({"killed": id}))
            }
            "hook.deliver" => {
                let token = req.params["token"].as_str().context("missing token")?;
                let tool = req.params["tool"].as_str().context("missing tool")?;
                let kind = req.params["kind"].as_str().context("missing kind")?;
                let parent = req.params["parent"].as_str().context("missing parent")?;
                let switched = req.params["switched"].as_bool().unwrap_or(false);
                let sent_ms = req.params["sentMs"].as_u64().unwrap_or(0);
                let sess = self
                    .ptys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .find_by_hook_token(token)
                    .context("unknown hook channel token")?;
                sess.set_native_parent(parent.to_owned());
                let signal = hooks::build_signal(
                    &self.host_id,
                    &sess.session_id,
                    tool,
                    kind.to_owned(),
                    parent.to_owned(),
                    switched,
                    sent_ms,
                );
                let _ = self.hooks_tx.send(WireEvent {
                    event: "telemetry.hook".into(),
                    data: serde_json::to_value(signal)?,
                });
                Ok(json!({"accepted": true}))
            }
            other => bail!("unknown admin method: {other}"),
        })();
        match res {
            Ok(v) => admin_ipc::ok(v),
            Err(e) => admin_ipc::err(e.to_string()),
        }
    }

    pub fn handle_rpc(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "workspace.list_projects" => {
                let mut projs = self
                    .projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .to_remote_projects(&self.host_id);
                let sessions = self.ptys.lock().unwrap_or_else(|e| e.into_inner()).list();
                for p in &mut projs {
                    p.active_sessions = sessions
                        .iter()
                        .filter(|s| s.remote_project_id == p.remote_project_id)
                        .cloned()
                        .collect();
                }
                serde_json::to_value(json!({ "projects": projs }))
                    .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))
            }
            "workspace.terminate_session" => {
                let sid = params["sessionId"].as_str().ok_or_else(|| {
                    RpcError::new(ErrorCode::SessionNotFound, "missing sessionId")
                })?;
                if !self
                    .ptys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .kill(sid)
                {
                    return Err(RpcError::new(
                        ErrorCode::SessionNotFound,
                        "session not found",
                    ));
                }
                self.attachments.cleanup_session(sid);
                Ok(json!({}))
            }
            "telemetry.git_branch" => {
                let pid = params["remoteProjectId"]
                    .as_str()
                    .ok_or_else(|| RpcError::new(ErrorCode::PathForbidden, "missing project id"))?;
                let root = self
                    .projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .find(pid)
                    .map(|p| p.path.clone())
                    .ok_or_else(|| RpcError::new(ErrorCode::PathForbidden, "project not found"))?;
                Ok(json!({ "branch": helpers::git_branch(&root) }))
            }
            "telemetry.mention_paths" => {
                let pid = params["remoteProjectId"]
                    .as_str()
                    .ok_or_else(|| RpcError::new(ErrorCode::PathForbidden, "missing project id"))?;
                let prefix = params["prefix"].as_str().unwrap_or("");
                let limit = params["limit"].as_u64().unwrap_or(2000) as usize;
                let root = self
                    .projects
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .find(pid)
                    .map(|p| p.path.clone())
                    .ok_or_else(|| RpcError::new(ErrorCode::PathForbidden, "project not found"))?;
                let (paths, truncated) = helpers::mention_paths(&root, prefix, limit)?;
                Ok(json!({ "paths": paths, "truncated": truncated }))
            }
            "telemetry.read_cli_history" => {
                let sid = params["sessionId"].as_str().ok_or_else(|| {
                    RpcError::new(ErrorCode::SessionNotFound, "missing sessionId")
                })?;
                let tool = self
                    .ptys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(sid)
                    .map(|s| s.tool.clone())
                    .ok_or_else(|| {
                        RpcError::new(ErrorCode::SessionNotFound, "session not found")
                    })?;
                let limit = params["limit"].as_u64().unwrap_or(200) as usize;
                let entries = helpers::read_cli_history(&tool, limit)?;
                Ok(json!({ "entries": entries }))
            }
            "telemetry.read_model_catalog" => {
                let tool = params["tool"].as_str().unwrap_or("");
                let raw_json = helpers::read_model_catalog(tool)?;
                Ok(json!({ "rawJson": raw_json }))
            }
            _ => Err(RpcError::new(
                ErrorCode::Internal,
                format!("unknown RPC method: {method}"),
            )),
        }
    }
}

fn fs_ensure_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    tls::restrict_dir_permissions(dir)?;
    Ok(())
}

pub fn default_data_dir() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("clim-remote")
}

pub async fn serve_on_listener(state: Arc<AgentState>, listener: TcpListener) -> Result<()> {
    let auth_pks = state
        .devices
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .authorized_pks
        .clone();
    // Allow unpaired clients at TLS layer ONLY so they can reach STREAM_PAIR (0x05);
    // handle_connection rejects every non-pair stream for unauthorized keys.
    let tls_cfg = tls::build_server_config(&state.identity, auth_pks, true)?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    loop {
        let (tcp, _peer) = listener.accept().await?;
        let state = state.clone();
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let _ = handle_connection(state, acceptor, tcp).await;
        });
    }
}

async fn handle_connection(
    state: Arc<AgentState>,
    acceptor: TlsAcceptor,
    tcp: TcpStream,
) -> Result<()> {
    let tls = acceptor.accept(tcp).await?;
    let (ekm, peer_pk) = {
        let (_, conn) = tls.get_ref();
        let certs = conn
            .peer_certificates()
            .context("client presented no certificate")?;
        let pk = tls::peer_public_key_from_certs(certs)?;
        let ekm = tls::export_ekm_server(conn)?;
        (ekm, pk)
    };

    let (device_id, mut revoke_rx) = {
        let mut store = state.devices.lock().unwrap_or_else(|e| e.into_inner());
        match store.find_by_pk(&peer_pk).map(|d| d.id.clone()) {
            Some(id) => {
                store.touch(&id);
                let (cid, rx) = store.register_connection(&id);
                (Some((id, cid)), Some(rx))
            }
            None => (None, None),
        }
    };

    let mut conn =
        yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Server);

    loop {
        let next_stream = if let Some(rx) = revoke_rx.as_mut() {
            tokio::select! {
                _ = rx.changed() => {
                    if *rx.borrow() {
                        // Immediate revocation disconnect (< 1s).
                        break;
                    }
                    continue;
                }
                s = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)) => s,
            }
        } else {
            std::future::poll_fn(|cx| conn.poll_next_inbound(cx)).await
        };

        let Some(Ok(mut stream)) = next_stream else {
            break;
        };

        let mut type_byte = [0u8; 1];
        if stream.read_exact(&mut type_byte).await.is_err() {
            continue;
        }
        let kind = type_byte[0];
        if device_id.is_none() && kind != wire::STREAM_PAIR {
            // Unpaired TLS sessions are strictly restricted to STREAM_PAIR.
            let _ = stream.close().await;
            break;
        }

        let state_c = state.clone();
        match kind {
            wire::STREAM_PAIR => {
                tokio::spawn(async move {
                    let _ = handle_pair_stream(state_c, stream, ekm, peer_pk).await;
                });
            }
            wire::STREAM_CONTROL => {
                tokio::spawn(async move {
                    let _ = handle_control_stream(state_c, stream).await;
                });
            }
            wire::STREAM_TERMINAL => {
                tokio::spawn(async move {
                    let _ = handle_terminal_stream(state_c, stream).await;
                });
            }
            wire::STREAM_LOG_TAIL => {
                tokio::spawn(async move {
                    let _ = handle_log_tail_stream(state_c, stream).await;
                });
            }
            wire::STREAM_BULK => {
                tokio::spawn(async move {
                    let _ = handle_bulk_stream(state_c, stream).await;
                });
            }
            _ => {
                let _ = stream.close().await;
                break;
            }
        }
    }

    if let Some((dev_id, conn_id)) = device_id {
        state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unregister_connection(&dev_id, conn_id);
    }
    Ok(())
}

async fn handle_pair_stream(
    state: Arc<AgentState>,
    mut stream: yamux::Stream,
    ekm: [u8; 32],
    peer_pk: [u8; 32],
) -> Result<()> {
    let req: PairReq = wire::read_wire_json(&mut stream).await?;
    if !tls::ct_eq(&req.client_pk, &peer_pk) {
        let resp = PairResp {
            ok: false,
            host_id: None,
            host_label: None,
            error: Some(RpcError::new(
                ErrorCode::Unauthorized,
                "client_pk does not match TLS certificate",
            )),
        };
        wire::write_wire_json(&mut stream, &resp).await?;
        return Ok(());
    }
    let verify = state
        .pairing
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .verify_and_consume(&ekm, &state.identity.public_key, &peer_pk, &req.proof);
    let resp = match verify {
        Ok(()) => {
            state
                .devices
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .register(peer_pk, &req.device_name)?;
            PairResp {
                ok: true,
                host_id: Some(state.host_id.clone()),
                host_label: Some(state.host_label.clone()),
                error: None,
            }
        }
        Err(err) => PairResp {
            ok: false,
            host_id: None,
            host_label: None,
            error: Some(err),
        },
    };
    wire::write_wire_json(&mut stream, &resp).await?;
    let _ = stream.close().await;
    Ok(())
}

async fn handle_control_stream(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
    let hello: ClientHello = wire::read_wire_json(&mut stream).await?;
    if hello.protocol_version != wire::PROTOCOL_VERSION {
        let err = wire::protocol_mismatch_error(wire::PROTOCOL_VERSION, hello.protocol_version);
        wire::write_wire_json(&mut stream, &ControlMsg::Error(err)).await?;
        let _ = stream.close().await;
        return Ok(());
    }
    wire::write_wire_json(
        &mut stream,
        &ControlMsg::Hello(ServerHello {
            protocol_version: wire::PROTOCOL_VERSION,
            host_id: state.host_id.clone(),
            host_label: state.host_label.clone(),
            os: wire::current_os_name().into(),
            arch: std::env::consts::ARCH.into(),
        }),
    )
    .await?;

    let mut hook_rx = state.hooks_tx.subscribe();
    loop {
        tokio::select! {
            ev = hook_rx.recv() => {
                if let Ok(event) = ev
                    && wire::write_wire_json(&mut stream, &ControlMsg::Event(event)).await.is_err()
                {
                    break;
                }
            }
            req_res = wire::read_wire_json::<_, WireRpcReq>(&mut stream) => {
                let Ok(req) = req_res else { break };
                let resp = match state.handle_rpc(&req.method, req.params) {
                    Ok(val) => WireRpcResp { id: req.id, result: Some(val), error: None },
                    Err(err) => WireRpcResp { id: req.id, result: None, error: Some(err) },
                };
                if wire::write_wire_json(&mut stream, &ControlMsg::Resp(resp)).await.is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}

async fn handle_terminal_stream(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
    let req: TerminalOpenReq = wire::read_wire_json(&mut stream).await?;
    let (sess, mut grant) = match req.mode {
        TerminalOpenMode::Spawn { tool, .. } => {
            let root = state
                .projects
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .find(&req.remote_project_id)
                .map(|p| p.path.clone())
                .ok_or_else(|| anyhow::anyhow!("project not found"))?;
            let sess = state.ptys.lock().unwrap_or_else(|e| e.into_inner()).spawn(
                req.remote_project_id.clone(),
                &root,
                tool,
                req.cols,
                req.rows,
                Vec::new(),
            )?;
            let grant = sess.attach(None);
            (sess, grant)
        }
        TerminalOpenMode::Attach {
            session_id,
            last_acked_seq,
        } => {
            let sess = state
                .ptys
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&session_id)
                .ok_or_else(|| anyhow::anyhow!("session not found"))?;
            let grant = sess.attach(Some(last_acked_seq));
            (sess, grant)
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

    if !grant.replay.is_empty() {
        let mut frame = Vec::with_capacity(9 + grant.replay.len());
        frame.push(b'O');
        frame.extend_from_slice(&grant.head_seq.to_be_bytes());
        frame.extend_from_slice(&grant.replay);
        wire::write_wire_frame(&mut stream, &frame).await?;
    }

    let cid = grant.client_id;
    loop {
        tokio::select! {
            ev = grant.rx.recv() => {
                let Some(ev) = ev else { break };
                let payload = match ev {
                    pty::PtyEvent::Output { seq, bytes } => {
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
            frame_res = wire::read_wire_frame(&mut stream) => {
                let Ok(frame) = frame_res else { break };
                let Some((&tag, body)) = frame.split_first() else { break };
                match tag {
                    b'I' => {
                        let _ = sess.write_input(cid, body);
                    }
                    b'R' if body.len() == 4 => {
                        let cols = u16::from_be_bytes([body[0], body[1]]);
                        let rows = u16::from_be_bytes([body[2], body[3]]);
                        let _ = sess.resize(cols, rows);
                    }
                    b'K' => {
                        let _ = sess.take_control(cid);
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

async fn handle_log_tail_stream(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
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

async fn handle_bulk_stream(state: Arc<AgentState>, mut stream: yamux::Stream) -> Result<()> {
    let header: Value = wire::read_wire_json(&mut stream).await?;
    match header["op"].as_str().unwrap_or("") {
        "upload_attachment" => {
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

pub fn run_cli(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).context(
        "missing --agent subcommand (serve|pair|projects|devices|sessions|hooks|hook-callback)",
    )?;
    let rest = &args[1..];
    let data_dir = flag_value(rest, "--data-dir")
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir);

    match sub {
        "serve" => {
            let bind_str = flag_value(rest, "--bind")
                .context("--bind <ip:port> is required (refusing implicit listen)")?;
            let bind_addr: SocketAddr = bind_str.parse().context("invalid --bind address")?;
            if bind_addr.ip().is_unspecified() {
                eprintln!(
                    "WARNING: binding to {bind_addr} exposes TLS 1.3 mTLS listener on all network interfaces."
                );
            }
            let admin_ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            let state = AgentState::load(&data_dir, bind_addr)?;
            let admin_state = state.clone();
            let admin_dir = data_dir.clone();
            let admin_ep_bg = admin_ep.clone();
            std::thread::Builder::new()
                .name("agent-admin-ipc".into())
                .spawn(move || {
                    let _ = admin_ipc::serve(&admin_dir, &admin_ep_bg, move |req| {
                        admin_state.handle_admin(req)
                    });
                })?;

            eprintln!(
                "clim-remote agent listening on {bind_addr} (id={}, fp={})",
                state.host_id,
                state.identity.fingerprint_short()
            );
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move {
                let listener = TcpListener::bind(bind_addr).await?;
                serve_on_listener(state, listener).await
            })
        }
        "pair" => {
            let ttl = flag_value(rest, "--ttl")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(120);
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            let resp = admin_ipc::send_request(&ep, "pair", json!({ "ttl": ttl }))
                .context("Agent 未运行 / Agent not running")?;
            ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
            let v = resp.result.unwrap_or(Value::Null);
            let uri = v["uri"].as_str().unwrap_or("");
            println!("Code:        {}", v["code"].as_str().unwrap_or(""));
            println!("Address:     {}", v["addr"].as_str().unwrap_or(""));
            println!("Fingerprint: {}", v["fingerprint"].as_str().unwrap_or(""));
            println!("URI:         {uri}");
            if let Ok(qr) = wire::render_ascii_qr(uri) {
                print!("\n{qr}");
            }
            Ok(())
        }
        "projects" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    if let Ok(resp) = admin_ipc::send_request(&ep, "projects.list", json!({})) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let store = projects::ProjectStore::load(&data_dir)?;
                        println!("{}", serde_json::to_string_pretty(store.list())?);
                    }
                    Ok(())
                }
                "add" => {
                    let dir = rest.get(1).context("missing project directory")?;
                    let name = flag_value(&rest[2..], "--name");
                    let allow_root = rest[2..].iter().any(|s| s == "--allow-root");
                    if let Ok(resp) = admin_ipc::send_request(
                        &ep,
                        "projects.add",
                        json!({"dir": dir, "name": name, "allowRoot": allow_root}),
                    ) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = projects::ProjectStore::load(&data_dir)?;
                        let added = store.add(Path::new(dir), name, allow_root)?;
                        println!("{}", serde_json::to_string_pretty(&added)?);
                    }
                    Ok(())
                }
                "remove" => {
                    let id = rest.get(1).context("missing project id")?;
                    if let Ok(resp) =
                        admin_ipc::send_request(&ep, "projects.remove", json!({"id": id}))
                    {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = projects::ProjectStore::load(&data_dir)?;
                        ensure!(store.remove(id)?, "project not found: {id}");
                        println!("{{\"removed\":\"{id}\"}}");
                    }
                    Ok(())
                }
                other => bail!("unknown projects action: {other}"),
            }
        }
        "devices" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    if let Ok(resp) = admin_ipc::send_request(&ep, "devices.list", json!({})) {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let store = devices::DeviceStore::load(&data_dir)?;
                        println!("{}", serde_json::to_string_pretty(store.list())?);
                    }
                    Ok(())
                }
                "revoke" => {
                    let id = rest.get(1).context("missing device id")?;
                    if let Ok(resp) =
                        admin_ipc::send_request(&ep, "devices.revoke", json!({"id": id}))
                    {
                        ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                        println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    } else {
                        let mut store = devices::DeviceStore::load(&data_dir)?;
                        ensure!(store.revoke(id)?, "device not found: {id}");
                        println!("{{\"revoked\":\"{id}\"}}");
                    }
                    Ok(())
                }
                other => bail!("unknown devices action: {other}"),
            }
        }
        "sessions" => {
            let action = rest.first().map(String::as_str).unwrap_or("list");
            let ep = admin_ipc::endpoint_for_data_dir(&data_dir)?;
            match action {
                "list" => {
                    let resp = admin_ipc::send_request(&ep, "sessions.list", json!({}))
                        .context("Agent 未运行 / Agent not running")?;
                    ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                    println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    Ok(())
                }
                "kill" => {
                    let id = rest.get(1).context("missing session id")?;
                    let resp = admin_ipc::send_request(&ep, "sessions.kill", json!({"id": id}))
                        .context("Agent 未运行 / Agent not running")?;
                    ensure!(resp.ok, "{}", resp.error.unwrap_or_default());
                    println!("{}", serde_json::to_string_pretty(&resp.result)?);
                    Ok(())
                }
                other => bail!("unknown sessions action: {other}"),
            }
        }
        "hooks" => {
            let action = rest.first().map(String::as_str).context("missing action")?;
            let tool = rest.get(1).map(String::as_str).context("missing tool")?;
            let yes = rest.iter().any(|s| s == "--yes");
            let exe = std::env::current_exe()?;
            match action {
                "status" => {
                    let (path, installed) = hooks::hook_status(tool)?;
                    println!(
                        "{}: {}",
                        path.display(),
                        if installed { "installed" } else { "absent" }
                    );
                    Ok(())
                }
                "install" => {
                    println!("{}", hooks::plan_install(tool, &exe, yes)?);
                    Ok(())
                }
                "remove" => {
                    println!("{}", hooks::plan_remove(tool, yes)?);
                    Ok(())
                }
                other => bail!("unknown hooks action: {other}"),
            }
        }
        "hook-callback" => {
            let tool = rest.first().map(String::as_str).context("missing tool")?;
            let Some(token) = std::env::var(hooks::ENV_HOOK_CHANNEL)
                .ok()
                .filter(|s| !s.is_empty())
            else {
                return Ok(());
            };
            let Some(admin_ep) = std::env::var(hooks::ENV_ADMIN_IPC)
                .ok()
                .filter(|s| !s.is_empty())
            else {
                return Ok(());
            };
            let mut raw = Vec::new();
            std::io::stdin()
                .take(16 * 1024 * 1024)
                .read_to_end(&mut raw)?;
            if let Ok((kind, parent, switched, sent_ms)) = hooks::parse_hook_stdin(tool, &raw) {
                let _ = admin_ipc::send_request(
                    &admin_ep,
                    "hook.deliver",
                    json!({
                        "token": token,
                        "tool": tool,
                        "kind": kind,
                        "parent": parent,
                        "switched": switched,
                        "sentMs": sent_ms,
                    }),
                );
            }
            Ok(())
        }
        other => bail!("unknown --agent subcommand: {other}"),
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_rustls::TlsConnector;

    #[test]
    fn cli_refuses_implicit_listen_and_offline_pair_or_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_string_lossy().into_owned();
        assert!(run_cli(&["serve".into(), "--data-dir".into(), d.clone()]).is_err());
        assert!(run_cli(&["pair".into(), "--data-dir".into(), d.clone()]).is_err());
        assert!(run_cli(&["sessions".into(), "list".into(), "--data-dir".into(), d]).is_err());
    }

    #[tokio::test]
    async fn e2e_pair_mtls_version_mismatch_shell_and_revoke() -> Result<()> {
        let data = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = AgentState::load(data.path(), addr)?;
        let proj =
            state
                .projects
                .lock()
                .unwrap()
                .add(proj_dir.path(), Some("demo".into()), false)?;

        // Start server.
        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move {
            let _ = serve_on_listener(srv_state, listener).await;
        });

        let client_id = IdentityKey::generate();

        // 1. Unauthorized client cannot open STREAM_CONTROL before pairing.
        {
            let (cfg, _) =
                tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
            let tcp = TcpStream::connect(addr).await?;
            let tls = TlsConnector::from(cfg)
                .connect(tls::server_name(), tcp)
                .await?;
            let mut yamux_conn =
                yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
            let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
            let drive = tokio::spawn(async move {
                while let Some(Ok(_)) =
                    std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
                {
                }
            });
            st.write_all(&[wire::STREAM_CONTROL]).await?;
            wire::write_wire_json(
                &mut st,
                &ClientHello {
                    protocol_version: wire::PROTOCOL_VERSION,
                    device_name: "attacker".into(),
                },
            )
            .await?;
            assert!(
                wire::read_wire_json::<_, ControlMsg>(&mut st)
                    .await
                    .is_err()
            );
            drive.abort();
        }

        // 2. Pair using TLS 1.3 tls-exporter channel binding.
        let challenge = state
            .handle_admin(admin_ipc::AdminReq {
                method: "pair".into(),
                params: json!({"ttl": 120}),
            })
            .result
            .unwrap();
        let code = challenge["code"].as_str().unwrap().to_owned();
        let fp = challenge["fingerprint"].as_str().unwrap().to_owned();
        {
            let (cfg, _) = tls::build_client_config(&client_id, None, Some(fp))?;
            let tcp = TcpStream::connect(addr).await?;
            let tls = TlsConnector::from(cfg)
                .connect(tls::server_name(), tcp)
                .await?;
            let ekm = tls::export_ekm_client(tls.get_ref().1)?;
            let proof = tls::compute_pair_proof(
                &code,
                &ekm,
                &state.identity.public_key,
                &client_id.public_key,
            );
            let mut yamux_conn =
                yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
            let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
            let drive = tokio::spawn(async move {
                while let Some(Ok(_)) =
                    std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
                {
                }
            });
            st.write_all(&[wire::STREAM_PAIR]).await?;
            wire::write_wire_json(
                &mut st,
                &PairReq {
                    client_pk: client_id.public_key,
                    device_name: "test-laptop".into(),
                    proof,
                },
            )
            .await?;
            let resp: PairResp = wire::read_wire_json(&mut st).await?;
            assert!(resp.ok, "{resp:?}");
            drive.abort();
        }

        // 3. Version mismatch returns -32010 PROTOCOL_MISMATCH.
        {
            let (cfg, _) =
                tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
            let tcp = TcpStream::connect(addr).await?;
            let tls = TlsConnector::from(cfg)
                .connect(tls::server_name(), tcp)
                .await?;
            let mut yamux_conn =
                yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
            let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
            let drive = tokio::spawn(async move {
                while let Some(Ok(_)) =
                    std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
                {
                }
            });
            st.write_all(&[wire::STREAM_CONTROL]).await?;
            wire::write_wire_json(
                &mut st,
                &ClientHello {
                    protocol_version: 999,
                    device_name: "test-laptop".into(),
                },
            )
            .await?;
            let msg: ControlMsg = wire::read_wire_json(&mut st).await?;
            assert!(
                matches!(msg, ControlMsg::Error(e) if e.code == ErrorCode::ProtocolMismatch as i32)
            );
            drive.abort();
        }

        // 4. Authorized mTLS session lists projects and gets kicked < 1s on revoke.
        let dev_id = state.devices.lock().unwrap().list()[0].id.clone();
        let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let tcp = TcpStream::connect(addr).await?;
        let tls = TlsConnector::from(cfg)
            .connect(tls::server_name(), tcp)
            .await?;
        let mut yamux_conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut ctrl = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
        let mut term = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
        let drive = tokio::spawn(async move {
            while let Some(Ok(_)) =
                std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
            {}
        });

        ctrl.write_all(&[wire::STREAM_CONTROL]).await?;
        wire::write_wire_json(
            &mut ctrl,
            &ClientHello {
                protocol_version: wire::PROTOCOL_VERSION,
                device_name: "test-laptop".into(),
            },
        )
        .await?;
        let hello: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
        assert!(matches!(hello, ControlMsg::Hello(_)));

        wire::write_wire_json(
            &mut ctrl,
            &WireRpcReq {
                id: 1,
                method: "workspace.list_projects".into(),
                params: json!({}),
            },
        )
        .await?;
        let resp: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
        let ControlMsg::Resp(r) = resp else {
            panic!("expected RPC resp");
        };
        assert_eq!(r.result.unwrap()["projects"][0]["remoteProjectId"], proj.id);

        // Open a real shell over STREAM_TERMINAL.
        #[cfg(windows)]
        let shell = "cmd";
        #[cfg(not(windows))]
        let shell = "sh";
        term.write_all(&[wire::STREAM_TERMINAL]).await?;
        wire::write_wire_json(
            &mut term,
            &TerminalOpenReq {
                host_id: state.host_id.clone(),
                remote_project_id: proj.id.clone(),
                mode: TerminalOpenMode::Spawn {
                    tool: shell.into(),
                    resume_native_id: None,
                },
                cols: 100,
                rows: 30,
            },
        )
        .await?;
        let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
        assert!(open_resp.writable);

        // Revoke device and confirm active connection closes within 1s.
        let t0 = std::time::Instant::now();
        let revoked = state.handle_admin(admin_ipc::AdminReq {
            method: "devices.revoke".into(),
            params: json!({ "id": dev_id }),
        });
        assert!(revoked.ok);
        let read_res = tokio::time::timeout(
            Duration::from_secs(1),
            wire::read_wire_json::<_, ControlMsg>(&mut ctrl),
        )
        .await;
        assert!(read_res.is_ok(), "revoke took > 1s to drop connection");
        assert!(read_res.unwrap().is_err());
        assert!(t0.elapsed() < Duration::from_secs(1));

        // Cleanup spawned shell session and background tasks.
        let _ = state.ptys.lock().unwrap().kill(&open_resp.session_id);
        drive.abort();
        srv_task.abort();
        Ok(())
    }
}
