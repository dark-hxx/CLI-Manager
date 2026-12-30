//! Headless remote agent CLI (`serve`, `pair`, `projects`, `devices`,
//! `sessions`, `hooks`, `hook-callback`) and TLS 1.3 + yamux server loop.
pub mod admin_ipc;
pub mod devices;
pub mod embedded;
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
    workspace::RemoteProject,
};
use futures_util::{AsyncReadExt, AsyncWriteExt};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
    bind_addr: std::sync::RwLock<SocketAddr>,
    pub identity: IdentityKey,
    pub projects: Mutex<projects::ProjectStore>,
    pub devices: Mutex<devices::DeviceStore>,
    pub pairing: Mutex<devices::PairingManager>,
    pub ptys: Mutex<pty::PtyManager>,
    pub attachments: helpers::AttachmentStore,
    pub admin_endpoint: String,
    pub default_read_only: Arc<AtomicBool>,
    pub hooks_tx: broadcast::Sender<WireEvent>,
    pub shutdown_tx: tokio::sync::watch::Sender<bool>,
}

impl AgentState {
    pub fn bind_addr(&self) -> SocketAddr {
        *self.bind_addr.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_bind_addr(&self, addr: SocketAddr) {
        *self.bind_addr.write().unwrap_or_else(|e| e.into_inner()) = addr;
    }

    pub fn load(data_dir: &Path, bind_addr: SocketAddr) -> Result<Arc<Self>> {
        tls::ensure_crypto_ready()?;
        fs_ensure_dir(data_dir)?;
        let identity = IdentityKey::load_or_create(&data_dir.join("identity.key"))?;
        let host_id = format!("h-{}", identity.fingerprint_short());
        let host_label = wire::device_name();
        let projects = projects::ProjectStore::load(data_dir)?;
        let devices = devices::DeviceStore::load(data_dir)?;
        let (hooks_tx, _) = broadcast::channel(128);
        let (shutdown_tx, _) = tokio::sync::watch::channel(false);
        let admin_endpoint = admin_ipc::endpoint_for_data_dir(data_dir).unwrap_or_default();
        Ok(Arc::new(Self {
            host_id,
            host_label,
            bind_addr: std::sync::RwLock::new(bind_addr),
            identity,
            projects: Mutex::new(projects),
            devices: Mutex::new(devices),
            pairing: Mutex::new(devices::PairingManager::default()),
            ptys: Mutex::new(pty::PtyManager::default()),
            attachments: helpers::AttachmentStore::new(data_dir),
            admin_endpoint,
            default_read_only: Arc::new(AtomicBool::new(false)),
            hooks_tx,
            shutdown_tx,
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
                let addr = self.bind_addr();
                let uri = PairUri {
                    addr: addr.to_string(),
                    fingerprint_hex: self.identity.fingerprint_hex(),
                    code: ch.code.clone(),
                };
                Ok(json!({
                    "code": ch.code,
                    "addr": addr.to_string(),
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
                self.announce_projects();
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
                self.announce_projects();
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
            "shutdown" => {
                self.shutdown_tx.send_replace(true);
                Ok(json!({"stopping": true}))
            }
            other => bail!("unknown admin method: {other}"),
        })();
        match res {
            Ok(v) => admin_ipc::ok(v),
            Err(e) => admin_ipc::err(e.to_string()),
        }
    }

    fn remote_projects(&self) -> Vec<RemoteProject> {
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
        projs
    }

    /// 对端只在连接成功时拉取一次项目列表，之后的共享变更由本机推送。
    /// 调用前须释放 `projects` 锁。
    pub fn announce_projects(&self) {
        if self.hooks_tx.receiver_count() == 0 {
            return;
        }
        let _ = self.hooks_tx.send(WireEvent {
            event: wire::PROJECTS_CHANGED.into(),
            data: json!({ "hostId": self.host_id, "projects": self.remote_projects() }),
        });
    }

    pub fn handle_rpc(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "workspace.list_projects" => {
                serde_json::to_value(json!({ "projects": self.remote_projects() }))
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
    let stop_rx = state.shutdown_tx.subscribe();
    serve_listener_until(state, listener, stop_rx).await
}

pub async fn serve_listener_until(
    state: Arc<AgentState>,
    listener: TcpListener,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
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

    if *stop_rx.borrow() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    return Ok(());
                }
                continue;
            }
            res = listener.accept() => res,
        };
        let (tcp, peer) = accepted?;
        let state = state.clone();
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let _ = handle_connection(state, acceptor, tcp, peer.ip()).await;
        });
    }
}

async fn handle_connection(
    state: Arc<AgentState>,
    acceptor: TlsAcceptor,
    tcp: TcpStream,
    peer_ip: IpAddr,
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
                store.touch(&id, Some(peer_ip));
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
            // Unpaired/revoked TLS sessions are strictly restricted to STREAM_PAIR.
            // Spawn the AuthRevoked reply so the yamux Connection loop keeps polling
            // and actually flushes the error frame to the client.
            if kind == wire::STREAM_CONTROL {
                tokio::spawn(async move {
                    let _ = wire::read_wire_json::<_, ClientHello>(&mut stream).await;
                    let err =
                        RpcError::new(ErrorCode::AuthRevoked, "device revoked or unauthorized");
                    let _ = wire::write_wire_json(&mut stream, &ControlMsg::Error(err)).await;
                    let _ = stream.flush().await;
                    let _ = stream.close().await;
                });
                continue;
            }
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
                let dev_id = device_id.as_ref().map(|(id, _)| id.clone());
                tokio::spawn(async move {
                    let _ = handle_control_stream(state_c, stream, dev_id).await;
                });
            }
            wire::STREAM_TERMINAL => {
                let dev_id = device_id.as_ref().map(|(id, _)| id.clone());
                tokio::spawn(async move {
                    let _ = handle_terminal_stream(state_c, stream, dev_id).await;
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

async fn handle_control_stream(
    state: Arc<AgentState>,
    mut stream: yamux::Stream,
    device_id: Option<String>,
) -> Result<()> {
    let hello: ClientHello = wire::read_wire_json(&mut stream).await?;
    if hello.protocol_version != wire::PROTOCOL_VERSION {
        let err = wire::protocol_mismatch_error(wire::PROTOCOL_VERSION, hello.protocol_version);
        wire::write_wire_json(&mut stream, &ControlMsg::Error(err)).await?;
        let _ = stream.close().await;
        return Ok(());
    }
    if let Some(id) = &device_id {
        state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rename(id, &hello.device_name);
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

async fn handle_terminal_stream(
    state: Arc<AgentState>,
    mut stream: yamux::Stream,
    device_id: Option<String>,
) -> Result<()> {
    let req: TerminalOpenReq = wire::read_wire_json(&mut stream).await?;
    let device_ro = device_id.as_deref().is_some_and(|id| {
        state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_read_only(id)
    });
    let effective_read_only =
        req.read_only || state.default_read_only.load(Ordering::Acquire) || device_ro;
    let (sess, mut grant) = match req.mode {
        TerminalOpenMode::Spawn { tool, .. } => {
            let root = state
                .projects
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .find(&req.remote_project_id)
                .map(|p| p.path.clone())
                .ok_or_else(|| anyhow::anyhow!("project not found"))?;
            let extra_env = if state.admin_endpoint.is_empty() {
                Vec::new()
            } else {
                vec![(hooks::ENV_ADMIN_IPC.into(), state.admin_endpoint.clone())]
            };
            let sess = state.ptys.lock().unwrap_or_else(|e| e.into_inner()).spawn(
                req.remote_project_id.clone(),
                &root,
                tool,
                req.cols,
                req.rows,
                extra_env,
            )?;
            let grant = sess.attach_with_mode(None, effective_read_only);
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
            let grant = sess.attach_with_mode(Some(last_acked_seq), effective_read_only);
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
    let mut proc_tick = tokio::time::interval(Duration::from_secs(2));
    proc_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    proc_tick.tick().await;
    let probe_cli = matches!(sess.tool.as_str(), "claude" | "codex" | "agy");
    loop {
        tokio::select! {
            _ = proc_tick.tick(), if probe_cli => {
                let s = sess.clone();
                let _ = tokio::task::spawn_blocking(move || s.refresh_process_state()).await;
            }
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
                        if effective_read_only {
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
            let mut pos = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--data-dir" {
                    i += 2;
                    continue;
                }
                if !rest[i].starts_with("--") {
                    pos.push(rest[i].as_str());
                }
                i += 1;
            }
            let action = pos.first().copied().unwrap_or("status");
            let yes = rest.iter().any(|s| s == "--yes");
            let exe = std::env::current_exe()?;
            match action {
                "status" => {
                    let tools: &[&str] = match pos.get(1).copied() {
                        Some(t) => std::slice::from_ref(match t {
                            "claude" => &"claude",
                            "codex" => &"codex",
                            "agy" => &"agy",
                            other => bail!("unsupported hook tool: {other}"),
                        }),
                        None => &["claude", "codex", "agy"],
                    };
                    for tool in tools {
                        let (path, installed) = hooks::hook_status(tool)?;
                        println!(
                            "{tool}: {} ({})",
                            if installed { "installed" } else { "absent" },
                            path.display()
                        );
                    }
                    Ok(())
                }
                "install" => {
                    let tool = pos
                        .get(1)
                        .copied()
                        .context("missing tool (claude|codex|agy)")?;
                    println!("{}", hooks::plan_install(tool, &exe, yes)?);
                    Ok(())
                }
                "remove" => {
                    let tool = pos
                        .get(1)
                        .copied()
                        .context("missing tool (claude|codex|agy)")?;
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
            let msg: ControlMsg = wire::read_wire_json(&mut st).await?;
            match msg {
                ControlMsg::Error(err) => {
                    assert_eq!(err.code, ErrorCode::AuthRevoked as i32);
                }
                other => panic!("expected AuthRevoked error, got {other:?}"),
            }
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
                read_only: false,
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

    #[tokio::test]
    async fn admin_shutdown_stops_listener_gracefully() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = AgentState::load(dir.path(), addr)?;
        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, listener).await });

        let resp = state.handle_admin(admin_ipc::AdminReq {
            method: "shutdown".into(),
            params: json!({}),
        });
        assert!(resp.ok);
        let res = tokio::time::timeout(Duration::from_secs(2), srv_task).await?;
        res??;
        Ok(())
    }

    #[tokio::test]
    async fn e2e_wire_is_tls13_ciphertext_with_no_plaintext_leaks() -> Result<()> {
        let agent_dir = tempfile::tempdir()?;
        let client_dir = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;

        let backend = TcpListener::bind("127.0.0.1:0").await?;
        let backend_addr = backend.local_addr()?;
        let proxy = TcpListener::bind("127.0.0.1:0").await?;
        let proxy_addr = proxy.local_addr()?;

        let state = AgentState::load(agent_dir.path(), proxy_addr)?;
        let secret_proj = "SENTINEL_SECRET_KEY_998877";
        state
            .projects
            .lock()
            .unwrap()
            .add(proj_dir.path(), Some(secret_proj.into()), false)?;

        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, backend).await });

        let captured = Arc::new(Mutex::new(Vec::<u8>::new()));
        let cap_c = captured.clone();
        let proxy_task = tokio::spawn(async move {
            while let Ok((mut inc, _)) = proxy.accept().await {
                let Ok(mut out) = TcpStream::connect(backend_addr).await else {
                    break;
                };
                let cap_up = cap_c.clone();
                let cap_dn = cap_c.clone();
                let (mut ir, mut iw) = inc.split();
                let (mut or, mut ow) = out.split();
                let mut buf1 = [0u8; 8192];
                let mut buf2 = [0u8; 8192];
                loop {
                    tokio::select! {
                        n = tokio::io::AsyncReadExt::read(&mut ir, &mut buf1) => {
                            let Ok(n) = n else { break };
                            if n == 0 { break; }
                            cap_up.lock().unwrap().extend_from_slice(&buf1[..n]);
                            if tokio::io::AsyncWriteExt::write_all(&mut ow, &buf1[..n]).await.is_err() { break; }
                        }
                        n = tokio::io::AsyncReadExt::read(&mut or, &mut buf2) => {
                            let Ok(n) = n else { break };
                            if n == 0 { break; }
                            cap_dn.lock().unwrap().extend_from_slice(&buf2[..n]);
                            if tokio::io::AsyncWriteExt::write_all(&mut iw, &buf2[..n]).await.is_err() { break; }
                        }
                    }
                }
            }
        });

        let pair_info = state
            .handle_admin(admin_ipc::AdminReq {
                method: "pair".into(),
                params: json!({ "ttl": 120 }),
            })
            .result
            .unwrap();
        let code = pair_info["code"].as_str().unwrap().to_owned();
        let uri = pair_info["uri"].as_str().unwrap().to_owned();

        let engine = crate::client::ClientEngine::load(client_dir.path())?;
        let saved = tokio::task::spawn_blocking({
            let engine = engine.clone();
            move || engine.pair_and_save(&uri, None)
        })
        .await??;

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if engine
                .saved_hosts()
                .iter()
                .any(|h| h.state == clim_plugin_sdk::bridge::workspace::RemoteHostState::Online)
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "client did not come online"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let res = tokio::task::spawn_blocking({
            let engine = engine.clone();
            let hid = saved.host_id.clone();
            move || engine.rpc(&hid, "workspace.list_projects", json!({}))
        })
        .await??;
        assert_eq!(res["projects"][0]["name"], secret_proj);

        let raw = captured.lock().unwrap().clone();
        assert!(!raw.is_empty(), "expected captured TLS wire bytes");
        for needle in [
            secret_proj.as_bytes(),
            code.as_bytes(),
            b"workspace.list_projects",
            b"remoteProjectId",
        ] {
            assert!(
                !raw.windows(needle.len()).any(|w| w == needle),
                "plaintext leaked on TCP wire: {:?}",
                String::from_utf8_lossy(needle)
            );
        }

        engine.disconnect_host(&saved.host_id);
        let _ = tokio::task::spawn_blocking(move || drop(engine)).await;
        proxy_task.abort();
        srv_task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn e2e_stream_log_tail_and_bulk_attachment_image_flows() -> Result<()> {
        let agent_dir = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = AgentState::load(agent_dir.path(), addr)?;
        let proj =
            state
                .projects
                .lock()
                .unwrap()
                .add(proj_dir.path(), Some("media".into()), false)?;

        let client_id = IdentityKey::load_or_create(&agent_dir.path().join("client.key"))?;
        state
            .devices
            .lock()
            .unwrap()
            .register(client_id.public_key, "tester")?;

        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, listener).await });

        let (tls_cfg, _) =
            tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let connector = tokio_rustls::TlsConnector::from(tls_cfg);
        let tcp = TcpStream::connect(addr).await?;
        let tls = connector.connect(tls::server_name(), tcp).await?;
        let mut conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let (tx, mut rx) =
            tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<yamux::Stream>>();
        let driver = tokio::spawn(async move {
            loop {
                tokio::select! {
                    req = rx.recv() => {
                        let Some(reply) = req else { break };
                        if let Ok(s) = std::future::poll_fn(|cx| conn.poll_new_outbound(cx)).await {
                            let _ = reply.send(s);
                        }
                    }
                    ev = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)) => {
                        if !matches!(ev, Some(Ok(_))) { break; }
                    }
                }
            }
        });
        let open = |tx: &tokio::sync::mpsc::UnboundedSender<
            tokio::sync::oneshot::Sender<yamux::Stream>,
        >| {
            let tx = tx.clone();
            async move {
                let (otx, orx) = tokio::sync::oneshot::channel();
                tx.send(otx).unwrap();
                orx.await.unwrap()
            }
        };

        // 1. Spawn a real shell session so we have a valid session_id for bulk + log tail.
        let mut term = open(&tx).await;
        term.write_all(&[wire::STREAM_TERMINAL]).await?;
        let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
        wire::write_wire_json(
            &mut term,
            &TerminalOpenReq {
                host_id: state.host_id.clone(),
                remote_project_id: proj.id.clone(),
                mode: TerminalOpenMode::Spawn {
                    tool: shell.into(),
                    resume_native_id: None,
                },
                cols: 80,
                rows: 24,
                read_only: false,
            },
        )
        .await?;
        let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
        let sid = open_resp.session_id;

        // 2. Upload valid PNG via STREAM_BULK (0x04) and fetch it back identically.
        let sample_png = b"\x89PNG\r\n\x1a\nclim-remote-test-payload".to_vec();
        let mut up = open(&tx).await;
        up.write_all(&[wire::STREAM_BULK]).await?;
        wire::write_wire_json(
            &mut up,
            &json!({ "op": "upload_attachment", "sessionId": sid, "name": "shot.png" }),
        )
        .await?;
        let mut frame = vec![wire::BULK_FLAG_END];
        frame.extend_from_slice(&sample_png);
        wire::write_wire_frame(&mut up, &frame).await?;
        let up_resp: Value = wire::read_wire_json(&mut up).await?;
        assert_eq!(up_resp["ok"], true);
        let remote_path = up_resp["remotePath"].as_str().unwrap().to_owned();
        assert!(Path::new(&remote_path).is_file());

        // 3. Fetch back using the filename inside session tmp dir.
        let fname = Path::new(&remote_path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let mut fetch = open(&tx).await;
        fetch.write_all(&[wire::STREAM_BULK]).await?;
        wire::write_wire_json(
            &mut fetch,
            &json!({
                "op": "fetch_transcript_image",
                "remoteProjectId": proj.id,
                "sessionId": sid,
                "refKey": fname,
            }),
        )
        .await?;
        let fetch_hdr: Value = wire::read_wire_json(&mut fetch).await?;
        assert_eq!(fetch_hdr["ok"], true);
        let fetched = wire::read_wire_frame(&mut fetch).await?;
        assert_eq!(fetched[0], wire::BULK_FLAG_END);
        assert_eq!(&fetched[1..], sample_png.as_slice());

        // 4. Reject path traversal on fetch_transcript_image.
        let mut bad_fetch = open(&tx).await;
        bad_fetch.write_all(&[wire::STREAM_BULK]).await?;
        wire::write_wire_json(
            &mut bad_fetch,
            &json!({
                "op": "fetch_transcript_image",
                "remoteProjectId": proj.id,
                "sessionId": sid,
                "refKey": "../outside.png",
            }),
        )
        .await?;
        let bad_hdr: Value = wire::read_wire_json(&mut bad_fetch).await?;
        assert_eq!(bad_hdr["ok"], false);
        assert_eq!(bad_hdr["error"]["code"], ErrorCode::PathForbidden as i32);

        // 5. Subscribe STREAM_LOG_TAIL (0x03) and verify acceptance.
        let mut log_s = open(&tx).await;
        log_s.write_all(&[wire::STREAM_LOG_TAIL]).await?;
        wire::write_wire_json(
            &mut log_s,
            &LogSubscribeReq {
                host_id: state.host_id.clone(),
                session_id: sid.clone(),
                tool: "claude".into(),
                native_hint: None,
            },
        )
        .await?;
        let sub_resp: LogSubscribeResp = wire::read_wire_json(&mut log_s).await?;
        assert!(sub_resp.accepted);

        // 6. Terminate session and verify temporary attachment directory is cleaned up.
        let mut ctrl = open(&tx).await;
        ctrl.write_all(&[wire::STREAM_CONTROL]).await?;
        wire::write_wire_json(
            &mut ctrl,
            &ClientHello {
                protocol_version: wire::PROTOCOL_VERSION,
                device_name: "tester".into(),
            },
        )
        .await?;
        let _: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
        wire::write_wire_json(
            &mut ctrl,
            &WireRpcReq {
                id: 1,
                method: "workspace.terminate_session".into(),
                params: json!({ "sessionId": sid }),
            },
        )
        .await?;
        let term_resp: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
        assert!(matches!(term_resp, ControlMsg::Resp(r) if r.error.is_none()));
        assert!(
            !Path::new(&remote_path).exists(),
            "session tmp attachment must be deleted"
        );

        driver.abort();
        srv_task.abort();
        Ok(())
    }

    #[test]
    fn e2e_terminal_reconnect_delta_truncation_and_2mb_burst() {
        let mut ring = pty::RingBuffer::new(pty::RING_CAPACITY);
        // Case 1: 100 KiB delta reconnect -> lossless, truncated = false.
        let a = vec![b'A'; 100 * 1024];
        let acked = ring.push(&a);
        let b = vec![b'B'; 100 * 1024];
        ring.push(&b);
        let (replay, truncated) = ring.slice_from(acked);
        assert!(!truncated);
        assert_eq!(replay.len(), b.len());
        assert!(replay.iter().all(|&c| c == b'B'));

        // Case 2: > 2 MiB burst overflow -> truncated = true, latest 512 KiB retained.
        let burst = vec![b'Z'; 2 * 1024 * 1024 + 1234];
        ring.push(&burst);
        let (replay2, truncated2) = ring.slice_from(acked);
        assert!(truncated2);
        assert_eq!(replay2.len(), pty::RING_CAPACITY);
        assert!(replay2.iter().all(|&c| c == b'Z'));
    }

    #[tokio::test]
    async fn server_enforces_read_only_and_blocks_takeover_for_device_or_global_policy()
    -> Result<()> {
        let agent_dir = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = AgentState::load(agent_dir.path(), addr)?;
        let proj =
            state
                .projects
                .lock()
                .unwrap()
                .add(proj_dir.path(), Some("perm-proj".into()), false)?;
        let client_id = crate::tls::IdentityKey::load_or_create(&agent_dir.path().join("c.key"))?;
        let dev = state
            .devices
            .lock()
            .unwrap()
            .register(client_id.public_key, "viewer")?;
        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move {
            let _ = serve_on_listener(srv_state, listener).await;
        });

        let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
        // Global read-only policy denies writer grant and blocks 'K' takeover.
        state.default_read_only.store(true, Ordering::Release);
        let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let tcp = TcpStream::connect(addr).await?;
        let tls = TlsConnector::from(cfg)
            .connect(tls::server_name(), tcp)
            .await?;
        let mut conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut term = std::future::poll_fn(|cx| conn.poll_new_outbound(cx)).await?;
        let driver = tokio::spawn(async move {
            while let Some(Ok(_)) = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)).await {}
        });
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
                cols: 80,
                rows: 24,
                read_only: false,
            },
        )
        .await?;
        let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
        assert!(!open_resp.writable, "global read-only must deny writer");
        wire::write_wire_frame(&mut term, b"K").await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut saw_denied = false;
        while tokio::time::Instant::now() < deadline {
            let f = tokio::time::timeout(Duration::from_secs(2), wire::read_wire_frame(&mut term))
                .await??;
            if f == vec![b'C', 0] {
                saw_denied = true;
                break;
            }
        }
        assert!(saw_denied, "server must reject K takeover with C(0)");
        let _ = wire::write_wire_frame(&mut term, b"D").await;
        driver.abort();

        // Device-level read-only also denies writer when global policy is RW.
        state.default_read_only.store(false, Ordering::Release);
        state.devices.lock().unwrap().set_read_only(&dev.id, true)?;
        let (cfg2, _) =
            tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let tcp2 = TcpStream::connect(addr).await?;
        let tls2 = TlsConnector::from(cfg2)
            .connect(tls::server_name(), tcp2)
            .await?;
        let mut conn2 =
            yamux::Connection::new(tls2.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut term2 = std::future::poll_fn(|cx| conn2.poll_new_outbound(cx)).await?;
        let driver2 = tokio::spawn(async move {
            while let Some(Ok(_)) = std::future::poll_fn(|cx| conn2.poll_next_inbound(cx)).await {}
        });
        term2.write_all(&[wire::STREAM_TERMINAL]).await?;
        wire::write_wire_json(
            &mut term2,
            &TerminalOpenReq {
                host_id: state.host_id.clone(),
                remote_project_id: proj.id,
                mode: TerminalOpenMode::Attach {
                    session_id: open_resp.session_id,
                    last_acked_seq: 0,
                },
                cols: 80,
                rows: 24,
                read_only: false,
            },
        )
        .await?;
        let resp2: TerminalOpenResp = wire::read_wire_json(&mut term2).await?;
        assert!(!resp2.writable, "per-device read-only must deny writer");
        let _ = wire::write_wire_frame(&mut term2, b"T").await;
        driver2.abort();
        srv_task.abort();
        Ok(())
    }
}
