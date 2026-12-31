//! Zero-dependency client for the `remote.bridge.v1` local concurrent IPC channel.
//!
//! Uses two unidirectional authenticated connections (`dir = 1` Host->Plugin,
//! `dir = 2` Plugin->Host) on the endpoint passed via `CLIM_REMOTE_BRIDGE` so
//! Windows synchronous Named Pipe handles never deadlock full-duplex threads.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

pub const ENV_ENDPOINT: &str = "CLIM_REMOTE_BRIDGE";
pub const ENV_TOKEN: &str = "CLIM_BRIDGE_TOKEN";

pub const HEADER_LEN: usize = 12;
pub const MAX_BRIDGE_FRAME: usize = 1024 * 1024;
pub const TERM_WINDOW: u32 = 256 * 1024;
pub const BULK_WINDOW: u32 = 512 * 1024;

/// 收到的 DATA 攒到这个量才补一次窗口。发送方的单帧必须小于「初始窗口 − 本值」，
/// 否则剩余额度不够发、又没攒到补窗线，这条流会永远停住。
const GRANT_BATCH: u32 = 64 * 1024;

/// 承载任意远程请求的流方法：参数与二进制正文都走 DATA，不受单帧 1 MiB 限制。
pub const REMOTE_CALL: &str = "remote.call";
/// `REMOTE_CALL` 单向（参数＋正文，或结果＋正文）的总字节上限，更大的内容由调用方分段。
pub const REMOTE_CALL_MAX: usize = 32 * 1024 * 1024;
/// `REMOTE_CALL` 每个 DATA 帧的字节数，须满足 `GRANT_BATCH` 的约束。
pub const REMOTE_CALL_CHUNK: usize = 256 * 1024;

pub const DIR_HOST_TO_PLUGIN: u8 = 1;
pub const DIR_PLUGIN_TO_HOST: u8 = 2;
pub const HELLO_REQ_LEN: usize = 33;

pub const FLAG_END_STREAM: u8 = 0x01;
pub const FLAG_ERROR: u8 = 0x02;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    Hello = 1,
    Req = 2,
    Resp = 3,
    Event = 4,
    Data = 5,
    Window = 6,
    Close = 7,
    Cancel = 8,
}

impl FrameKind {
    fn from_byte(b: u8) -> io::Result<Self> {
        match b {
            1 => Ok(Self::Hello),
            2 => Ok(Self::Req),
            3 => Ok(Self::Resp),
            4 => Ok(Self::Event),
            5 => Ok(Self::Data),
            6 => Ok(Self::Window),
            7 => Ok(Self::Close),
            8 => Ok(Self::Cancel),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid bridge frame kind: {b}"),
            )),
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    Unauthorized = -32001,
    HostOffline = -32002,
    AuthRevoked = -32003,
    SessionNotFound = -32004,
    ReadOnly = -32005,
    PathForbidden = -32006,
    LimitExceeded = -32007,
    PairLocked = -32008,
    PairExpired = -32009,
    ProtocolMismatch = -32010,
    CliNotRunning = -32011,
    Internal = -32012,
    /// 对方版本没有这项能力。
    Unsupported = -32013,
    NotFound = -32014,
    /// 对方的内容在本次读取之后已被改动。
    Conflict = -32015,
    AlreadyExists = -32016,
    Cancelled = -32017,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

impl RpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code as i32,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub stream_id: u32,
    pub kind: FrameKind,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn encode(&self, out: &mut (impl Write + ?Sized)) -> io::Result<()> {
        if self.payload.len() > MAX_BRIDGE_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bridge frame exceeds 1 MiB limit",
            ));
        }
        let mut header = [0u8; HEADER_LEN];
        header[0..4].copy_from_slice(&self.stream_id.to_be_bytes());
        header[4] = self.kind as u8;
        header[5] = self.flags;
        header[8..12].copy_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.write_all(&header)?;
        if !self.payload.is_empty() {
            out.write_all(&self.payload)?;
        }
        out.flush()
    }

    pub fn decode(reader: &mut (impl Read + ?Sized)) -> io::Result<Self> {
        let mut header = [0u8; HEADER_LEN];
        reader.read_exact(&mut header)?;
        let stream_id = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = FrameKind::from_byte(header[4])?;
        let flags = header[5];
        let reserved = u16::from_be_bytes([header[6], header[7]]);
        if reserved != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "non-zero reserved bytes in bridge header",
            ));
        }
        let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
        if len > MAX_BRIDGE_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "bridge frame payload exceeds 1 MiB limit",
            ));
        }
        let mut payload = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut payload)?;
        }
        Ok(Self {
            stream_id,
            kind,
            flags,
            payload,
        })
    }
}

/// Symmetric `remote.workspace.v1` DTOs.
pub mod workspace {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum RemoteOs {
        Linux,
        Macos,
        Windows,
        Other,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum RemoteHostState {
        Offline,
        Connecting,
        Online,
        AuthRevoked,
        Incompatible,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteHost {
        pub host_id: String,
        pub label: String,
        pub endpoint_hint: String,
        pub state: RemoteHostState,
        pub os: RemoteOs,
        /// Linux 发行版编号（os-release 的 `ID`，如 `ubuntu`）；其他系统或旧版对端为空。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub distro: Option<String>,
        pub arch: String,
        pub fingerprint_short: String,
        #[serde(default)]
        pub error: Option<String>,
        /// 对方在握手时声明的能力，旧版本为空。
        #[serde(default)]
        pub features: Vec<String>,
        /// 本机选了「仅观看」，或对方把本机设成了只读。
        #[serde(default)]
        pub read_only: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteTool {
        pub id: String,
        pub label: String,
        pub is_cli: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteSessionSummary {
        pub session_id: String,
        pub remote_project_id: String,
        pub tool: String,
        pub role: String,
        pub connected: bool,
        pub created_ms: i64,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteProject {
        pub host_id: String,
        pub remote_project_id: String,
        pub name: String,
        pub display_path: String,
        pub available_tools: Vec<RemoteTool>,
        pub active_sessions: Vec<RemoteSessionSummary>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub group: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub default_tool: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub color: Option<u32>,
        #[serde(default)]
        pub pinned: bool,
    }

    /// 对方项目树里的一个目录，`path` 是从顶层开始的逐级名称。
    /// 没有项目的目录只能靠它显示；旧版本不发，主控端按项目的 `group` 推出。
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteFolder {
        pub path: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub color: Option<u32>,
    }
}

/// Symmetric `terminal.provider.v2` DTOs.
pub mod terminal_v2 {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", tag = "kind")]
    pub enum TerminalOpenMode {
        #[serde(rename_all = "camelCase")]
        Spawn {
            tool: String,
            #[serde(default)]
            resume_native_id: Option<String>,
        },
        #[serde(rename_all = "camelCase")]
        Attach {
            session_id: String,
            #[serde(default)]
            last_acked_seq: u64,
        },
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct TerminalOpenReq {
        pub host_id: String,
        pub remote_project_id: String,
        pub mode: TerminalOpenMode,
        pub cols: u16,
        pub rows: u16,
        #[serde(default)]
        pub read_only: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct TerminalOpenResp {
        pub session_id: String,
        pub start_seq: u64,
        pub truncated: bool,
        pub writable: bool,
        pub conn_state: String,
        pub tool: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct TerminalStateUpdate {
        pub conn_state: String,
        pub role: String,
        #[serde(default)]
        pub truncated: bool,
        #[serde(default)]
        pub reason: Option<String>,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteProcessState {
        pub state: String,
        #[serde(default)]
        pub other_tool: Option<String>,
    }
}

/// Symmetric `remote.telemetry.v1` DTOs.
pub mod telemetry {
    use serde::{Deserialize, Serialize};

    pub const LOG_FLAG_RESET: u8 = 0x01;
    pub const LOG_FLAG_TRUNCATED: u8 = 0x02;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LogSubscribeReq {
        pub host_id: String,
        pub session_id: String,
        pub tool: String,
        #[serde(default)]
        pub native_hint: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LogSubscribeResp {
        pub accepted: bool,
        #[serde(default)]
        pub active_file_id: Option<u64>,
        #[serde(default)]
        pub native_parent: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RemoteHookSignal {
        pub host_id: String,
        pub session_id: String,
        pub tool: String,
        pub kind: String,
        pub parent: String,
        pub switched: bool,
        pub sent_ms: u64,
    }
}

pub enum BridgeInput {
    Request {
        id: u64,
        method: String,
        params: Value,
    },
    StreamOpen {
        stream_id: u32,
        method: String,
        params: Value,
    },
    StreamData {
        stream_id: u32,
        flags: u8,
        payload: Vec<u8>,
    },
    StreamWindow {
        stream_id: u32,
        delta: u32,
    },
    StreamClose {
        stream_id: u32,
        code: Option<i32>,
    },
    Cancel {
        id: u64,
    },
    Closed,
}

#[derive(Default)]
struct Outbox {
    control: VecDeque<Frame>,
    streams: HashMap<u32, VecDeque<Frame>>,
    rr: VecDeque<u32>,
    credits: HashMap<u32, u32>,
    closed: bool,
}

impl Outbox {
    fn pop_next(&mut self) -> Option<Frame> {
        if let Some(frame) = self.control.pop_front() {
            return Some(frame);
        }
        let n = self.rr.len();
        for _ in 0..n {
            let id = self.rr.pop_front()?;
            let Some(q) = self.streams.get_mut(&id) else {
                continue;
            };
            let Some(front) = q.front() else {
                self.streams.remove(&id);
                continue;
            };
            if front.kind == FrameKind::Data {
                let credit = *self.credits.get(&id).unwrap_or(&TERM_WINDOW);
                if credit < front.payload.len() as u32 {
                    self.rr.push_back(id);
                    continue;
                }
                let frame = q.pop_front()?;
                if let Some(c) = self.credits.get_mut(&id) {
                    *c -= frame.payload.len() as u32;
                }
                if !q.is_empty() {
                    self.rr.push_back(id);
                } else {
                    self.streams.remove(&id);
                }
                return Some(frame);
            }
            let frame = q.pop_front()?;
            if !q.is_empty() {
                self.rr.push_back(id);
            } else {
                self.streams.remove(&id);
            }
            if frame.kind == FrameKind::Close {
                self.credits.remove(&id);
            }
            return Some(frame);
        }
        None
    }

    /// 对端已关闭这条流：没发出去的内容不会再有额度，留着只会占内存。
    fn forget(&mut self, id: u32) {
        self.streams.remove(&id);
        self.credits.remove(&id);
    }
}

struct Shared {
    outbox: Mutex<Outbox>,
    ready: Condvar,
    closed: AtomicBool,
}

#[derive(Clone)]
pub struct BridgeSender(Arc<Shared>);

impl BridgeSender {
    fn send_control(&self, frame: Frame) -> io::Result<()> {
        let mut out = self.0.outbox.lock().unwrap_or_else(|e| e.into_inner());
        if out.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "bridge closed"));
        }
        out.control.push_back(frame);
        self.0.ready.notify_one();
        Ok(())
    }

    fn send_stream(&self, frame: Frame) -> io::Result<()> {
        let mut out = self.0.outbox.lock().unwrap_or_else(|e| e.into_inner());
        if out.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "bridge closed"));
        }
        let id = frame.stream_id;
        let q = out.streams.entry(id).or_default();
        let was_empty = q.is_empty();
        q.push_back(frame);
        if was_empty {
            out.rr.push_back(id);
        }
        self.0.ready.notify_one();
        Ok(())
    }

    pub fn respond_ok(&self, stream_id: u32, id: u64, result: Value) -> io::Result<()> {
        let payload =
            serde_json::to_vec(&json!({ "id": id, "result": result })).map_err(io::Error::other)?;
        let frame = Frame {
            stream_id,
            kind: FrameKind::Resp,
            flags: 0,
            payload,
        };
        if stream_id == 0 {
            self.send_control(frame)
        } else {
            self.send_stream(frame)
        }
    }

    pub fn respond_err(&self, stream_id: u32, id: u64, error: RpcError) -> io::Result<()> {
        let payload =
            serde_json::to_vec(&json!({ "id": id, "error": error })).map_err(io::Error::other)?;
        let flags = if stream_id > 0 {
            FLAG_ERROR | FLAG_END_STREAM
        } else {
            FLAG_ERROR
        };
        let frame = Frame {
            stream_id,
            kind: FrameKind::Resp,
            flags,
            payload,
        };
        if stream_id == 0 {
            self.send_control(frame)
        } else {
            self.send_stream(frame)
        }
    }

    pub fn emit_event(&self, event: &str, data: Value) -> io::Result<()> {
        let payload = serde_json::to_vec(&json!({ "event": event, "data": data }))
            .map_err(io::Error::other)?;
        self.send_control(Frame {
            stream_id: 0,
            kind: FrameKind::Event,
            flags: 0,
            payload,
        })
    }

    pub fn send_data(&self, stream_id: u32, payload: Vec<u8>, flags: u8) -> io::Result<()> {
        self.send_stream(Frame {
            stream_id,
            kind: FrameKind::Data,
            flags,
            payload,
        })
    }

    pub fn grant_window(&self, stream_id: u32, delta: u32) -> io::Result<()> {
        self.send_stream(Frame {
            stream_id,
            kind: FrameKind::Window,
            flags: 0,
            payload: delta.to_be_bytes().to_vec(),
        })
    }

    pub fn close_stream(&self, stream_id: u32, code: Option<i32>) -> io::Result<()> {
        let payload = code.map(|c| c.to_be_bytes().to_vec()).unwrap_or_default();
        self.send_stream(Frame {
            stream_id,
            kind: FrameKind::Close,
            flags: 0,
            payload,
        })
    }

    pub fn add_send_credit(&self, stream_id: u32, delta: u32) {
        let mut out = self.0.outbox.lock().unwrap_or_else(|e| e.into_inner());
        // 没有登记过额度的流按不限量发送；已关闭的流不再重新登记。
        if let Some(credit) = out.credits.get_mut(&stream_id) {
            *credit = credit.saturating_add(delta);
        }
        self.0.ready.notify_one();
    }

    pub fn set_initial_credit(&self, stream_id: u32, credit: u32) {
        let mut out = self.0.outbox.lock().unwrap_or_else(|e| e.into_inner());
        out.credits.insert(stream_id, credit);
        self.0.ready.notify_one();
    }

    pub fn close(&self) {
        if self.0.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut out = self.0.outbox.lock().unwrap_or_else(|e| e.into_inner());
        out.closed = true;
        out.control.clear();
        out.streams.clear();
        out.rr.clear();
        self.0.ready.notify_all();
    }
}

pub struct BridgeClient {
    reader: Box<dyn Read + Send>,
    sender: BridgeSender,
    /// 每条流已收下、还没补给对方的字节数。
    unacked: HashMap<u32, u32>,
}

fn decode_hex_32(hex: &str) -> io::Result<[u8; 32]> {
    if hex.len() != 64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "CLIM_BRIDGE_TOKEN must be 64 hex chars",
        ));
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid hex token character")
        })?;
    }
    Ok(out)
}

fn connect_endpoint(endpoint: &str) -> io::Result<Box<dyn ReadWrite>> {
    #[cfg(windows)]
    {
        Ok(Box::new(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(endpoint)?,
        ))
    }
    #[cfg(unix)]
    {
        Ok(Box::new(std::os::unix::net::UnixStream::connect(endpoint)?))
    }
}

trait ReadWrite: Read + Write + Send {}
impl<T: Read + Write + Send> ReadWrite for T {}

fn hello(conn: &mut dyn ReadWrite, token: &[u8; 32], dir: u8) -> io::Result<()> {
    let mut payload = Vec::with_capacity(HELLO_REQ_LEN);
    payload.extend_from_slice(token);
    payload.push(dir);
    Frame {
        stream_id: 0,
        kind: FrameKind::Hello,
        flags: 0,
        payload,
    }
    .encode(conn)?;
    let ack = Frame::decode(conn)?;
    if ack.stream_id != 0 || ack.kind != FrameKind::Hello || !ack.payload.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "bridge HELLO rejected by host",
        ));
    }
    Ok(())
}

impl BridgeClient {
    pub fn connect_from_env() -> io::Result<Option<Self>> {
        let Some(endpoint) = std::env::var(ENV_ENDPOINT).ok().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let token_hex = std::env::var(ENV_TOKEN)
            .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "missing bridge token"))?;
        Self::connect(&endpoint, &token_hex).map(Some)
    }

    pub fn connect(endpoint: &str, token_hex: &str) -> io::Result<Self> {
        let token = decode_hex_32(token_hex)?;
        let mut from_host = connect_endpoint(endpoint)?;
        hello(&mut *from_host, &token, DIR_HOST_TO_PLUGIN)?;
        let mut to_host = connect_endpoint(endpoint)?;
        hello(&mut *to_host, &token, DIR_PLUGIN_TO_HOST)?;
        Self::over(from_host, to_host)
    }

    /// 在两条已完成握手的单向连接上收发；测试用它在进程内对接。
    pub fn over(
        from_host: impl Read + Send + 'static,
        mut to_host: impl Write + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            outbox: Mutex::new(Outbox::default()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        });
        let writer_shared = shared.clone();
        thread::Builder::new()
            .name("sdk-bridge-writer".into())
            .spawn(move || {
                loop {
                    let frame = {
                        let mut out = writer_shared
                            .outbox
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        loop {
                            if out.closed {
                                return;
                            }
                            if let Some(frame) = out.pop_next() {
                                break frame;
                            }
                            let (next, _) = writer_shared
                                .ready
                                .wait_timeout(out, Duration::from_millis(200))
                                .unwrap_or_else(|e| e.into_inner());
                            out = next;
                        }
                    };
                    if frame.encode(&mut to_host).is_err() {
                        writer_shared.closed.store(true, Ordering::Release);
                        return;
                    }
                }
            })?;
        Ok(Self {
            reader: Box::new(from_host),
            sender: BridgeSender(shared),
            unacked: HashMap::new(),
        })
    }

    pub fn sender(&self) -> BridgeSender {
        self.sender.clone()
    }

    /// 宿主按额度发送 DATA，不补窗的话累计发满初始窗口后这条流就停住了。
    fn grant_received(&mut self, stream_id: u32, bytes: usize, end: bool) {
        if end {
            self.unacked.remove(&stream_id);
            return;
        }
        let pending = self.unacked.entry(stream_id).or_default();
        *pending = pending.saturating_add(bytes as u32);
        if *pending >= GRANT_BATCH {
            let delta = std::mem::take(pending);
            let _ = self.sender.grant_window(stream_id, delta);
        }
    }

    pub fn next_input(&mut self) -> io::Result<BridgeInput> {
        let frame = match Frame::decode(&mut self.reader) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                self.sender.close();
                return Ok(BridgeInput::Closed);
            }
            Err(e) => {
                self.sender.close();
                return Err(e);
            }
        };
        if frame.stream_id == 0 {
            return match frame.kind {
                FrameKind::Req => {
                    let v: Value = serde_json::from_slice(&frame.payload)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    let id = v["id"].as_u64().ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "missing req id")
                    })?;
                    let method = v["method"]
                        .as_str()
                        .ok_or_else(|| {
                            io::Error::new(io::ErrorKind::InvalidData, "missing req method")
                        })?
                        .to_owned();
                    Ok(BridgeInput::Request {
                        id,
                        method,
                        params: v["params"].clone(),
                    })
                }
                FrameKind::Cancel => {
                    let v: Value = serde_json::from_slice(&frame.payload)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    let id = v["id"].as_u64().unwrap_or(0);
                    Ok(BridgeInput::Cancel { id })
                }
                FrameKind::Close => {
                    self.sender.close();
                    Ok(BridgeInput::Closed)
                }
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected control frame from host",
                )),
            };
        }
        match frame.kind {
            FrameKind::Req => {
                let v: Value = serde_json::from_slice(&frame.payload)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                let method = v["method"]
                    .as_str()
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "missing stream req method")
                    })?
                    .to_owned();
                Ok(BridgeInput::StreamOpen {
                    stream_id: frame.stream_id,
                    method,
                    params: v["params"].clone(),
                })
            }
            FrameKind::Data => {
                self.grant_received(
                    frame.stream_id,
                    frame.payload.len(),
                    frame.flags & FLAG_END_STREAM != 0,
                );
                Ok(BridgeInput::StreamData {
                    stream_id: frame.stream_id,
                    flags: frame.flags,
                    payload: frame.payload,
                })
            }
            FrameKind::Window => {
                if frame.payload.len() != 4 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid WINDOW payload length",
                    ));
                }
                let delta = u32::from_be_bytes(frame.payload.try_into().unwrap());
                self.sender.add_send_credit(frame.stream_id, delta);
                Ok(BridgeInput::StreamWindow {
                    stream_id: frame.stream_id,
                    delta,
                })
            }
            FrameKind::Close => {
                self.unacked.remove(&frame.stream_id);
                self.sender
                    .0
                    .outbox
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .forget(frame.stream_id);
                let code = (frame.payload.len() == 4)
                    .then(|| i32::from_be_bytes(frame.payload.try_into().unwrap()));
                Ok(BridgeInput::StreamClose {
                    stream_id: frame.stream_id,
                    code,
                })
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected stream frame from host",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip_and_limits() -> io::Result<()> {
        let f = Frame {
            stream_id: 9,
            kind: FrameKind::Data,
            flags: FLAG_END_STREAM,
            payload: b"abc".to_vec(),
        };
        let mut wire = Vec::new();
        f.encode(&mut wire)?;
        assert_eq!(wire.len(), HEADER_LEN + 3);
        assert_eq!(Frame::decode(&mut wire.as_slice())?, f);

        wire[6] = 1;
        assert!(Frame::decode(&mut wire.as_slice()).is_err());

        let oversized = Frame {
            stream_id: 1,
            kind: FrameKind::Data,
            flags: 0,
            payload: vec![0; MAX_BRIDGE_FRAME + 1],
        };
        assert!(oversized.encode(&mut Vec::new()).is_err());
        Ok(())
    }

    #[test]
    fn dto_serialization_matches_design_spec() {
        let open = terminal_v2::TerminalOpenReq {
            host_id: "host-a".into(),
            remote_project_id: "proj-1".into(),
            mode: terminal_v2::TerminalOpenMode::Attach {
                session_id: "s1".into(),
                last_acked_seq: 42,
            },
            cols: 120,
            rows: 36,
            read_only: false,
        };
        let val = serde_json::to_value(&open).unwrap();
        assert_eq!(val["hostId"], "host-a");
        assert_eq!(val["remoteProjectId"], "proj-1");
        assert_eq!(val["mode"]["kind"], "attach");
        assert_eq!(val["mode"]["lastAckedSeq"], 42);

        assert_eq!(ErrorCode::ProtocolMismatch as i32, -32010);
        assert_eq!(ErrorCode::CliNotRunning as i32, -32011);
    }

    #[test]
    fn outbox_prioritizes_control_and_round_robins_streams() {
        let mut out = Outbox::default();
        out.credits.insert(1, TERM_WINDOW);
        out.credits.insert(3, TERM_WINDOW);
        out.streams.entry(1).or_default().push_back(Frame {
            stream_id: 1,
            kind: FrameKind::Data,
            flags: 0,
            payload: b"a1".to_vec(),
        });
        out.rr.push_back(1);
        out.streams.entry(1).or_default().push_back(Frame {
            stream_id: 1,
            kind: FrameKind::Data,
            flags: 0,
            payload: b"a2".to_vec(),
        });
        out.streams.entry(3).or_default().push_back(Frame {
            stream_id: 3,
            kind: FrameKind::Data,
            flags: 0,
            payload: b"b1".to_vec(),
        });
        out.rr.push_back(3);
        out.control.push_back(Frame {
            stream_id: 0,
            kind: FrameKind::Resp,
            flags: 0,
            payload: b"{}".to_vec(),
        });
        assert_eq!(out.pop_next().unwrap().stream_id, 0);
        assert_eq!(out.pop_next().unwrap().stream_id, 1);
        assert_eq!(out.pop_next().unwrap().stream_id, 3);
        assert_eq!(out.pop_next().unwrap().stream_id, 1);
        assert!(out.pop_next().is_none());
    }

    fn client_reading(frames: &[Frame]) -> (BridgeClient, Arc<Shared>) {
        let mut wire = Vec::new();
        for f in frames {
            f.encode(&mut wire).unwrap();
        }
        let shared = Arc::new(Shared {
            outbox: Mutex::new(Outbox::default()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        });
        let client = BridgeClient {
            reader: Box::new(io::Cursor::new(wire)),
            sender: BridgeSender(shared.clone()),
            unacked: HashMap::new(),
        };
        (client, shared)
    }

    fn data(stream_id: u32, len: usize, flags: u8) -> Frame {
        Frame {
            stream_id,
            kind: FrameKind::Data,
            flags,
            payload: vec![0; len],
        }
    }

    /// 上传超过初始窗口、或终端累计输入超过窗口时，都靠这里补窗才能继续。
    #[test]
    fn received_data_is_credited_back_to_the_host() {
        let total = 3 * BULK_WINDOW as usize;
        let mut frames: Vec<Frame> = (0..total / REMOTE_CALL_CHUNK)
            .map(|_| data(5, REMOTE_CALL_CHUNK, 0))
            .collect();
        frames.extend((0..9000).map(|_| data(7, 9, 0)));
        let (mut client, shared) = client_reading(&frames);
        for _ in &frames {
            assert!(matches!(
                client.next_input().unwrap(),
                BridgeInput::StreamData { .. }
            ));
        }
        let mut granted: HashMap<u32, u32> = HashMap::new();
        let mut out = shared.outbox.lock().unwrap();
        while let Some(f) = out.pop_next() {
            assert_eq!(f.kind, FrameKind::Window);
            *granted.entry(f.stream_id).or_default() +=
                u32::from_be_bytes(f.payload.try_into().unwrap());
        }
        assert_eq!(granted[&5] as usize, total);
        assert!(granted[&7] >= GRANT_BATCH && granted[&7] <= 81_000);
    }

    #[test]
    fn a_call_chunk_always_fits_the_remaining_window() {
        assert!(REMOTE_CALL_CHUNK as u32 <= BULK_WINDOW - GRANT_BATCH);
    }

    #[test]
    fn closing_a_stream_drops_queued_data_and_credit() {
        let close = Frame {
            stream_id: 5,
            kind: FrameKind::Close,
            flags: 0,
            payload: Vec::new(),
        };
        let (mut client, shared) = client_reading(&[close]);
        let sender = client.sender();
        sender.set_initial_credit(5, 10);
        sender.send_data(5, vec![0; 100], 0).unwrap();
        assert!(shared.outbox.lock().unwrap().pop_next().is_none());
        assert!(matches!(
            client.next_input().unwrap(),
            BridgeInput::StreamClose { stream_id: 5, .. }
        ));
        let out = shared.outbox.lock().unwrap();
        assert!(out.streams.is_empty() && out.credits.is_empty());
    }
}
