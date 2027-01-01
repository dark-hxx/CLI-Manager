//! Client connection pool, pairing flow, exponential-backoff reconnect,
//! Bridge event forwarding, and `terminal.provider.v2` stream proxying.
#![allow(dead_code)]

mod call;
mod streams;
mod terminal;

use crate::{
    agent::{devices::clean_alias, embedded::EmbeddedAgent, projects::host::HostTree},
    tls::{self, IdentityKey, pubkey_fingerprint_short, write_secret_file},
    wire::{
        self, ClientHello, ControlMsg, PairReq, PairResp, PairUri, ServerHello, WireRpcReq,
        WireRpcResp,
    },
};
use anyhow::{Context, Result, bail};
use clim_plugin_sdk::bridge::{
    BridgeClient, BridgeInput, BridgeSender, ErrorCode, FLAG_END_STREAM, REMOTE_CALL, RpcError,
    workspace::{RemoteFolder, RemoteHost, RemoteHostState, RemoteOs, RemoteProject},
};
use futures_util::AsyncWriteExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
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

// 面板操作同步等待配对结果，宿主最短只等 5 秒，超时就会判定整个插件无响应。
const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
const PAIR_TIMEOUT: Duration = Duration::from_secs(4);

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
    /// 最近一次握手得到的系统，离线时仍能显示对应图标。
    #[serde(default = "unknown_os")]
    pub os: RemoteOs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
}

fn unknown_os() -> RemoteOs {
    RemoteOs::Other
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
    arch: String,
    error: Option<String>,
    projects: Vec<RemoteProject>,
    folders: Vec<RemoteFolder>,
    /// 最近一次握手时对方声明的能力与对本机的限制。
    features: Vec<String>,
    denied_control: bool,
    rpc_tx: Option<mpsc::UnboundedSender<OutboundRpc>>,
    stream_tx: Option<mpsc::UnboundedSender<oneshot::Sender<Result<yamux::Stream>>>>,
    want_connected: bool,
    /// 当前有效的重连循环；取消后再连会换号，旧循环据此退出。
    run_id: u64,
}

impl HostRuntime {
    fn new(saved: SavedHost) -> Self {
        Self {
            saved,
            state: RemoteHostState::Offline,
            arch: String::new(),
            error: None,
            projects: Vec::new(),
            folders: Vec::new(),
            features: Vec::new(),
            denied_control: false,
            rpc_tx: None,
            stream_tx: None,
            want_connected: false,
            run_id: 0,
        }
    }

    fn to_dto(&self) -> RemoteHost {
        RemoteHost {
            host_id: self.saved.host_id.clone(),
            label: self.saved.display_name().to_owned(),
            endpoint_hint: self.saved.addr.clone(),
            state: self.state,
            os: self.saved.os,
            distro: self.saved.distro.clone(),
            arch: self.arch.clone(),
            fingerprint_short: self.saved.fingerprint_short.clone(),
            error: self.error.clone(),
            features: self.features.clone(),
            read_only: self.saved.read_only || self.denied_control,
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
            hosts.insert(id, HostRuntime::new(saved));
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

    fn project_tree(&self, host_id: &str) -> Value {
        match self.hosts.get(host_id) {
            Some(h) => json!({ "projects": h.projects, "folders": h.folders }),
            None => json!({ "projects": [], "folders": [] }),
        }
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
            && self.hosts.contains_key(host_id)
        {
            let mut data = self.project_tree(host_id);
            data["hostId"] = json!(host_id);
            let _ = bridge.emit_event("workspace.projects_changed", data);
        }
    }
}

/// 旧版被控端不发 `folders`。
fn folders_of(data: &Value) -> Vec<RemoteFolder> {
    serde_json::from_value(data["folders"].clone()).unwrap_or_default()
}

#[derive(Clone)]
pub struct ClientEngine {
    state: Arc<Mutex<ClientState>>,
    /// 同一插件里的被控端，本机项目树变化时由桥接转给它。
    shared: Arc<OnceLock<EmbeddedAgent>>,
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
        Ok(Self {
            state,
            shared: Arc::default(),
            rt,
        })
    }

    pub fn attach_agent(&self, agent: EmbeddedAgent) {
        let _ = self.shared.set(agent);
    }

    /// 宿主先问哪些项目已共享，再只发送这些项目，未共享的项目不会离开宿主。
    fn shared_projects(&self, params: &Value) -> Result<Value, RpcError> {
        let agent = self
            .shared
            .get()
            .ok_or_else(|| RpcError::new(ErrorCode::Unsupported, "no shared projects here"))?;
        if params["projectWrite"] == true {
            agent.state().host.set_supported();
        }
        if params.get("projects").is_some() {
            let asked = Vec::<u64>::deserialize(&params["askedFolders"]).unwrap_or_default();
            agent.follow_tree(&HostTree::parse(params)?, &asked)?;
        }
        Ok(json!({
            "projectIds": agent.bound_project_ids(),
            "folderIds": agent.bound_folder_ids(),
        }))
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
        let pairing = async move {
            let (cfg, observed) = tls::build_client_config(&identity, None, expected_fp)?;
            let tcp = tokio::time::timeout(DIAL_TIMEOUT, TcpStream::connect(&addr))
                .await
                .with_context(|| {
                    format!(
                        "{addr} 没有响应，请确认对方在线、已开启局域网远程，且防火墙放行该端口 / No response; check that the host is online, sharing is on and the port is allowed"
                    )
                })?
                .with_context(|| format!("failed to connect to {addr}"))?;
            tcp.set_nodelay(true)?;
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
                os: RemoteOs::Other,
                distro: None,
            })
        };
        let mut saved = self.rt.block_on(async move {
            tokio::time::timeout(PAIR_TIMEOUT, pairing).await.context(
                "端口已连通，但对方没有完成配对 / Port reachable, but the host did not finish pairing",
            )?
        })?;
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // 重新配对同一台主机时保留备注名和已知的系统。
            if let Some(old) = st.hosts.get(&saved.host_id) {
                saved.alias = old.saved.alias.clone();
                saved.os = old.saved.os;
                saved.distro = old.saved.distro.clone();
            }
            st.hosts
                .insert(saved.host_id.clone(), HostRuntime::new(saved.clone()));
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

    /// 转发到被控端并等待结果。请求在调用时就已排队，返回值只负责等待。
    pub(crate) fn request(
        &self,
        host_id: &str,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        let (reply_tx, reply_rx) = oneshot::channel();
        let queued = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hosts
            .get(host_id)
            .and_then(|h| h.rpc_tx.clone())
            .and_then(|tx| {
                tx.send(OutboundRpc {
                    method: method.to_owned(),
                    params,
                    reply: reply_tx,
                })
                .ok()
            });
        async move {
            let offline = |message: &str| RpcError::new(ErrorCode::HostOffline, message);
            queued.ok_or_else(|| offline("host is not connected"))?;
            match tokio::time::timeout(Duration::from_secs(15), reply_rx).await {
                Ok(Ok(res)) => res,
                Ok(Err(_)) => Err(offline("RPC channel closed")),
                Err(_) => Err(offline("RPC timeout")),
            }
        }
    }

    pub fn serve_bridge_loop(&self, mut client: BridgeClient) {
        let sender = client.sender();
        if let Some(agent) = self.shared.get() {
            agent.state().host.attach(sender.clone());
        }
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
                    REMOTE_CALL => self.handle_bridge_call(&sender, stream_id, params),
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
                Ok(st.project_tree(host_id))
            }
            "workspace.shared_projects" => self.shared_projects(&params),
            "workspace.project_write_result" => {
                if let Some(agent) = self.shared.get() {
                    agent.state().host.complete(params);
                }
                Ok(json!({}))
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
                // 在桥接循环之外等待，慢请求不会挡住其他主机。
                let host_id = params["hostId"].as_str().unwrap_or("").to_owned();
                let reply = self.request(&host_id, method, params);
                let sender = sender.clone();
                self.rt.spawn(async move {
                    let _ = match reply.await {
                        Ok(v) => sender.respond_ok(0, id, v),
                        Err(e) => sender.respond_err(0, id, e),
                    };
                });
                return;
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

    /// 这台主机是否被本机设成「仅观看」。
    fn view_only(&self, host_id: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hosts
            .get(host_id)
            .is_some_and(|h| h.saved.read_only)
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
    // 按键和回显都是小包，攒包发送会让终端明显卡顿。
    tcp.set_nodelay(true).map_err(|e| (None, e.to_string()))?;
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
            h.saved.os = parse_remote_os(&server_hello.os);
            h.saved.distro = server_hello.distro.as_deref().and_then(wire::clean_distro);
            h.arch = server_hello.arch;
            h.features = server_hello.features;
            h.denied_control = server_hello.read_only;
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
                h.folders = folders_of(&val);
                st.emit_projects(&hid_fetch);
            }
        }
    });

    let mut next_id = 1u64;
    let mut inbound = wire::FrameReader::default();
    let mut pending: HashMap<u64, oneshot::Sender<Result<Value, RpcError>>> = HashMap::new();
    let result = loop {
        tokio::select! {
            out = rpc_rx.recv() => {
                let Some(req) = out else { break Ok(()) };
                let id = next_id;
                next_id += 1;
                pending.insert(id, req.reply);
                let read_only = state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .hosts
                    .get(&saved.host_id)
                    .is_some_and(|h| h.saved.read_only);
                if wire::write_wire_json(
                    &mut ctrl,
                    &WireRpcReq { id, method: req.method, params: req.params, read_only },
                ).await.is_err() {
                    break Err((None, "control connection closed".into()));
                }
            }
            msg = inbound.json::<_, ControlMsg>(&mut ctrl) => {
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
                                h.folders = folders_of(&ev.data);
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
mod bridge_tests;
#[cfg(test)]
mod tests;
