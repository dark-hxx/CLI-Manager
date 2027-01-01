//! Local concurrent duplex IPC channel for `remote.bridge.v1`.
//!
//! Uses two unidirectional authenticated connections on the same local endpoint
//! (`dir = 1` Host->Plugin, `dir = 2` Plugin->Host) so synchronous Windows Named
//! Pipe handles never deadlock concurrent reader and writer threads, and
//! `plugin-sdk` stays dependency-free.
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) const ENV_ENDPOINT: &str = "CLIM_REMOTE_BRIDGE";
pub(crate) const ENV_TOKEN: &str = "CLIM_BRIDGE_TOKEN";

pub(crate) const HEADER_LEN: usize = 12;
pub(crate) const MAX_BRIDGE_FRAME: usize = 1024 * 1024;
pub(crate) const TERM_WINDOW: u32 = 256 * 1024;
pub(crate) const BULK_WINDOW: u32 = 512 * 1024;
/// 带二进制正文的远程调用，每次独占一条流。
pub(crate) const REMOTE_CALL: &str = "remote.call";
/// 单向的参数（或结果）加正文总量上限。
pub(crate) const REMOTE_CALL_MAX: usize = 32 * 1024 * 1024;
/// 每帧正文上限；须小于窗口减去插件的补窗批量，否则剩余额度可能不够发下一帧。
pub(crate) const REMOTE_CALL_CHUNK: usize = 256 * 1024;
const EVENT_QUEUE_CAP: usize = 256;

pub(crate) const DIR_HOST_TO_PLUGIN: u8 = 1;
pub(crate) const DIR_PLUGIN_TO_HOST: u8 = 2;
pub(crate) const HELLO_REQ_LEN: usize = 33; // token[32] || dir[1]

pub(crate) const FLAG_END_STREAM: u8 = 0x01;
pub(crate) const FLAG_ERROR: u8 = 0x02;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameKind {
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
#[allow(dead_code)]
pub(crate) enum ErrorCode {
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
    /// 对方不认识这个请求，通常是版本较旧。
    Unsupported = -32013,
    NotFound = -32014,
    /// 内容已被别处改动，未写入。
    Conflict = -32015,
    AlreadyExists = -32016,
    Cancelled = -32017,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RpcError {
    pub code: i32,
    pub message: String,
}

impl RpcError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code as i32,
            message: message.into(),
        }
    }

    pub(crate) fn is(&self, code: ErrorCode) -> bool {
        self.code == code as i32
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub stream_id: u32,
    pub kind: FrameKind,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub(crate) fn encode(&self, out: &mut (impl Write + ?Sized)) -> io::Result<()> {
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
        // header[6..8] reserved = 0
        header[8..12].copy_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.write_all(&header)?;
        if !self.payload.is_empty() {
            out.write_all(&self.payload)?;
        }
        out.flush()
    }

    pub(crate) fn decode(reader: &mut (impl Read + ?Sized)) -> io::Result<Self> {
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

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct BridgeEvent {
    pub event: String,
    pub data: Value,
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum StreamItem {
    Data { flags: u8, payload: Vec<u8> },
    Closed(Option<i32>),
}

#[derive(Deserialize)]
struct RespEnvelope {
    id: u64,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

#[derive(Deserialize)]
struct EventEnvelope {
    event: String,
    #[serde(default)]
    data: Value,
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_token() -> ([u8; 32], String) {
    let mut token = [0u8; 32];
    token[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    token[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    let mut hex = String::with_capacity(64);
    for b in token {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    (token, hex)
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
    fn push_control(&mut self, frame: Frame) -> bool {
        if self.closed {
            return false;
        }
        self.control.push_back(frame);
        true
    }

    fn push_stream(&mut self, frame: Frame) -> bool {
        if self.closed {
            return false;
        }
        let id = frame.stream_id;
        let queue = self.streams.entry(id).or_default();
        let was_empty = queue.is_empty();
        queue.push_back(frame);
        if was_empty {
            self.rr.push_back(id);
        }
        true
    }

    fn add_credit(&mut self, stream_id: u32, delta: u32) {
        // 流关闭后还可能收到补窗，不能因此重新登记。
        if let Some(credit) = self.credits.get_mut(&stream_id) {
            *credit = credit.saturating_add(delta);
        }
    }

    /// 流已结束：没发出去的内容不会再有额度，留着只会占内存。
    fn forget(&mut self, stream_id: u32) {
        self.streams.remove(&stream_id);
        self.credits.remove(&stream_id);
    }

    fn pop_next(&mut self) -> Option<Frame> {
        if let Some(frame) = self.control.pop_front() {
            return Some(frame);
        }
        let count = self.rr.len();
        for _ in 0..count {
            let id = self.rr.pop_front()?;
            let Some(queue) = self.streams.get_mut(&id) else {
                continue;
            };
            let Some(front) = queue.front() else {
                self.streams.remove(&id);
                continue;
            };
            if front.kind == FrameKind::Data {
                let credit = *self.credits.get(&id).unwrap_or(&TERM_WINDOW);
                if credit < front.payload.len() as u32 {
                    self.rr.push_back(id);
                    continue;
                }
                let frame = queue.pop_front()?;
                if let Some(c) = self.credits.get_mut(&id) {
                    *c -= frame.payload.len() as u32;
                }
                if !queue.is_empty() {
                    self.rr.push_back(id);
                } else {
                    self.streams.remove(&id);
                }
                return Some(frame);
            }
            // Non-DATA control frames on a stream (REQ/WINDOW/CLOSE/CANCEL) ignore data credit.
            let frame = queue.pop_front()?;
            if !queue.is_empty() {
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
}

struct StreamState {
    resp: Mutex<Option<Result<Value, RpcError>>>,
    resp_ready: Condvar,
    resp_done: AtomicBool,
    items: Mutex<VecDeque<StreamItem>>,
    items_ready: Condvar,
    closed: AtomicBool,
    initial_window: u32,
    pending_window: AtomicU32,
    last_window_sent: Mutex<Instant>,
}

impl StreamState {
    fn new(initial_window: u32) -> Self {
        Self {
            resp: Mutex::new(None),
            resp_ready: Condvar::new(),
            resp_done: AtomicBool::new(false),
            items: Mutex::new(VecDeque::new()),
            items_ready: Condvar::new(),
            closed: AtomicBool::new(false),
            initial_window,
            pending_window: AtomicU32::new(0),
            last_window_sent: Mutex::new(Instant::now()),
        }
    }

    fn deliver_resp(&self, res: Result<Value, RpcError>) {
        let mut guard = self.resp.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(res);
            self.resp_done.store(true, Ordering::Release);
            self.resp_ready.notify_all();
        }
    }

    fn deliver_item(&self, item: StreamItem) {
        if matches!(item, StreamItem::Closed(_)) {
            self.closed.store(true, Ordering::Release);
            self.resp_ready.notify_all();
        }
        let mut q = self.items.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(item);
        self.items_ready.notify_all();
    }

    fn fail_closed(&self) {
        self.deliver_resp(Err(RpcError {
            code: ErrorCode::HostOffline as i32,
            message: "Bridge closed".into(),
        }));
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.deliver_item(StreamItem::Closed(None));
        } else {
            self.items_ready.notify_all();
        }
    }
}

struct BridgeInner {
    closed: AtomicBool,
    next_req_id: AtomicU64,
    next_stream_id: AtomicU32,
    outbox: Mutex<Outbox>,
    outbox_ready: Condvar,
    pending_rpcs: Mutex<HashMap<u64, Sender<Result<Value, RpcError>>>>,
    streams: Mutex<HashMap<u32, Arc<StreamState>>>,
    events_tx: async_channel::Sender<BridgeEvent>,
    events_rx: async_channel::Receiver<BridgeEvent>,
}

impl BridgeInner {
    fn new() -> Arc<Self> {
        let (events_tx, events_rx) = async_channel::bounded(EVENT_QUEUE_CAP);
        Arc::new(Self {
            closed: AtomicBool::new(false),
            next_req_id: AtomicU64::new(1),
            next_stream_id: AtomicU32::new(1),
            outbox: Mutex::new(Outbox::default()),
            outbox_ready: Condvar::new(),
            pending_rpcs: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            events_tx,
            events_rx,
        })
    }

    fn forget_stream(&self, stream_id: u32) -> Option<Arc<StreamState>> {
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .forget(stream_id);
        self.streams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&stream_id)
    }

    fn enqueue_control(&self, frame: Frame) -> bool {
        let mut out = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        let ok = out.push_control(frame);
        if ok {
            self.outbox_ready.notify_one();
        }
        ok
    }

    fn enqueue_stream(&self, frame: Frame) -> bool {
        let mut out = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        let ok = out.push_stream(frame);
        if ok {
            self.outbox_ready.notify_one();
        }
        ok
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        {
            let mut out = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
            out.closed = true;
            out.control.clear();
            out.streams.clear();
            out.rr.clear();
            self.outbox_ready.notify_all();
        }
        let rpcs =
            std::mem::take(&mut *self.pending_rpcs.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, tx) in rpcs {
            let _ = tx.send(Err(RpcError {
                code: ErrorCode::HostOffline as i32,
                message: "Bridge closed".into(),
            }));
        }
        let streams = std::mem::take(&mut *self.streams.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, st) in streams {
            st.fail_closed();
        }
        self.events_tx.close();
    }

    fn handle_frame(&self, frame: Frame) -> io::Result<()> {
        if frame.stream_id == 0 {
            return self.handle_control(frame);
        }
        match frame.kind {
            FrameKind::Resp => {
                let env: RespEnvelope = serde_json::from_slice(&frame.payload)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                let res = match env.error {
                    Some(err) => Err(err),
                    None if frame.flags & FLAG_ERROR != 0 => Err(RpcError {
                        code: ErrorCode::Internal as i32,
                        message: "Stream request failed".into(),
                    }),
                    None => Ok(env.result.unwrap_or(Value::Null)),
                };
                let is_err = res.is_err();
                let st = self
                    .streams
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&frame.stream_id)
                    .cloned();
                if let Some(st) = st {
                    st.deliver_resp(res);
                    if is_err || frame.flags & FLAG_END_STREAM != 0 {
                        st.deliver_item(StreamItem::Closed(None));
                        self.forget_stream(frame.stream_id);
                    }
                }
            }
            FrameKind::Data => {
                let st = self
                    .streams
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&frame.stream_id)
                    .cloned();
                if let Some(st) = st {
                    if !st.resp_done.load(Ordering::Acquire) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "DATA received before RESP on dedicated stream",
                        ));
                    }
                    let end = frame.flags & FLAG_END_STREAM != 0;
                    st.deliver_item(StreamItem::Data {
                        flags: frame.flags,
                        payload: frame.payload,
                    });
                    if end {
                        st.deliver_item(StreamItem::Closed(None));
                    }
                }
            }
            FrameKind::Window => {
                if frame.payload.len() != 4 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "WINDOW payload must be 4 bytes",
                    ));
                }
                let delta = u32::from_be_bytes([
                    frame.payload[0],
                    frame.payload[1],
                    frame.payload[2],
                    frame.payload[3],
                ]);
                let mut out = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
                out.add_credit(frame.stream_id, delta);
                self.outbox_ready.notify_one();
            }
            FrameKind::Close => {
                let code = (frame.payload.len() == 4).then(|| {
                    i32::from_be_bytes([
                        frame.payload[0],
                        frame.payload[1],
                        frame.payload[2],
                        frame.payload[3],
                    ])
                });
                if let Some(st) = self.forget_stream(frame.stream_id) {
                    st.deliver_resp(Err(RpcError {
                        code: ErrorCode::HostOffline as i32,
                        message: "Stream closed before response".into(),
                    }));
                    st.deliver_item(StreamItem::Closed(code));
                }
            }
            FrameKind::Hello | FrameKind::Req | FrameKind::Event | FrameKind::Cancel => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected frame kind on dedicated stream",
                ));
            }
        }
        Ok(())
    }

    fn handle_control(&self, frame: Frame) -> io::Result<()> {
        match frame.kind {
            FrameKind::Resp => {
                let env: RespEnvelope = serde_json::from_slice(&frame.payload)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                let res = match env.error {
                    Some(err) => Err(err),
                    None if frame.flags & FLAG_ERROR != 0 => Err(RpcError {
                        code: ErrorCode::Internal as i32,
                        message: "RPC error".into(),
                    }),
                    None => Ok(env.result.unwrap_or(Value::Null)),
                };
                if let Some(tx) = self
                    .pending_rpcs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&env.id)
                {
                    let _ = tx.send(res);
                }
            }
            FrameKind::Event => {
                let env: EventEnvelope = serde_json::from_slice(&frame.payload)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                let _ = self.events_tx.try_send(BridgeEvent {
                    event: env.event,
                    data: env.data,
                });
            }
            FrameKind::Close => {
                self.close();
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected frame kind on control stream",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct StreamHandle {
    id: u32,
    inner: Arc<BridgeInner>,
    state: Arc<StreamState>,
}

impl StreamHandle {
    pub(crate) fn send_data(&self, payload: Vec<u8>, flags: u8) -> io::Result<()> {
        if payload.len() > MAX_BRIDGE_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bridge DATA frame exceeds 1 MiB limit",
            ));
        }
        let ok = self.inner.enqueue_stream(Frame {
            stream_id: self.id,
            kind: FrameKind::Data,
            flags,
            payload,
        });
        if ok {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "bridge closed"))
        }
    }

    pub(crate) fn recv(&self) -> io::Result<StreamItem> {
        let mut q = self.state.items.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(item) = q.pop_front() {
                drop(q);
                if let StreamItem::Data { ref payload, .. } = item {
                    self.grant_window(payload.len() as u32);
                }
                return Ok(item);
            }
            if self.state.closed.load(Ordering::Acquire)
                || self.inner.closed.load(Ordering::Acquire)
            {
                return Ok(StreamItem::Closed(None));
            }
            q = self
                .state
                .items_ready
                .wait(q)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    #[allow(dead_code)]
    pub(crate) fn recv_timeout(&self, timeout: Duration) -> io::Result<StreamItem> {
        let deadline = Instant::now() + timeout;
        let mut q = self.state.items.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(item) = q.pop_front() {
                drop(q);
                if let StreamItem::Data { ref payload, .. } = item {
                    self.grant_window(payload.len() as u32);
                }
                return Ok(item);
            }
            if self.state.closed.load(Ordering::Acquire)
                || self.inner.closed.load(Ordering::Acquire)
            {
                return Ok(StreamItem::Closed(None));
            }
            let Some(remain) = deadline.checked_duration_since(Instant::now()) else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "stream read timeout",
                ));
            };
            let (guard, _) = self
                .state
                .items_ready
                .wait_timeout(q, remain)
                .unwrap_or_else(|e| e.into_inner());
            q = guard;
        }
    }

    fn grant_window(&self, consumed: u32) {
        if consumed == 0 || self.inner.closed.load(Ordering::Acquire) {
            return;
        }
        let total = self
            .state
            .pending_window
            .fetch_add(consumed, Ordering::AcqRel)
            + consumed;
        let threshold = (self.state.initial_window / 4).max(1);
        let due = {
            let mut last = self
                .state
                .last_window_sent
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if total >= threshold || last.elapsed() >= Duration::from_millis(50) {
                *last = Instant::now();
                true
            } else {
                false
            }
        };
        if due {
            let delta = self.state.pending_window.swap(0, Ordering::AcqRel);
            if delta > 0 {
                let _ = self.inner.enqueue_stream(Frame {
                    stream_id: self.id,
                    kind: FrameKind::Window,
                    flags: 0,
                    payload: delta.to_be_bytes().to_vec(),
                });
            }
        }
    }

    /// 放弃这条流：没发出去的内容直接丢掉，让对方尽快停下。
    pub(crate) fn abort(&self) {
        if !self.state.closed.load(Ordering::Acquire) {
            self.inner.forget_stream(self.id);
        }
        self.close(None);
    }

    /// 正常关流，已排队的内容仍会先发完。
    pub(crate) fn close(&self, code: Option<i32>) {
        if !self.state.closed.swap(true, Ordering::AcqRel) {
            self.inner
                .streams
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.id);
            let payload = code.map(|c| c.to_be_bytes().to_vec()).unwrap_or_default();
            let _ = self.inner.enqueue_stream(Frame {
                stream_id: self.id,
                kind: FrameKind::Close,
                flags: 0,
                payload,
            });
            self.state.items_ready.notify_all();
        }
    }
}

#[derive(Clone)]
pub(crate) struct Bridge {
    inner: Arc<BridgeInner>,
}

impl Bridge {
    pub(crate) fn prepare(runtime_dir: &Path) -> Result<BridgeListener> {
        let (token, token_hex) = random_token();
        let listener = platform::create_listener(runtime_dir)?;
        Ok(BridgeListener {
            endpoint: listener.endpoint.clone(),
            token,
            token_hex,
            inner: Some(listener),
        })
    }

    /// 在进程内的两条单向连接上收发，不经过令牌握手。
    #[cfg(test)]
    pub(crate) fn over(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> Result<Self> {
        Self::start_io(Box::new(reader), Box::new(writer))
    }

    fn start_io(reader: Box<dyn Read + Send>, writer: Box<dyn Write + Send>) -> Result<Self> {
        let inner = BridgeInner::new();
        {
            let inner = inner.clone();
            let mut reader = reader;
            thread::Builder::new()
                .name("bridge-reader".into())
                .spawn(move || {
                    loop {
                        match Frame::decode(&mut reader) {
                            Ok(frame) => {
                                if inner.handle_frame(frame).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    inner.close();
                })?;
        }
        {
            let inner = inner.clone();
            let mut writer = writer;
            thread::Builder::new()
                .name("bridge-writer".into())
                .spawn(move || {
                    loop {
                        let frame = {
                            let mut out = inner.outbox.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if out.closed {
                                    return;
                                }
                                if let Some(frame) = out.pop_next() {
                                    break frame;
                                }
                                out = inner
                                    .outbox_ready
                                    .wait(out)
                                    .unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        if frame.encode(&mut writer).is_err() {
                            inner.close();
                            return;
                        }
                    }
                })?;
        }
        Ok(Self { inner })
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    pub(crate) fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        ensure!(!self.is_closed(), "Bridge closed");
        let id = self.inner.next_req_id.fetch_add(1, Ordering::Relaxed);
        let payload = serde_json::to_vec(&json!({ "id": id, "method": method, "params": params }))?;
        ensure!(
            payload.len() <= MAX_BRIDGE_FRAME,
            "Bridge RPC request exceeds 1 MiB"
        );
        let (tx, rx) = mpsc::channel();
        self.inner
            .pending_rpcs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        if !self.inner.enqueue_control(Frame {
            stream_id: 0,
            kind: FrameKind::Req,
            flags: 0,
            payload,
        }) {
            self.inner
                .pending_rpcs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            bail!("Bridge closed");
        }
        match rx.recv_timeout(timeout) {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(err)) => Err(err.into()),
            Err(RecvTimeoutError::Timeout) => {
                self.inner
                    .pending_rpcs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                let _ = self.inner.enqueue_control(Frame {
                    stream_id: 0,
                    kind: FrameKind::Cancel,
                    flags: 0,
                    payload: serde_json::to_vec(&json!({ "id": id }))?,
                });
                Err(anyhow!("Bridge RPC timeout: {method}"))
            }
            Err(RecvTimeoutError::Disconnected) => Err(anyhow!("Bridge closed")),
        }
    }

    pub(crate) fn open_stream(
        &self,
        method: &str,
        params: Value,
        recv_window: u32,
        timeout: Duration,
    ) -> Result<(StreamHandle, Value)> {
        ensure!(!self.is_closed(), "Bridge closed");
        let stream_id = self.inner.next_stream_id.fetch_add(2, Ordering::Relaxed);
        let state = Arc::new(StreamState::new(recv_window));
        self.inner
            .streams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(stream_id, state.clone());
        {
            let mut out = self.inner.outbox.lock().unwrap_or_else(|e| e.into_inner());
            out.credits.insert(stream_id, recv_window);
        }
        let payload = serde_json::to_vec(&json!({ "id": 0, "method": method, "params": params }))?;
        if payload.len() > MAX_BRIDGE_FRAME
            || !self.inner.enqueue_stream(Frame {
                stream_id,
                kind: FrameKind::Req,
                flags: 0,
                payload,
            })
        {
            self.inner.forget_stream(stream_id);
            bail!("Failed to open bridge stream");
        }
        let deadline = Instant::now() + timeout;
        let resp = {
            let mut guard = state.resp.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(res) = guard.take() {
                    break res;
                }
                if state.closed.load(Ordering::Acquire) || self.is_closed() {
                    break Err(RpcError {
                        code: ErrorCode::HostOffline as i32,
                        message: "Stream closed before response".into(),
                    });
                }
                let Some(remain) = deadline.checked_duration_since(Instant::now()) else {
                    let handle = StreamHandle {
                        id: stream_id,
                        inner: self.inner.clone(),
                        state: state.clone(),
                    };
                    handle.close(None);
                    bail!("Bridge stream open timeout: {method}");
                };
                let (next, _) = state
                    .resp_ready
                    .wait_timeout(guard, remain)
                    .unwrap_or_else(|e| e.into_inner());
                guard = next;
            }
        };
        match resp {
            Ok(value) => Ok((
                StreamHandle {
                    id: stream_id,
                    inner: self.inner.clone(),
                    state,
                },
                value,
            )),
            Err(err) => {
                self.inner.forget_stream(stream_id);
                Err(err.into())
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn subscribe_events(&self) -> async_channel::Receiver<BridgeEvent> {
        self.inner.events_rx.clone()
    }

    pub(crate) fn close(&self) {
        self.inner.close();
    }
}

pub(crate) struct BridgeListener {
    endpoint: String,
    token: [u8; 32],
    token_hex: String,
    inner: Option<platform::Listener>,
}

impl BridgeListener {
    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub(crate) fn token_hex(&self) -> &str {
        &self.token_hex
    }

    pub(crate) fn accept(mut self, timeout: Duration) -> Result<Bridge> {
        let listener = self
            .inner
            .take()
            .context("Bridge listener already consumed")?;
        let token = self.token;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = cancel.clone();
        let endpoint = listener.endpoint.clone();
        thread::Builder::new()
            .name("bridge-accept".into())
            .spawn(move || {
                let res = accept_pair(listener, &token, &cancel_bg);
                let _ = tx.send(res);
            })?;
        match rx.recv_timeout(timeout) {
            Ok(Ok((reader, writer))) => Bridge::start_io(reader, writer),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                cancel.store(true, Ordering::Release);
                // Wake any blocked synchronous accept without leaving a stray server handle.
                let _ = platform::poke_endpoint(&endpoint);
                Err(anyhow!("Bridge handshake timed out"))
            }
        }
    }
}

fn accept_pair(
    mut listener: platform::Listener,
    expected_token: &[u8; 32],
    cancel: &AtomicBool,
) -> Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
    let mut host_to_plugin: Option<Box<dyn Write + Send>> = None;
    let mut plugin_to_host: Option<Box<dyn Read + Send>> = None;
    while host_to_plugin.is_none() || plugin_to_host.is_none() {
        ensure!(!cancel.load(Ordering::Acquire), "Bridge accept cancelled");
        let (mut reader, mut writer) = listener.accept_one()?;
        ensure!(!cancel.load(Ordering::Acquire), "Bridge accept cancelled");
        let frame = Frame::decode(&mut reader).context("Missing bridge HELLO frame")?;
        ensure!(
            frame.stream_id == 0
                && frame.kind == FrameKind::Hello
                && frame.payload.len() == HELLO_REQ_LEN,
            "Invalid bridge HELLO frame"
        );
        ensure!(
            ct_eq(&frame.payload[..32], expected_token),
            "Invalid bridge HELLO token"
        );
        let dir = frame.payload[32];
        match dir {
            DIR_HOST_TO_PLUGIN if host_to_plugin.is_none() => {
                Frame {
                    stream_id: 0,
                    kind: FrameKind::Hello,
                    flags: 0,
                    payload: Vec::new(),
                }
                .encode(&mut writer)?;
                host_to_plugin = Some(writer);
            }
            DIR_PLUGIN_TO_HOST if plugin_to_host.is_none() => {
                Frame {
                    stream_id: 0,
                    kind: FrameKind::Hello,
                    flags: 0,
                    payload: Vec::new(),
                }
                .encode(&mut writer)?;
                plugin_to_host = Some(reader);
            }
            _ => bail!("Invalid or duplicate bridge direction: {dir}"),
        }
    }
    // Listener drops immediately here so no 3rd connection can ever attach.
    drop(listener);
    Ok((
        plugin_to_host.context("missing plugin->host stream")?,
        host_to_plugin.context("missing host->plugin stream")?,
    ))
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::File,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{PIPE_ACCESS_DUPLEX, ReadFile, WriteFile},
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;

    fn wide_nul(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn wide_ptr_to_string(ptr: *const u16) -> String {
        let mut len = 0usize;
        // SAFETY: ptr is a NUL-terminated UTF-16 string allocated by Windows.
        unsafe {
            while *ptr.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
        }
    }

    fn current_user_sd() -> Result<OwnedSecurityDescriptor> {
        let mut token = ptr::null_mut();
        // SAFETY: querying current process token with TOKEN_QUERY.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: token handle was just returned successfully.
        let _token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        // SAFETY: probing required buffer size.
        unsafe {
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
        }
        ensure!(needed > 0, "GetTokenInformation returned empty size");
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: buf is properly aligned and sized to `needed`.
        if unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: buf begins with a valid TOKEN_USER structure.
        let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        let mut sid_str: *mut u16 = ptr::null_mut();
        // SAFETY: sid is valid for the lifetime of buf.
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_str) } == 0 || sid_str.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let sid_text = wide_ptr_to_string(sid_str);
        // SAFETY: sid_str was allocated by ConvertSidToStringSidW.
        unsafe { LocalFree(sid_str.cast()) };

        // Protected DACL granting full access only to the current user SID.
        let sddl = wide_nul(&format!("D:P(A;;GA;;;{sid_text})"));
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: sddl is NUL-terminated UTF-16 and SDDL_REVISION_1 is valid.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        } == 0
            || sd.is_null()
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(OwnedSecurityDescriptor(sd))
    }

    struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);
    impl Drop for OwnedSecurityDescriptor {
        fn drop(&mut self) {
            // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(self.0) };
        }
    }

    fn create_pipe_instance(name_w: &[u16], first: bool) -> Result<OwnedHandle> {
        let sd = current_user_sd()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let open_mode = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        let pipe_mode =
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // SAFETY: name_w is NUL-terminated and sa outlives the call.
        let handle = unsafe {
            CreateNamedPipeW(
                name_w.as_ptr(),
                open_mode,
                pipe_mode,
                2,
                64 * 1024,
                64 * 1024,
                5_000,
                &sa,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: handle is valid and uniquely owned.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    struct PipeHandle(Arc<OwnedHandle>);

    impl Read for PipeHandle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut read = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: buf is valid for `len` bytes and handle is open.
            let ok = unsafe {
                ReadFile(
                    self.0.as_raw_handle(),
                    buf.as_mut_ptr(),
                    len,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(read as usize)
        }
    }

    impl Write for PipeHandle {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut written = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: buf is valid for `len` bytes and handle is open.
            let ok = unsafe {
                WriteFile(
                    self.0.as_raw_handle(),
                    buf.as_ptr(),
                    len,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(written as usize)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub(super) struct Listener {
        pub endpoint: String,
        pipes: VecDeque<OwnedHandle>,
    }

    pub(super) fn create_listener(_runtime_dir: &Path) -> Result<Listener> {
        let rand = uuid::Uuid::new_v4().simple();
        let endpoint = format!(r"\\.\pipe\clim-bridge-{}-{rand}", std::process::id());
        let name_w = wide_nul(&endpoint);
        // Pre-create both instances up front so the 2nd connect never races pipe recreation,
        // and nMaxInstances = 2 ensures no 3rd client can ever attach.
        let p1 = create_pipe_instance(&name_w, true)?;
        let p2 = create_pipe_instance(&name_w, false)?;
        let mut pipes = VecDeque::with_capacity(2);
        pipes.push_back(p1);
        pipes.push_back(p2);
        Ok(Listener { endpoint, pipes })
    }

    impl Listener {
        pub(super) fn accept_one(
            &mut self,
        ) -> Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
            let pipe = self
                .pipes
                .pop_front()
                .context("Bridge listener exhausted")?;
            // SAFETY: pipe is a valid server-side named pipe handle.
            let ok = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), ptr::null_mut()) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_PIPE_CONNECTED {
                    return Err(io::Error::from_raw_os_error(err as i32).into());
                }
            }
            let shared = Arc::new(pipe);
            Ok((
                Box::new(PipeHandle(shared.clone())),
                Box::new(PipeHandle(shared)),
            ))
        }
    }

    pub(super) fn poke_endpoint(endpoint: &str) {
        let _ = File::options().read(true).write(true).open(endpoint);
        let _ = File::options().read(true).write(true).open(endpoint);
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        fs,
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
        path::PathBuf,
    };

    pub(super) struct Listener {
        pub endpoint: String,
        path: PathBuf,
        listener: UnixListener,
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    pub(super) fn create_listener(runtime_dir: &Path) -> Result<Listener> {
        let dir = runtime_dir.join(".bridge");
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let path = dir.join(format!(
            "{}-{}.sock",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let endpoint = path
            .to_str()
            .context("Non-UTF-8 bridge socket path")?
            .to_owned();
        Ok(Listener {
            endpoint,
            path,
            listener,
        })
    }

    impl Listener {
        pub(super) fn accept_one(
            &mut self,
        ) -> Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
            let (stream, _) = self.listener.accept()?;
            let reader = stream.try_clone()?;
            Ok((Box::new(reader), Box::new(stream)))
        }
    }

    pub(super) fn poke_endpoint(endpoint: &str) {
        let _ = UnixStream::connect(endpoint);
        let _ = UnixStream::connect(endpoint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_codec_enforces_header_and_size_limits() -> io::Result<()> {
        let f = Frame {
            stream_id: 7,
            kind: FrameKind::Data,
            flags: FLAG_END_STREAM,
            payload: b"hello".to_vec(),
        };
        let mut buf = Vec::new();
        f.encode(&mut buf)?;
        assert_eq!(buf.len(), HEADER_LEN + 5);
        assert_eq!(Frame::decode(&mut buf.as_slice())?, f);

        // Non-zero reserved bytes rejected.
        let mut bad_reserved = buf.clone();
        bad_reserved[6] = 1;
        assert!(Frame::decode(&mut bad_reserved.as_slice()).is_err());

        // Invalid kind rejected.
        let mut bad_kind = buf.clone();
        bad_kind[4] = 99;
        assert!(Frame::decode(&mut bad_kind.as_slice()).is_err());

        // Payload > 1 MiB rejected on both encode and decode.
        let huge = Frame {
            stream_id: 1,
            kind: FrameKind::Data,
            flags: 0,
            payload: vec![0u8; MAX_BRIDGE_FRAME + 1],
        };
        assert!(huge.encode(&mut Vec::new()).is_err());
        let mut bad_len = [0u8; HEADER_LEN];
        bad_len[4] = FrameKind::Data as u8;
        bad_len[8..12].copy_from_slice(&((MAX_BRIDGE_FRAME as u32) + 1).to_be_bytes());
        assert!(Frame::decode(&mut bad_len.as_slice()).is_err());
        Ok(())
    }

    fn connect_raw(endpoint: &str) -> io::Result<Box<dyn ReadWrite>> {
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

    fn send_hello(conn: &mut dyn ReadWrite, token_hex: &str, dir: u8) -> io::Result<Frame> {
        let mut token = [0u8; 32];
        for i in 0..32 {
            token[i] = u8::from_str_radix(&token_hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let mut payload = Vec::with_capacity(HELLO_REQ_LEN);
        payload.extend_from_slice(&token);
        payload.push(dir);
        Frame {
            stream_id: 0,
            kind: FrameKind::Hello,
            flags: 0,
            payload,
        }
        .encode(conn)?;
        Frame::decode(conn)
    }

    #[test]
    fn listener_rejects_bad_token_duplicate_dir_timeout_and_third_connection() -> Result<()> {
        let dir = tempfile::tempdir()?;

        // Bad token rejected.
        let listener = Bridge::prepare(dir.path())?;
        let ep = listener.endpoint().to_owned();
        let bad_hex = "00".repeat(32);
        let client = thread::spawn(move || {
            let mut c = connect_raw(&ep).unwrap();
            let _ = send_hello(&mut *c, &bad_hex, DIR_HOST_TO_PLUGIN);
        });
        assert!(listener.accept(Duration::from_secs(2)).is_err());
        let _ = client.join();

        // Duplicate direction rejected.
        let listener = Bridge::prepare(dir.path())?;
        let ep = listener.endpoint().to_owned();
        let tok = listener.token_hex().to_owned();
        let client = thread::spawn(move || {
            let mut c1 = connect_raw(&ep).unwrap();
            assert_eq!(
                send_hello(&mut *c1, &tok, DIR_HOST_TO_PLUGIN).unwrap().kind,
                FrameKind::Hello
            );
            let mut c2 = connect_raw(&ep).unwrap();
            let _ = send_hello(&mut *c2, &tok, DIR_HOST_TO_PLUGIN);
        });
        assert!(listener.accept(Duration::from_secs(2)).is_err());
        let _ = client.join();

        // Timeout rejected.
        let listener = Bridge::prepare(dir.path())?;
        assert!(listener.accept(Duration::from_millis(120)).is_err());

        // Valid pair succeeds and 3rd connection fails.
        let listener = Bridge::prepare(dir.path())?;
        let ep = listener.endpoint().to_owned();
        let tok = listener.token_hex().to_owned();
        let (done_tx, done_rx) = mpsc::channel();
        let client = thread::spawn(move || {
            let mut c1 = connect_raw(&ep).unwrap();
            assert!(
                send_hello(&mut *c1, &tok, DIR_HOST_TO_PLUGIN)
                    .unwrap()
                    .payload
                    .is_empty()
            );
            let mut c2 = connect_raw(&ep).unwrap();
            assert!(
                send_hello(&mut *c2, &tok, DIR_PLUGIN_TO_HOST)
                    .unwrap()
                    .payload
                    .is_empty()
            );
            done_tx.send(()).unwrap();
            // 3rd connection must fail once listener closes.
            assert!(connect_raw(&ep).is_err());
            drop(c1);
            drop(c2);
        });
        let bridge = listener.accept(Duration::from_secs(2))?;
        done_rx.recv_timeout(Duration::from_secs(2))?;
        // Wait for disconnect propagation.
        client.join().unwrap();
        let err = bridge.call("test.ping", json!({}), Duration::from_secs(1));
        assert!(err.is_err());
        Ok(())
    }

    #[test]
    fn control_rpc_is_never_starved_by_large_data_and_disconnect_wakes_waiters() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let listener = Bridge::prepare(dir.path())?;
        let ep = listener.endpoint().to_owned();
        let tok = listener.token_hex().to_owned();
        let client = thread::spawn(move || {
            let mut from_host = connect_raw(&ep).unwrap();
            let _ = send_hello(&mut *from_host, &tok, DIR_HOST_TO_PLUGIN).unwrap();
            let mut to_host = connect_raw(&ep).unwrap();
            let _ = send_hello(&mut *to_host, &tok, DIR_PLUGIN_TO_HOST).unwrap();
            loop {
                let Ok(frame) = Frame::decode(&mut from_host) else {
                    break;
                };
                if frame.stream_id == 0 && frame.kind == FrameKind::Req {
                    let v: Value = serde_json::from_slice(&frame.payload).unwrap();
                    let id = v["id"].as_u64().unwrap();
                    let method = v["method"].as_str().unwrap();
                    if method == "hang" {
                        // Drop sockets to simulate abrupt plugin crash while RPC is in flight.
                        break;
                    }
                    let resp = serde_json::to_vec(&json!({"id": id, "result": "ok"})).unwrap();
                    Frame {
                        stream_id: 0,
                        kind: FrameKind::Resp,
                        flags: 0,
                        payload: resp,
                    }
                    .encode(&mut to_host)
                    .unwrap();
                } else if frame.stream_id > 0 && frame.kind == FrameKind::Req {
                    let resp = serde_json::to_vec(&json!({"id": 0, "result": {}})).unwrap();
                    Frame {
                        stream_id: frame.stream_id,
                        kind: FrameKind::Resp,
                        flags: 0,
                        payload: resp,
                    }
                    .encode(&mut to_host)
                    .unwrap();
                }
            }
        });
        let bridge = listener.accept(Duration::from_secs(2))?;
        let (stream, _) =
            bridge.open_stream("bulk", json!({}), 64 * 1024, Duration::from_secs(2))?;
        // Queue data exceeding credit window; control RPC must still return quickly.
        for _ in 0..4 {
            stream.send_data(vec![7u8; 32 * 1024], 0)?;
        }
        let start = Instant::now();
        let val = bridge.call("fast", json!({}), Duration::from_secs(1))?;
        assert_eq!(val, "ok");
        assert!(start.elapsed() < Duration::from_millis(200));

        // Abrupt disconnect immediately wakes blocked RPC instead of waiting for 10s timeout.
        let started = Instant::now();
        let err = bridge.call("hang", json!({}), Duration::from_secs(10));
        assert!(err.is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        client.join().unwrap();
        Ok(())
    }
}
