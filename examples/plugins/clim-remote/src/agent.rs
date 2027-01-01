//! 被控端状态与 TLS 1.3 + yamux 服务循环；命令行在 `cli`，各类流在 `*_stream`，
//! 主控端可调用的方法在 `rpc`。
pub mod admin_ipc;
mod bulk_stream;
mod cli;
pub mod devices;
pub mod embedded;
pub mod helpers;
pub mod hooks;
pub mod host;
pub mod launch;
mod locate;
mod log_stream;
pub mod projects;
pub mod pty;
pub mod rpc;
pub mod tailer;
mod terminal_stream;
mod usage;

pub use cli::run_cli;

use crate::{
    tls::{self, IdentityKey},
    wire::{
        self, ClientHello, ControlMsg, PairReq, PairResp, PairUri, ServerHello, WireEvent,
        WireRpcReq, WireRpcResp,
    },
};
use anyhow::{Context, Result, bail, ensure};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError, workspace::RemoteProject};
use futures_util::{AsyncReadExt, AsyncWriteExt};
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, broadcast, mpsc},
};
use tokio_rustls::TlsAcceptor;
use tokio_util::compat::TokioAsyncReadCompatExt;

/// 每条连接同时执行的远程调用数，超出的排队。
const MAX_CONCURRENT_CALLS: usize = 32;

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
    usage: usage::Cache,
    system: rpc::system::Sampler,
    pub admin_endpoint: String,
    pub default_read_only: Arc<AtomicBool>,
    /// 由桌面版带起：项目树归宿主管，不能直接改 `projects.json`。
    pub desktop: AtomicBool,
    pub host: host::HostLink,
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
            usage: usage::Cache::default(),
            system: rpc::system::Sampler::default(),
            admin_endpoint,
            default_read_only: Arc::new(AtomicBool::new(false)),
            desktop: AtomicBool::new(false),
            host: host::HostLink::default(),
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
            "projects.list" => Ok(self
                .projects
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .list()
                .iter()
                .map(projects::redacted)
                .collect()),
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
                Ok(projects::redacted(&added))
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

    pub fn remote_projects(&self) -> Vec<RemoteProject> {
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

    /// `workspace.list_projects` 的结果，也是推送给对端的内容。
    pub fn project_tree(&self) -> Value {
        let folders = self
            .projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remote_folders();
        json!({ "projects": self.remote_projects(), "folders": folders })
    }

    /// 对端只在连接成功时拉取一次项目列表，之后的共享变更由本机推送。
    /// 调用前须释放 `projects` 锁。
    pub fn announce_projects(&self) {
        if self.hooks_tx.receiver_count() == 0 {
            return;
        }
        self.emit(wire::PROJECTS_CHANGED, self.project_tree());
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
    // 终端输出多是小包，攒包发送会让对方明显卡顿。
    tcp.set_nodelay(true)?;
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
    let calls = Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS));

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
                    let _ = terminal_stream::handle(state_c, stream, dev_id).await;
                });
            }
            wire::STREAM_LOG_TAIL => {
                tokio::spawn(async move {
                    let _ = log_stream::handle(state_c, stream).await;
                });
            }
            wire::STREAM_BULK => {
                let dev_id = device_id.as_ref().map(|(id, _)| id.clone());
                let calls = calls.clone();
                tokio::spawn(async move {
                    let _ = bulk_stream::handle(state_c, stream, dev_id, calls).await;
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
            features: rpc::features(),
            read_only: state.device_read_only(device_id.as_deref()),
            distro: wire::current_distro(),
        }),
    )
    .await?;

    let mut hook_rx = state.hooks_tx.subscribe();
    let (resp_tx, mut resp_rx) = mpsc::unbounded_channel::<WireRpcResp>();
    let mut requests = wire::FrameReader::default();
    loop {
        let msg = tokio::select! {
            ev = hook_rx.recv() => match ev {
                Ok(event) => ControlMsg::Event(event),
                // 积压过多时丢掉最旧的事件，继续收后面的。
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            Some(resp) = resp_rx.recv() => ControlMsg::Resp(resp),
            req = requests.json::<_, WireRpcReq>(&mut stream) => {
                let Ok(req) = req else { break };
                // 单独执行，慢请求不能挡住会话事件和其他请求。
                let state = state.clone();
                let resp_tx = resp_tx.clone();
                let caller = state.caller(device_id.clone(), req.read_only);
                tokio::task::spawn_blocking(move || {
                    let done =
                        rpc::dispatch(&state, &caller, &req.method, req.params, Vec::new());
                    let (result, error) = match done {
                        Ok(reply) => (Some(reply.result), None),
                        Err(err) => (None, Some(err)),
                    };
                    let _ = resp_tx.send(WireRpcResp { id: req.id, result, error });
                });
                continue;
            }
        };
        if wire::write_wire_json(&mut stream, &msg).await.is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
