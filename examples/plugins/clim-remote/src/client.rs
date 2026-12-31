//! Client connection pool, pairing flow, exponential-backoff reconnect,
//! Bridge event forwarding, and `terminal.provider.v2` stream proxying.
#![allow(dead_code)]

use crate::{
    agent::devices::clean_alias,
    tls::{self, IdentityKey, pubkey_fingerprint_short, write_secret_file},
    wire::{
        self, ClientHello, ControlMsg, PairReq, PairResp, PairUri, ServerHello, WireRpcReq,
        WireRpcResp,
    },
};
use anyhow::{Context, Result, bail};
use clim_plugin_sdk::bridge::{
    BULK_WINDOW, BridgeClient, BridgeInput, BridgeSender, ErrorCode, FLAG_END_STREAM, RpcError,
    TERM_WINDOW,
    telemetry::{LogSubscribeReq, LogSubscribeResp},
    terminal_v2::{TerminalOpenMode, TerminalOpenReq, TerminalOpenResp, TerminalStateUpdate},
    workspace::{RemoteHost, RemoteHostState, RemoteOs, RemoteProject},
};
use futures_util::AsyncWriteExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
};
use tokio_rustls::TlsConnector;
use tokio_util::compat::TokioAsyncReadCompatExt;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedHost {
    pub host_id: String,
    pub label: String,
    pub addr: String,
    pub host_pk_hex: String,
    pub fingerprint_short: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub last_connected_ms: i64,
    /// 用户起的备注名；`label` 每次连上都会换成对方上报的电脑名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

impl SavedHost {
    pub fn display_name(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.label)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct HostsFile {
    hosts: Vec<SavedHost>,
}

fn hex_encode_32(bytes: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_decode_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn parse_remote_os(raw: &str) -> RemoteOs {
    match raw {
        "linux" => RemoteOs::Linux,
        "macos" => RemoteOs::Macos,
        "windows" => RemoteOs::Windows,
        _ => RemoteOs::Other,
    }
}

struct HostRuntime {
    saved: SavedHost,
    state: RemoteHostState,
    os: RemoteOs,
    arch: String,
    error: Option<String>,
    projects: Vec<RemoteProject>,
    rpc_tx: Option<mpsc::UnboundedSender<OutboundRpc>>,
    stream_tx: Option<mpsc::UnboundedSender<oneshot::Sender<Result<yamux::Stream>>>>,
    want_connected: bool,
    /// 当前有效的重连循环；取消后再连会换号，旧循环据此退出。
    run_id: u64,
}

impl HostRuntime {
    fn to_dto(&self) -> RemoteHost {
        RemoteHost {
            host_id: self.saved.host_id.clone(),
            label: self.saved.display_name().to_owned(),
            endpoint_hint: self.saved.addr.clone(),
            state: self.state,
            os: self.os,
            arch: self.arch.clone(),
            fingerprint_short: self.saved.fingerprint_short.clone(),
            error: self.error.clone(),
        }
    }
}

struct OutboundRpc {
    method: String,
    params: Value,
    reply: oneshot::Sender<Result<Value, RpcError>>,
}

struct TerminalProxy {
    bridge_stream_id: u32,
    host_id: String,
    remote_project_id: String,
    session_id: Arc<Mutex<Option<String>>>,
    last_acked_seq: Arc<AtomicU64>,
    inbound_tx: mpsc::UnboundedSender<Vec<u8>>,
    closed: Arc<AtomicBool>,
}

struct UploadProxy {
    tx: mpsc::UnboundedSender<(Vec<u8>, bool)>,
}

struct ClientState {
    hosts_file: PathBuf,
    identity: IdentityKey,
    hosts: HashMap<String, HostRuntime>,
    terminals: HashMap<u32, TerminalProxy>,
    uploads: HashMap<u32, UploadProxy>,
    log_cancels: HashMap<u32, Arc<AtomicBool>>,
    bridge: Option<BridgeSender>,
    next_run: u64,
}

impl ClientState {
    /// 主机仍要保持连接，且 `run_id` 这轮循环没有被取消或替换。
    fn running(&mut self, host_id: &str, run_id: u64) -> Option<&mut HostRuntime> {
        self.hosts
            .get_mut(host_id)
            .filter(|h| h.want_connected && h.run_id == run_id)
    }

    fn load(storage_dir: &Path) -> Result<Self> {
        tls::ensure_crypto_ready()?;
        fs::create_dir_all(storage_dir)?;
        let identity = IdentityKey::load_or_create(&storage_dir.join("identity.key"))?;
        let hosts_file = storage_dir.join("hosts.json");
        let saved_hosts = if hosts_file.exists() {
            let parsed: HostsFile = serde_json::from_slice(&fs::read(&hosts_file)?)?;
            parsed.hosts
        } else {
            Vec::new()
        };
        let mut hosts = HashMap::new();
        for saved in saved_hosts {
            let id = saved.host_id.clone();
            hosts.insert(
                id,
                HostRuntime {
                    saved,
                    state: RemoteHostState::Offline,
                    os: RemoteOs::Other,
                    arch: String::new(),
                    error: None,
                    projects: Vec::new(),
                    rpc_tx: None,
                    stream_tx: None,
                    want_connected: false,
                    run_id: 0,
                },
            );
        }
        Ok(Self {
            hosts_file,
            identity,
            hosts,
            terminals: HashMap::new(),
            uploads: HashMap::new(),
            log_cancels: HashMap::new(),
            bridge: None,
            next_run: 1,
        })
    }

    fn save_hosts(&self) -> Result<()> {
        let hosts: Vec<SavedHost> = self.hosts.values().map(|h| h.saved.clone()).collect();
        let bytes = serde_json::to_vec_pretty(&HostsFile { hosts })?;
        write_secret_file(&self.hosts_file, &bytes)
    }

    fn host_dtos(&self) -> Vec<RemoteHost> {
        let mut list: Vec<RemoteHost> = self.hosts.values().map(HostRuntime::to_dto).collect();
        list.sort_by(|a, b| a.label.cmp(&b.label).then(a.host_id.cmp(&b.host_id)));
        list
    }

    fn emit_hosts(&self) {
        if let Some(ref bridge) = self.bridge {
            let _ = bridge.emit_event(
                "workspace.hosts_changed",
                json!({ "hosts": self.host_dtos() }),
            );
        }
    }

    fn emit_projects(&self, host_id: &str) {
        if let Some(ref bridge) = self.bridge
            && let Some(h) = self.hosts.get(host_id)
        {
            let _ = bridge.emit_event(
                "workspace.projects_changed",
                json!({ "hostId": host_id, "projects": h.projects }),
            );
        }
    }
}

#[derive(Clone)]
pub struct ClientEngine {
    state: Arc<Mutex<ClientState>>,
    rt: Arc<tokio::runtime::Runtime>,
}

impl ClientEngine {
    pub fn load(storage_dir: &Path) -> Result<Self> {
        let state = Arc::new(Mutex::new(ClientState::load(storage_dir)?));
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        Ok(Self { state, rt })
    }

    pub fn saved_hosts(&self) -> Vec<RemoteHost> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .host_dtos()
    }

    pub fn attach_bridge(&self, sender: BridgeSender) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.bridge = Some(sender);
        st.emit_hosts();
    }

    pub fn saved_hosts_detailed(&self) -> Vec<(RemoteHost, bool, i64)> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<(RemoteHost, bool, i64)> = st
            .hosts
            .values()
            .map(|h| (h.to_dto(), h.saved.read_only, h.saved.last_connected_ms))
            .collect();
        list.sort_by(|(a, _, ta), (b, _, tb)| {
            let ao = a.state == RemoteHostState::Online;
            let bo = b.state == RemoteHostState::Online;
            bo.cmp(&ao)
                .then(tb.cmp(ta))
                .then(a.label.cmp(&b.label))
                .then(a.host_id.cmp(&b.host_id))
        });
        list
    }

    pub fn set_host_read_only(&self, host_id: &str, read_only: bool) -> Result<bool> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(h) = st.hosts.get_mut(host_id) else {
            return Ok(false);
        };
        h.saved.read_only = read_only;
        st.save_hosts()?;
        st.emit_hosts();
        Ok(true)
    }

    /// 设置备注名，留空则恢复显示对方的电脑名。
    pub fn rename_host(&self, host_id: &str, alias: &str) -> Result<bool> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(h) = st.hosts.get_mut(host_id) else {
            return Ok(false);
        };
        let alias = clean_alias(alias).filter(|a| *a != h.saved.label);
        let old = std::mem::replace(&mut h.saved.alias, alias);
        if let Err(e) = st.save_hosts() {
            if let Some(h) = st.hosts.get_mut(host_id) {
                h.saved.alias = old;
            }
            return Err(e);
        }
        st.emit_hosts();
        Ok(true)
    }

    /// 对方上报的电脑名，改名时用来提示。
    pub fn host_computer_name(&self, host_id: &str) -> Option<String> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.hosts.get(host_id).map(|h| h.saved.label.clone())
    }

    pub fn normalize_addr(raw: &str) -> Result<String> {
        let s = raw.trim();
        if s.is_empty() {
            bail!("Please enter remote IP or host");
        }
        if s.starts_with("clim-remote://") {
            return Ok(s.to_owned());
        }
        let default_port = crate::agent::embedded::DEFAULT_PORT;
        if s.starts_with('[') {
            if s.contains("]:") {
                Ok(s.to_owned())
            } else if s.ends_with(']') {
                Ok(format!("{s}:{default_port}"))
            } else {
                bail!("Invalid IPv6 address: {s}");
            }
        } else if s.matches(':').count() == 1 {
            Ok(s.to_owned())
        } else if s.contains(':') {
            // Bare IPv6 address without brackets.
            Ok(format!("[{s}]:{default_port}"))
        } else {
            Ok(format!("{s}:{default_port}"))
        }
    }

    /// One-step connect matching remote-desktop UX:
    /// - Accepts `clim-remote://pair/v1?...` URI, OR `ip[:port]` / `host[:port]` + password.
    /// - If the target address is already paired and no new password is provided,
    ///   updates `read_only` and reconnects using the pinned Ed25519 key.
    pub fn connect_by_addr(
        &self,
        addr_or_uri: &str,
        password: Option<&str>,
        read_only: bool,
    ) -> Result<SavedHost> {
        let input = addr_or_uri.trim();
        let pw_trimmed = password.map(str::trim).filter(|s| !s.is_empty());
        if input.starts_with("clim-remote://") {
            return self.pair_and_save_with_mode(input, None, read_only);
        }
        if let Some(pw) = pw_trimmed
            && pw.starts_with("clim-remote://")
        {
            return self.pair_and_save_with_mode(pw, None, read_only);
        }
        let addr = Self::normalize_addr(input)?;
        if pw_trimmed.is_none() {
            let existing = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(h) = st.hosts.values_mut().find(|h| h.saved.addr == addr) {
                    h.saved.read_only = read_only;
                    let saved = h.saved.clone();
                    let _ = st.save_hosts();
                    Some(saved)
                } else {
                    None
                }
            };
            if let Some(saved) = existing {
                self.connect_host(&saved.host_id);
                return Ok(saved);
            }
            bail!("Please enter the connection password for first-time pairing");
        }
        self.pair_and_save_with_mode(&addr, pw_trimmed, read_only)
    }

    pub fn pair_and_save(&self, uri_or_addr: &str, manual_code: Option<&str>) -> Result<SavedHost> {
        self.pair_and_save_with_mode(uri_or_addr, manual_code, false)
    }

    pub fn pair_and_save_with_mode(
        &self,
        uri_or_addr: &str,
        manual_code: Option<&str>,
        read_only: bool,
    ) -> Result<SavedHost> {
        let (addr, expected_fp, code) = if uri_or_addr.trim().starts_with("clim-remote://") {
            let parsed = PairUri::parse(uri_or_addr)?;
            (parsed.addr, Some(parsed.fingerprint_hex), parsed.code)
        } else {
            let code = manual_code
                .map(str::trim)
                .filter(|c| c.len() >= 4 && c.len() <= 64 && !c.chars().any(char::is_control))
                .context("Password must be 4-64 printable characters")?
                .to_owned();
            (Self::normalize_addr(uri_or_addr)?, None, code)
        };
        let identity = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .identity
            .clone();
        let mut saved = self.rt.block_on(async move {
            let (cfg, observed) = tls::build_client_config(&identity, None, expected_fp)?;
            let tcp = TcpStream::connect(&addr)
                .await
                .with_context(|| format!("failed to connect to {addr}"))?;
            let tls = TlsConnector::from(cfg)
                .connect(tls::server_name(), tcp)
                .await
                .context("TLS 1.3 handshake failed during pairing")?;
            let host_pk = observed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .context("missing server public key")?;
            let ekm = tls::export_ekm_client(tls.get_ref().1)?;
            let proof = tls::compute_pair_proof(&code, &ekm, &host_pk, &identity.public_key);

            let mut conn =
                yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
            let mut st = std::future::poll_fn(|cx| conn.poll_new_outbound(cx)).await?;
            let drive = tokio::spawn(async move {
                while let Some(Ok(_)) = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)).await
                {
                }
            });
            st.write_all(&[wire::STREAM_PAIR]).await?;
            wire::write_wire_json(
                &mut st,
                &PairReq {
                    client_pk: identity.public_key,
                    device_name: wire::device_name(),
                    proof,
                },
            )
            .await?;
            let resp: PairResp = wire::read_wire_json(&mut st).await?;
            drive.abort();
            if !resp.ok {
                let err = resp
                    .error
                    .unwrap_or_else(|| RpcError::new(ErrorCode::Unauthorized, "pairing rejected"));
                bail!("{err}");
            }
            let host_id = resp.host_id.context("pairing response missing hostId")?;
            let label = resp.host_label.unwrap_or_else(|| host_id.clone());
            Ok::<_, anyhow::Error>(SavedHost {
                host_id,
                label,
                addr,
                host_pk_hex: hex_encode_32(&host_pk),
                fingerprint_short: pubkey_fingerprint_short(&host_pk),
                read_only,
                last_connected_ms: now_ms(),
                alias: None,
            })
        })?;
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // 重新配对同一台主机时保留备注名。
            saved.alias = st
                .hosts
                .get(&saved.host_id)
                .and_then(|h| h.saved.alias.clone());
            st.hosts.insert(
                saved.host_id.clone(),
                HostRuntime {
                    saved: saved.clone(),
                    state: RemoteHostState::Offline,
                    os: RemoteOs::Other,
                    arch: String::new(),
                    error: None,
                    projects: Vec::new(),
                    rpc_tx: None,
                    stream_tx: None,
                    want_connected: false,
                    run_id: 0,
                },
            );
            st.save_hosts()?;
            st.emit_hosts();
        }
        self.connect_host(&saved.host_id);
        Ok(saved)
    }

    pub fn remove_host(&self, host_id: &str) -> Result<()> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut h) = st.hosts.remove(host_id) {
            h.want_connected = false;
            h.rpc_tx.take();
            h.stream_tx.take();
            st.save_hosts()?;
            st.emit_hosts();
        }
        Ok(())
    }

    pub fn connect_host(&self, host_id: &str) {
        let start = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let run_id = st.next_run;
            let Some(h) = st.hosts.get_mut(host_id) else {
                return;
            };
            if h.want_connected {
                return;
            }
            h.want_connected = true;
            h.run_id = run_id;
            h.state = RemoteHostState::Connecting;
            h.error = None;
            let saved = h.saved.clone();
            let identity = st.identity.clone();
            st.next_run += 1;
            st.emit_hosts();
            (saved, identity, run_id)
        };
        let engine_state = self.state.clone();
        self.rt.spawn(async move {
            run_host_loop(engine_state, start.0, start.1, start.2).await;
        });
    }

    pub fn disconnect_host(&self, host_id: &str) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = st.hosts.get_mut(host_id) {
            h.want_connected = false;
            h.rpc_tx.take();
            h.stream_tx.take();
            h.state = RemoteHostState::Offline;
            h.error = None;
            st.emit_hosts();
        }
    }

    pub fn rpc(&self, host_id: &str, method: &str, params: Value) -> Result<Value, RpcError> {
        let tx = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.hosts
                .get(host_id)
                .and_then(|h| h.rpc_tx.clone())
                .ok_or_else(|| RpcError::new(ErrorCode::HostOffline, "host is not connected"))?
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(OutboundRpc {
            method: method.to_owned(),
            params,
            reply: reply_tx,
        })
        .map_err(|_| RpcError::new(ErrorCode::HostOffline, "host connection dropped"))?;
        self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(15), reply_rx)
                .await
                .map_err(|_| RpcError::new(ErrorCode::HostOffline, "RPC timeout"))?
                .map_err(|_| RpcError::new(ErrorCode::HostOffline, "RPC channel closed"))?
        })
    }

    pub fn serve_bridge_loop(&self, mut client: BridgeClient) {
        let sender = client.sender();
        self.attach_bridge(sender.clone());
        loop {
            match client.next_input() {
                Ok(BridgeInput::Request { id, method, params }) => {
                    self.handle_bridge_rpc(&sender, id, &method, params);
                }
                Ok(BridgeInput::StreamOpen {
                    stream_id,
                    method,
                    params,
                }) => match method.as_str() {
                    "terminal.open" => self.handle_bridge_terminal_open(&sender, stream_id, params),
                    "telemetry.subscribe_log" => {
                        self.handle_bridge_log_subscribe(&sender, stream_id, params)
                    }
                    "telemetry.upload_attachment" => {
                        self.handle_bridge_upload_attachment(&sender, stream_id, params)
                    }
                    "telemetry.fetch_transcript_image" => {
                        self.handle_bridge_fetch_image(&sender, stream_id, params)
                    }
                    _ => {
                        let _ = sender.respond_err(
                            stream_id,
                            0,
                            RpcError::new(
                                ErrorCode::Internal,
                                format!("unsupported stream method: {method}"),
                            ),
                        );
                    }
                },
                Ok(BridgeInput::StreamData {
                    stream_id,
                    flags,
                    payload,
                }) => {
                    let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(proxy) = st.terminals.get(&stream_id) {
                        if let Some((&b'A', body)) = payload.split_first()
                            && body.len() == 8
                        {
                            let seq = u64::from_be_bytes(body.try_into().unwrap());
                            proxy.last_acked_seq.fetch_max(seq, Ordering::Release);
                        }
                        if payload.first() == Some(&b'D') || payload.first() == Some(&b'T') {
                            proxy.closed.store(true, Ordering::Release);
                        }
                        let _ = proxy.inbound_tx.send(payload);
                    } else if let Some(upload) = st.uploads.get(&stream_id) {
                        let end = flags & FLAG_END_STREAM != 0;
                        let _ = upload.tx.send((payload, end));
                    }
                }
                Ok(BridgeInput::StreamWindow { .. }) | Ok(BridgeInput::Cancel { .. }) => {}
                Ok(BridgeInput::StreamClose { stream_id, .. }) => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(proxy) = st.terminals.remove(&stream_id) {
                        proxy.closed.store(true, Ordering::Release);
                        let _ = proxy.inbound_tx.send(vec![b'D']);
                    }
                    if let Some(cancel) = st.log_cancels.remove(&stream_id) {
                        cancel.store(true, Ordering::Release);
                    }
                    st.uploads.remove(&stream_id);
                }
                Ok(BridgeInput::Closed) | Err(_) => break,
            }
        }
    }

    fn handle_bridge_rpc(&self, sender: &BridgeSender, id: u64, method: &str, params: Value) {
        let res: Result<Value, RpcError> = match method {
            "workspace.list_hosts" => {
                let hosts = self.saved_hosts();
                Ok(json!({ "hosts": hosts }))
            }
            "workspace.list_projects" => {
                let host_id = params["hostId"].as_str().unwrap_or("");
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let projects = st
                    .hosts
                    .get(host_id)
                    .map(|h| h.projects.clone())
                    .unwrap_or_default();
                Ok(json!({ "projects": projects }))
            }
            "workspace.connect_host" => {
                let host_id = params["hostId"].as_str().unwrap_or("");
                self.connect_host(host_id);
                Ok(json!({}))
            }
            "workspace.disconnect_host" => {
                let host_id = params["hostId"].as_str().unwrap_or("");
                self.disconnect_host(host_id);
                Ok(json!({}))
            }
            "workspace.rename_host" => {
                let host_id = params["hostId"].as_str().unwrap_or("");
                match self.rename_host(host_id, params["name"].as_str().unwrap_or("")) {
                    Ok(true) => Ok(json!({})),
                    Ok(false) => Err(RpcError::new(ErrorCode::Internal, "host not found")),
                    Err(e) => Err(RpcError::new(ErrorCode::Internal, format!("{e:#}"))),
                }
            }
            "workspace.terminate_session"
            | "telemetry.git_branch"
            | "telemetry.mention_paths"
            | "telemetry.read_cli_history"
            | "telemetry.read_model_catalog" => {
                let host_id = params["hostId"].as_str().unwrap_or("").to_owned();
                self.rpc(&host_id, method, params)
            }
            _ => Err(RpcError::new(
                ErrorCode::Internal,
                format!("unknown bridge method: {method}"),
            )),
        };
        match res {
            Ok(v) => {
                let _ = sender.respond_ok(0, id, v);
            }
            Err(e) => {
                let _ = sender.respond_err(0, id, e);
            }
        }
    }

    fn handle_bridge_terminal_open(&self, sender: &BridgeSender, stream_id: u32, params: Value) {
        let mut req: TerminalOpenReq = match serde_json::from_value(params) {
            Ok(r) => r,
            Err(e) => {
                let _ = sender.respond_err(
                    stream_id,
                    0,
                    RpcError::new(ErrorCode::Internal, format!("invalid terminal.open: {e}")),
                );
                return;
            }
        };
        if self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hosts
            .get(&req.host_id)
            .is_some_and(|h| h.saved.read_only)
        {
            req.read_only = true;
        }
        let (inbound_tx, inbound_rx) = mpsc::unbounded_channel();
        let closed = Arc::new(AtomicBool::new(false));
        let session_id = Arc::new(Mutex::new(match &req.mode {
            TerminalOpenMode::Attach { session_id, .. } => Some(session_id.clone()),
            TerminalOpenMode::Spawn { .. } => None,
        }));
        let last_acked_seq = Arc::new(AtomicU64::new(match &req.mode {
            TerminalOpenMode::Attach { last_acked_seq, .. } => *last_acked_seq,
            TerminalOpenMode::Spawn { .. } => 0,
        }));
        let proxy = TerminalProxy {
            bridge_stream_id: stream_id,
            host_id: req.host_id.clone(),
            remote_project_id: req.remote_project_id.clone(),
            session_id: session_id.clone(),
            last_acked_seq: last_acked_seq.clone(),
            inbound_tx,
            closed: closed.clone(),
        };
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .terminals
            .insert(stream_id, proxy);
        sender.set_initial_credit(stream_id, TERM_WINDOW);

        let state_c = self.state.clone();
        let sender_c = sender.clone();
        self.rt.spawn(async move {
            proxy_terminal_loop(
                state_c,
                sender_c,
                stream_id,
                req,
                session_id,
                last_acked_seq,
                inbound_rx,
                closed,
            )
            .await;
        });
    }

    fn handle_bridge_log_subscribe(&self, sender: &BridgeSender, stream_id: u32, params: Value) {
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
            while !cancel.load(Ordering::Acquire) {
                match wire::read_wire_frame(&mut remote).await {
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

    fn handle_bridge_upload_attachment(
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

    fn handle_bridge_fetch_image(&self, sender: &BridgeSender, stream_id: u32, params: Value) {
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

async fn open_remote_stream(
    state: &Arc<Mutex<ClientState>>,
    host_id: &str,
) -> Result<yamux::Stream, RpcError> {
    let stream_tx = state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hosts
        .get(host_id)
        .and_then(|h| h.stream_tx.clone())
        .ok_or_else(|| RpcError::new(ErrorCode::HostOffline, "host not connected"))?;
    let (rep_tx, rep_rx) = oneshot::channel();
    stream_tx
        .send(rep_tx)
        .map_err(|_| RpcError::new(ErrorCode::HostOffline, "host stream closed"))?;
    rep_rx
        .await
        .map_err(|_| RpcError::new(ErrorCode::HostOffline, "stream channel closed"))?
        .map_err(|e| RpcError::new(ErrorCode::HostOffline, format!("open stream failed: {e}")))
}

async fn run_host_loop(
    state: Arc<Mutex<ClientState>>,
    saved: SavedHost,
    identity: IdentityKey,
    run_id: u64,
) {
    let Some(host_pk) = hex_decode_32(&saved.host_pk_hex) else {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = st.running(&saved.host_id, run_id) {
            h.state = RemoteHostState::Incompatible;
            h.error = Some("invalid pinned host public key".into());
            h.want_connected = false;
            st.emit_hosts();
        }
        return;
    };

    let mut backoff = Duration::from_secs(1);
    loop {
        let want = state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running(&saved.host_id, run_id)
            .is_some();
        if !want {
            return;
        }

        let res = connect_once(&state, &saved, host_pk, &identity, run_id).await;
        let stop_permanently = match res {
            Ok(()) => {
                backoff = Duration::from_secs(1);
                false
            }
            Err((err_code, msg)) => {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                let stop = matches!(
                    err_code,
                    Some(ErrorCode::ProtocolMismatch | ErrorCode::AuthRevoked)
                );
                if let Some(h) = st.running(&saved.host_id, run_id) {
                    h.rpc_tx.take();
                    h.stream_tx.take();
                    h.state = match err_code {
                        Some(ErrorCode::ProtocolMismatch) => RemoteHostState::Incompatible,
                        Some(ErrorCode::AuthRevoked) => RemoteHostState::AuthRevoked,
                        _ => RemoteHostState::Offline,
                    };
                    h.error = Some(msg);
                    if stop {
                        h.want_connected = false;
                    }
                    st.emit_hosts();
                }
                stop
            }
        };
        if stop_permanently {
            return;
        }
        let still_want = state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running(&saved.host_id, run_id)
            .is_some();
        if !still_want {
            return;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(15));
    }
}

async fn connect_once(
    state: &Arc<Mutex<ClientState>>,
    saved: &SavedHost,
    host_pk: [u8; 32],
    identity: &IdentityKey,
    run_id: u64,
) -> Result<(), (Option<ErrorCode>, String)> {
    let (cfg, _) = tls::build_client_config(identity, Some(host_pk), None)
        .map_err(|e| (None, e.to_string()))?;
    let tcp = TcpStream::connect(&saved.addr)
        .await
        .map_err(|e| (None, e.to_string()))?;
    let tls = TlsConnector::from(cfg)
        .connect(tls::server_name(), tcp)
        .await
        .map_err(|e| (None, format!("TLS failed: {e}")))?;

    let mut conn =
        yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
    let (stream_req_tx, mut stream_req_rx) =
        mpsc::unbounded_channel::<oneshot::Sender<Result<yamux::Stream>>>();
    let mut ctrl = std::future::poll_fn(|cx| conn.poll_new_outbound(cx))
        .await
        .map_err(|e| (None, e.to_string()))?;

    let driver = tokio::spawn(async move {
        loop {
            tokio::select! {
                req = stream_req_rx.recv() => {
                    let Some(reply) = req else { break };
                    let res = std::future::poll_fn(|cx| conn.poll_new_outbound(cx))
                        .await
                        .map_err(|e| anyhow::anyhow!("{e}"));
                    let _ = reply.send(res);
                }
                inbound = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)) => {
                    match inbound {
                        Some(Ok(_)) => {}
                        _ => break,
                    }
                }
            }
        }
    });

    ctrl.write_all(&[wire::STREAM_CONTROL])
        .await
        .map_err(|e| (None, e.to_string()))?;
    wire::write_wire_json(
        &mut ctrl,
        &ClientHello {
            protocol_version: wire::PROTOCOL_VERSION,
            device_name: wire::device_name(),
        },
    )
    .await
    .map_err(|e| (None, e.to_string()))?;

    let hello_msg: ControlMsg = wire::read_wire_json(&mut ctrl)
        .await
        .map_err(|e| (None, format!("control handshake failed: {e}")))?;
    let server_hello: ServerHello = match hello_msg {
        ControlMsg::Hello(h) => h,
        ControlMsg::Error(e) if e.code == ErrorCode::ProtocolMismatch as i32 => {
            driver.abort();
            return Err((Some(ErrorCode::ProtocolMismatch), e.message));
        }
        ControlMsg::Error(e) if e.code == ErrorCode::AuthRevoked as i32 => {
            driver.abort();
            return Err((Some(ErrorCode::AuthRevoked), e.message));
        }
        ControlMsg::Error(e) => {
            driver.abort();
            return Err((None, e.message));
        }
        _ => {
            driver.abort();
            return Err((None, "unexpected control handshake reply".into()));
        }
    };

    let (rpc_tx, mut rpc_rx) = mpsc::unbounded_channel::<OutboundRpc>();
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = st.running(&saved.host_id, run_id) {
            h.state = RemoteHostState::Online;
            h.os = parse_remote_os(&server_hello.os);
            h.arch = server_hello.arch;
            h.saved.label = server_hello.host_label;
            h.saved.last_connected_ms = now_ms();
            h.error = None;
            h.rpc_tx = Some(rpc_tx.clone());
            h.stream_tx = Some(stream_req_tx);
            let _ = st.save_hosts();
            st.emit_hosts();
        } else {
            // 握手途中已取消或另起了一轮连接。
            driver.abort();
            return Ok(());
        }
    }

    // Fetch initial project list automatically.
    let state_fetch = state.clone();
    let hid_fetch = saved.host_id.clone();
    // 推送可能先于首次拉取的结果处理完，此时不能再用较旧的列表覆盖。
    let pushed = Arc::new(AtomicBool::new(false));
    let pushed_fetch = pushed.clone();
    tokio::spawn(async move {
        let (tx, rx) = oneshot::channel();
        if rpc_tx
            .send(OutboundRpc {
                method: "workspace.list_projects".into(),
                params: json!({}),
                reply: tx,
            })
            .is_ok()
            && let Ok(Ok(val)) = rx.await
            && let Ok(projs) = serde_json::from_value::<Vec<RemoteProject>>(val["projects"].clone())
        {
            let mut st = state_fetch.lock().unwrap_or_else(|e| e.into_inner());
            if !pushed_fetch.load(Ordering::Acquire)
                && let Some(h) = st.hosts.get_mut(&hid_fetch)
            {
                h.projects = projs;
                st.emit_projects(&hid_fetch);
            }
        }
    });

    let mut next_id = 1u64;
    let mut pending: HashMap<u64, oneshot::Sender<Result<Value, RpcError>>> = HashMap::new();
    let result = loop {
        tokio::select! {
            out = rpc_rx.recv() => {
                let Some(req) = out else { break Ok(()) };
                let id = next_id;
                next_id += 1;
                pending.insert(id, req.reply);
                if wire::write_wire_json(
                    &mut ctrl,
                    &WireRpcReq { id, method: req.method, params: req.params },
                ).await.is_err() {
                    break Err((None, "control connection closed".into()));
                }
            }
            msg = wire::read_wire_json::<_, ControlMsg>(&mut ctrl) => {
                match msg {
                    Ok(ControlMsg::Resp(WireRpcResp { id, result, error })) => {
                        if let Some(tx) = pending.remove(&id) {
                            let _ = tx.send(match error {
                                Some(err) => Err(err),
                                None => Ok(result.unwrap_or(Value::Null)),
                            });
                        }
                    }
                    Ok(ControlMsg::Event(mut ev)) if ev.event == wire::PROJECTS_CHANGED => {
                        if let Ok(projs) =
                            serde_json::from_value::<Vec<RemoteProject>>(ev.data["projects"].take())
                        {
                            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                            pushed.store(true, Ordering::Release);
                            if let Some(h) = st.hosts.get_mut(&saved.host_id) {
                                h.projects = projs;
                                st.emit_projects(&saved.host_id);
                            }
                        }
                    }
                    Ok(ControlMsg::Event(ev)) => {
                        let st = state.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(ref bridge) = st.bridge {
                            let _ = bridge.emit_event(&ev.event, ev.data);
                        }
                    }
                    _ => break Err((None, "control stream disconnected".into())),
                }
            }
        }
    };

    for (_, tx) in pending {
        let _ = tx.send(Err(RpcError::new(
            ErrorCode::HostOffline,
            "connection closed",
        )));
    }
    driver.abort();
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        // 用户主动断开时 disconnect_host 已改好状态，这里只处理意外中断。
        if let Some(h) = st.running(&saved.host_id, run_id) {
            h.rpc_tx.take();
            h.stream_tx.take();
            h.state = RemoteHostState::Connecting;
            st.emit_hosts();
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn proxy_terminal_loop(
    state: Arc<Mutex<ClientState>>,
    sender: BridgeSender,
    bridge_stream_id: u32,
    initial_req: TerminalOpenReq,
    session_id: Arc<Mutex<Option<String>>>,
    last_acked_seq: Arc<AtomicU64>,
    mut inbound_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    closed: Arc<AtomicBool>,
) {
    let mut first = true;
    while !closed.load(Ordering::Acquire) {
        let stream_tx = {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.hosts
                .get(&initial_req.host_id)
                .and_then(|h| h.stream_tx.clone())
        };
        let Some(stream_tx) = stream_tx else {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "host not connected"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        };
        let (rep_tx, rep_rx) = oneshot::channel();
        if stream_tx.send(rep_tx).is_err() {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "host stream closed"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let Ok(Ok(mut remote)) = rep_rx.await else {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "failed to open remote stream"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        };

        let open_req = if first {
            initial_req.clone()
        } else {
            let Some(sid) = session_id.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
                break;
            };
            TerminalOpenReq {
                host_id: initial_req.host_id.clone(),
                remote_project_id: initial_req.remote_project_id.clone(),
                mode: TerminalOpenMode::Attach {
                    session_id: sid,
                    last_acked_seq: last_acked_seq.load(Ordering::Acquire),
                },
                cols: initial_req.cols,
                rows: initial_req.rows,
                read_only: initial_req.read_only,
            }
        };

        if remote.write_all(&[wire::STREAM_TERMINAL]).await.is_err()
            || wire::write_wire_json(&mut remote, &open_req).await.is_err()
        {
            if first {
                let _ = sender.respond_err(
                    bridge_stream_id,
                    0,
                    RpcError::new(ErrorCode::HostOffline, "terminal open write failed"),
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let resp: TerminalOpenResp = match wire::read_wire_json(&mut remote).await {
            Ok(r) => r,
            Err(e) => {
                if first {
                    let _ = sender.respond_err(
                        bridge_stream_id,
                        0,
                        RpcError::new(ErrorCode::HostOffline, format!("terminal open failed: {e}")),
                    );
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        *session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(resp.session_id.clone());

        if first {
            let _ = sender.respond_ok(
                bridge_stream_id,
                0,
                serde_json::to_value(&resp).unwrap_or(Value::Null),
            );
            first = false;
        } else {
            let update = TerminalStateUpdate {
                conn_state: "connected".into(),
                role: if resp.writable { "writer" } else { "reader" }.into(),
                truncated: resp.truncated,
                reason: None,
            };
            let mut s_frame = vec![b'S'];
            s_frame.extend_from_slice(&serde_json::to_vec(&update).unwrap_or_default());
            let _ = sender.send_data(bridge_stream_id, s_frame, 0);
            let _ = sender.send_data(bridge_stream_id, vec![b'C', u8::from(resp.writable)], 0);
        }

        let mut exited = false;
        let mut user_closed = false;
        loop {
            tokio::select! {
                in_msg = inbound_rx.recv() => {
                    let Some(payload) = in_msg else {
                        user_closed = true;
                        break;
                    };
                    if payload.first() == Some(&b'D') || payload.first() == Some(&b'T') {
                        let _ = wire::write_wire_frame(&mut remote, &payload).await;
                        user_closed = true;
                        break;
                    }
                    if wire::write_wire_frame(&mut remote, &payload).await.is_err() {
                        break;
                    }
                }
                out_msg = wire::read_wire_frame(&mut remote) => {
                    let Ok(payload) = out_msg else { break };
                    if payload.first() == Some(&b'X') {
                        exited = true;
                    }
                    if sender.send_data(bridge_stream_id, payload, 0).is_err() {
                        user_closed = true;
                        break;
                    }
                    if exited {
                        break;
                    }
                }
            }
        }
        if exited || user_closed || closed.load(Ordering::Acquire) {
            break;
        }
        // Network dropped mid-session: IMMEDIATELY freeze host input queue and signal reconnect.
        let _ = sender.send_data(bridge_stream_id, vec![b'C', 0], 0);
        let update = TerminalStateUpdate {
            conn_state: "reconnecting".into(),
            role: "reader".into(),
            truncated: false,
            reason: Some("connection interrupted".into()),
        };
        let mut s_frame = vec![b'S'];
        s_frame.extend_from_slice(&serde_json::to_vec(&update).unwrap_or_default());
        let _ = sender.send_data(bridge_stream_id, s_frame, 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .terminals
        .remove(&bridge_stream_id);
    let _ = sender.close_stream(bridge_stream_id, None);
}

#[allow(dead_code)]
pub fn spawn_bridge_thread(engine: ClientEngine) {
    let _ = thread::Builder::new()
        .name("clim-remote-bridge".into())
        .spawn(move || {
            if let Ok(Some(client)) = BridgeClient::connect_from_env() {
                engine.serve_bridge_loop(client);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AgentState, serve_on_listener};
    use tokio::net::TcpListener;

    /// 重试等待期间取消再连，旧的重连循环必须退出，否则每轮都会连两次。
    #[tokio::test]
    async fn cancelling_a_retry_and_reconnecting_keeps_one_loop() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?.to_string();
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = attempts.clone();
        tokio::spawn(async move {
            // 接上就断，让每次连接都失败。
            while listener.accept().await.is_ok() {
                seen.fetch_add(1, Ordering::SeqCst);
            }
        });
        let engine = ClientEngine::load(dir.path())?;
        engine.state.lock().unwrap().hosts.insert(
            "h".into(),
            HostRuntime {
                saved: SavedHost {
                    host_id: "h".into(),
                    label: "h".into(),
                    addr,
                    host_pk_hex: hex_encode_32(&IdentityKey::generate().public_key),
                    fingerprint_short: String::new(),
                    read_only: false,
                    last_connected_ms: 0,
                    alias: None,
                },
                state: RemoteHostState::Offline,
                os: RemoteOs::Other,
                arch: String::new(),
                error: None,
                projects: Vec::new(),
                rpc_tx: None,
                stream_tx: None,
                want_connected: false,
                run_id: 0,
            },
        );
        engine.connect_host("h");
        tokio::time::timeout(Duration::from_secs(10), async {
            while engine.saved_hosts()[0].error.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        engine.disconnect_host("h");
        engine.connect_host("h");
        // 失败后依次等 1、2 秒：只剩一个循环时，两秒内最多 1 + 2 次。
        tokio::time::sleep(Duration::from_secs(2)).await;
        let n = attempts.load(Ordering::SeqCst);
        assert!((2..=3).contains(&n), "{n} attempts");
        engine.disconnect_host("h");
        tokio::task::spawn_blocking(move || drop(engine)).await?;
        Ok(())
    }

    #[tokio::test]
    async fn client_engine_pairs_lists_projects_and_runs_shell_rpc() -> Result<()> {
        let agent_dir = tempfile::tempdir()?;
        let client_dir = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let agent = AgentState::load(agent_dir.path(), addr)?;
        let proj =
            agent
                .projects
                .lock()
                .unwrap()
                .add(proj_dir.path(), Some("alpha".into()), false)?;

        let srv_agent = agent.clone();
        let srv = tokio::spawn(async move {
            let _ = serve_on_listener(srv_agent, listener).await;
        });

        let challenge = agent
            .handle_admin(crate::agent::admin_ipc::AdminReq {
                method: "pair".into(),
                params: json!({ "ttl": 120 }),
            })
            .result
            .unwrap();
        let uri = challenge["uri"].as_str().unwrap().to_owned();

        let engine = ClientEngine::load(client_dir.path())?;
        let saved = tokio::task::spawn_blocking({
            let engine = engine.clone();
            move || engine.pair_and_save(&uri, None)
        })
        .await??;
        assert_eq!(saved.host_id, agent.host_id);

        // Wait for auto-connect + project list sync.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let hosts = engine.saved_hosts();
            if hosts.iter().any(|h| h.state == RemoteHostState::Online) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "host did not come online"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let res = tokio::task::spawn_blocking({
            let engine = engine.clone();
            let hid = saved.host_id.clone();
            move || engine.rpc(&hid, "workspace.list_projects", json!({}))
        })
        .await??;
        assert_eq!(res["projects"][0]["remoteProjectId"], proj.id);

        // 保持连接时增减共享项目，对端列表自动更新，不必重连。
        let extra_dir = tempfile::tempdir()?;
        let admin = |method: &str, params: Value| {
            agent
                .handle_admin(crate::agent::admin_ipc::AdminReq {
                    method: method.into(),
                    params,
                })
                .result
                .unwrap()
        };
        let names = |engine: &ClientEngine| {
            let st = engine.state.lock().unwrap();
            let projects = &st.hosts[&saved.host_id].projects;
            projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>()
        };
        let extra = admin(
            "projects.add",
            json!({ "dir": extra_dir.path(), "name": "beta" }),
        );
        for expected in [vec!["alpha", "beta"], vec!["beta"]] {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while names(&engine) != expected {
                assert!(
                    std::time::Instant::now() < deadline,
                    "expected {expected:?}, got {:?}",
                    names(&engine)
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if expected.len() == 2 {
                admin("projects.remove", json!({ "id": proj.id }));
            }
        }
        assert_eq!(extra["name"], "beta");

        engine.disconnect_host(&saved.host_id);
        srv.abort();
        let _ = tokio::task::spawn_blocking(move || drop(engine)).await;
        Ok(())
    }

    #[tokio::test]
    async fn connect_by_addr_normalizes_pairs_with_password_and_honors_read_only() -> Result<()> {
        assert_eq!(
            ClientEngine::normalize_addr("192.168.1.20")?,
            "192.168.1.20:7420"
        );
        assert_eq!(
            ClientEngine::normalize_addr("192.168.1.20:9000")?,
            "192.168.1.20:9000"
        );
        assert_eq!(ClientEngine::normalize_addr("[::1]")?, "[::1]:7420");
        assert_eq!(ClientEngine::normalize_addr("[::1]:8888")?, "[::1]:8888");
        assert_eq!(ClientEngine::normalize_addr("fe80::1")?, "[fe80::1]:7420");

        let agent_dir = tempfile::tempdir()?;
        let client_dir = tempfile::tempdir()?;
        let proj_dir = tempfile::tempdir()?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let agent = AgentState::load(agent_dir.path(), addr)?;
        let temp_pw = agent.pairing.lock().unwrap().refresh_temp_password();
        let _proj =
            agent
                .projects
                .lock()
                .unwrap()
                .add(proj_dir.path(), Some("ro-proj".into()), false)?;

        let srv_agent = agent.clone();
        let srv = tokio::spawn(async move {
            let _ = serve_on_listener(srv_agent, listener).await;
        });

        let engine = ClientEngine::load(client_dir.path())?;
        let addr_str = addr.to_string();
        let saved = tokio::task::spawn_blocking({
            let engine = engine.clone();
            let addr_str = addr_str.clone();
            let temp_pw = temp_pw.clone();
            move || engine.connect_by_addr(&addr_str, Some(&temp_pw), true)
        })
        .await??;
        assert!(saved.read_only);
        assert!(engine.saved_hosts_detailed()[0].1);

        // Also confirm fixed password pairing works via IP:Port without a pairing URI.
        agent
            .pairing
            .lock()
            .unwrap()
            .set_fixed_password("FixedLAN#2026".into())
            .unwrap();
        let client2_dir = tempfile::tempdir()?;
        let engine2 = ClientEngine::load(client2_dir.path())?;
        let saved2 = tokio::task::spawn_blocking({
            let engine2 = engine2.clone();
            let addr_str = addr_str.clone();
            move || engine2.connect_by_addr(&addr_str, Some("FixedLAN#2026"), false)
        })
        .await??;
        assert!(!saved2.read_only);

        // Reconnecting without password reuses pinned key and flips read_only mode.
        let saved2_ro = tokio::task::spawn_blocking({
            let engine2 = engine2.clone();
            move || engine2.connect_by_addr(&addr_str, None, true)
        })
        .await??;
        assert!(saved2_ro.read_only);

        engine.disconnect_host(&saved.host_id);
        engine2.disconnect_host(&saved2.host_id);
        srv.abort();
        let _ = tokio::task::spawn_blocking(move || {
            drop(engine);
            drop(engine2);
        })
        .await;
        Ok(())
    }
}
