//! `terminal.provider.v2` session running over a multiplexed `remote.bridge.v1` stream.
//!
//! No per-tab OS child process is spawned; backpressure, control revocation,
//! disconnect vs terminate semantics, and consumed-byte ACKs are enforced here.
use super::bridge::{Bridge, StreamHandle, StreamItem, TERM_WINDOW};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) const MAX_REMOTE_TERMINALS: usize = 24;
const MAX_INPUT: usize = 1024 * 1024;
const MAX_PACKETS: usize = 256;
const MAX_CHUNK: usize = 64 * 1024;
const ACK_BYTES_THRESHOLD: u64 = 16 * 1024;
const ACK_TIME_THRESHOLD: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum TerminalOpenMode {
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
pub(crate) struct TerminalOpenReq {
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
pub(crate) struct TerminalOpenResp {
    pub session_id: String,
    pub start_seq: u64,
    pub truncated: bool,
    pub writable: bool,
    pub conn_state: String,
    pub tool: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteConnState {
    Connected,
    Reconnecting,
    #[default]
    Disconnected,
}

impl RemoteConnState {
    fn parse(s: &str) -> Self {
        match s {
            "connected" => Self::Connected,
            "reconnecting" => Self::Reconnecting,
            _ => Self::Disconnected,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteControlRole {
    Writer,
    #[default]
    Reader,
}

impl RemoteControlRole {
    fn parse(s: &str) -> Self {
        match s {
            "writer" => Self::Writer,
            _ => Self::Reader,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalStateUpdate {
    pub conn_state: String,
    pub role: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteProcessState {
    pub state: String, // "own" | "host" | "other" | "nothing" | "unknown"
    #[serde(default)]
    pub other_tool: Option<String>,
}

impl RemoteProcessState {
    #[allow(dead_code)]
    pub(crate) fn allows_cli_input(&self) -> bool {
        matches!(self.state.as_str(), "own" | "host")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RemoteFrame {
    Output { seq: u64, bytes: Vec<u8> },
    Control(bool),
    State(TerminalStateUpdate),
    Process(RemoteProcessState),
    Exit(i32),
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

pub(crate) fn decode_subframe(payload: &[u8]) -> io::Result<RemoteFrame> {
    let Some((&tag, body)) = payload.split_first() else {
        return Err(invalid("empty terminal v2 subframe"));
    };
    match tag {
        b'O' => {
            if body.len() <= 8 {
                return Err(invalid("truncated terminal v2 output subframe"));
            }
            let seq = u64::from_be_bytes(body[..8].try_into().unwrap());
            Ok(RemoteFrame::Output {
                seq,
                bytes: body[8..].to_vec(),
            })
        }
        b'C' => {
            if body.len() != 1 {
                return Err(invalid("invalid terminal v2 control subframe length"));
            }
            match body[0] {
                0 => Ok(RemoteFrame::Control(false)),
                1 => Ok(RemoteFrame::Control(true)),
                _ => Err(invalid("invalid terminal v2 control flag")),
            }
        }
        b'S' => {
            let state: TerminalStateUpdate = serde_json::from_slice(body)
                .map_err(|_| invalid("invalid terminal v2 state JSON"))?;
            Ok(RemoteFrame::State(state))
        }
        b'P' => {
            let proc_state: RemoteProcessState = serde_json::from_slice(body)
                .map_err(|_| invalid("invalid terminal v2 process JSON"))?;
            Ok(RemoteFrame::Process(proc_state))
        }
        b'X' => {
            if body.len() != 4 {
                return Err(invalid("invalid terminal v2 exit subframe length"));
            }
            Ok(RemoteFrame::Exit(i32::from_be_bytes(
                body.try_into().unwrap(),
            )))
        }
        _ => Err(invalid("unknown terminal v2 subframe tag")),
    }
}

enum OutPacket {
    Input(Vec<u8>),
    Resize([u8; 4]),
    Ack(u64),
    TakeControl,
}

impl OutPacket {
    fn encode(self) -> Vec<u8> {
        match self {
            Self::Input(bytes) => {
                let mut out = Vec::with_capacity(1 + bytes.len());
                out.push(b'I');
                out.extend_from_slice(&bytes);
                out
            }
            Self::Resize(size) => {
                let mut out = Vec::with_capacity(5);
                out.push(b'R');
                out.extend_from_slice(&size);
                out
            }
            Self::Ack(seq) => {
                let mut out = Vec::with_capacity(9);
                out.push(b'A');
                out.extend_from_slice(&seq.to_be_bytes());
                out
            }
            Self::TakeControl => vec![b'K'],
        }
    }
}

struct Queue {
    packets: VecDeque<OutPacket>,
    bytes: usize,
    read_only: bool,
    close: Option<u8>,
    pending_ack: Option<u64>,
    acked_seq: u64,
    last_ack_sent: Instant,
    conn_state: RemoteConnState,
    role: RemoteControlRole,
    truncated: bool,
    process_state: RemoteProcessState,
}

impl Queue {
    fn new(resp: &TerminalOpenResp) -> Self {
        let conn_state = RemoteConnState::parse(&resp.conn_state);
        let role = if resp.writable {
            RemoteControlRole::Writer
        } else {
            RemoteControlRole::Reader
        };
        Self {
            packets: VecDeque::new(),
            bytes: 0,
            read_only: !resp.writable || conn_state != RemoteConnState::Connected,
            close: None,
            pending_ack: None,
            acked_seq: resp.start_seq,
            last_ack_sent: Instant::now(),
            conn_state,
            role,
            truncated: resp.truncated,
            process_state: RemoteProcessState {
                state: "unknown".into(),
                other_tool: None,
            },
        }
    }
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    closed_flag: AtomicBool,
    last_consumed_seq: AtomicU64,
    #[allow(dead_code)]
    session_id: String,
}

#[derive(Clone)]
pub(crate) struct RemoteWriter(Arc<Shared>);

impl RemoteWriter {
    fn new(resp: &TerminalOpenResp) -> Self {
        Self(Arc::new(Shared {
            queue: Mutex::new(Queue::new(resp)),
            ready: Condvar::new(),
            closed_flag: AtomicBool::new(false),
            last_consumed_seq: AtomicU64::new(resp.start_seq),
            session_id: resp.session_id.clone(),
        }))
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.0.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn writable(&self) -> bool {
        let q = self.queue();
        !q.read_only && q.close.is_none()
    }

    pub(crate) fn conn_state(&self) -> RemoteConnState {
        self.queue().conn_state
    }

    pub(crate) fn role(&self) -> RemoteControlRole {
        self.queue().role
    }

    pub(crate) fn process_state(&self) -> RemoteProcessState {
        self.queue().process_state.clone()
    }

    pub(crate) fn truncated(&self) -> bool {
        self.queue().truncated
    }

    #[allow(dead_code)]
    pub(crate) fn last_consumed_seq(&self) -> u64 {
        self.0.last_consumed_seq.load(Ordering::Acquire)
    }

    fn set_control(&self, writable: bool) {
        let mut q = self.queue();
        q.read_only = !writable;
        q.role = if writable {
            RemoteControlRole::Writer
        } else {
            RemoteControlRole::Reader
        };
        if !writable {
            // Drop queued keystrokes immediately so blind typing during disconnect
            // or after losing control is never replayed.
            q.packets.retain(|p| !matches!(p, OutPacket::Input(_)));
            q.bytes = 0;
        }
    }

    fn apply_state(&self, update: &TerminalStateUpdate) {
        let mut q = self.queue();
        let next_conn = RemoteConnState::parse(&update.conn_state);
        let next_role = RemoteControlRole::parse(&update.role);
        q.conn_state = next_conn;
        q.role = next_role;
        q.truncated = q.truncated || update.truncated;
        if next_conn != RemoteConnState::Connected || next_role != RemoteControlRole::Writer {
            q.read_only = true;
            q.packets.retain(|p| !matches!(p, OutPacket::Input(_)));
            q.bytes = 0;
        }
    }

    fn apply_process(&self, proc_state: &RemoteProcessState) {
        self.queue().process_state = proc_state.clone();
    }

    pub(crate) fn input(&self, bytes: Vec<u8>) -> bool {
        let mut q = self.queue();
        if q.close.is_some()
            || q.read_only
            || bytes.is_empty()
            || bytes.len() > MAX_INPUT - q.bytes
            || bytes.len().div_ceil(MAX_CHUNK) >= MAX_PACKETS - q.packets.len()
        {
            return false;
        }
        q.bytes += bytes.len();
        if bytes.len() <= MAX_CHUNK {
            q.packets.push_back(OutPacket::Input(bytes));
        } else {
            q.packets.extend(
                bytes
                    .chunks(MAX_CHUNK)
                    .map(|b| OutPacket::Input(b.to_vec())),
            );
        }
        self.0.ready.notify_one();
        true
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) -> bool {
        let mut q = self.queue();
        if q.close.is_some() || cols == 0 || rows == 0 {
            return false;
        }
        let [a, b] = cols.to_be_bytes();
        let [c, d] = rows.to_be_bytes();
        let size = [a, b, c, d];
        if let Some(OutPacket::Resize(last)) = q.packets.back_mut() {
            *last = size;
        } else if q.packets.len() < MAX_PACKETS {
            q.packets.push_back(OutPacket::Resize(size));
        } else {
            return false;
        }
        self.0.ready.notify_one();
        true
    }

    /// Record consumed output sequence after `alacritty_terminal::Processor::advance`.
    /// Coalesces ACKs until >= 16 KiB consumed or >= 50 ms elapsed.
    pub(crate) fn ack_consumed(&self, seq: u64) {
        self.0.last_consumed_seq.fetch_max(seq, Ordering::Release);
        let mut q = self.queue();
        if q.close.is_some() {
            return;
        }
        let current = q.pending_ack.unwrap_or(q.acked_seq);
        if seq <= current {
            return;
        }
        q.pending_ack = Some(seq);
        let delta = seq.saturating_sub(q.acked_seq);
        if delta >= ACK_BYTES_THRESHOLD || q.last_ack_sent.elapsed() >= ACK_TIME_THRESHOLD {
            q.acked_seq = seq;
            q.pending_ack = None;
            q.last_ack_sent = Instant::now();
            q.packets.push_back(OutPacket::Ack(seq));
            self.0.ready.notify_one();
        }
    }

    pub(crate) fn take_control(&self) -> bool {
        let mut q = self.queue();
        if q.close.is_some() || q.packets.len() >= MAX_PACKETS {
            return false;
        }
        q.packets.push_back(OutPacket::TakeControl);
        self.0.ready.notify_one();
        true
    }

    pub(crate) fn close(&self, terminate: bool) {
        let mut q = self.queue();
        if q.close.is_none() {
            // Read-only clients can never terminate the remote PTY.
            q.close = Some(if terminate && !q.read_only {
                b'T'
            } else {
                b'D'
            });
            q.packets.clear();
            q.bytes = 0;
            self.0.closed_flag.store(true, Ordering::Release);
            self.0.ready.notify_one();
        }
    }

    fn take_close_tag(&self) -> Option<u8> {
        self.queue().close
    }

    fn pop_next_timeout(&self, timeout: Duration) -> Result<Option<OutPacket>, u8> {
        let mut q = self.queue();
        loop {
            if let Some(tag) = q.close {
                return Err(tag);
            }
            if let Some(pkt) = q.packets.pop_front() {
                if let OutPacket::Input(ref bytes) = pkt {
                    q.bytes = q.bytes.saturating_sub(bytes.len());
                }
                return Ok(Some(pkt));
            }
            if let Some(seq) = q.pending_ack {
                if q.last_ack_sent.elapsed() >= ACK_TIME_THRESHOLD {
                    q.acked_seq = seq;
                    q.pending_ack = None;
                    q.last_ack_sent = Instant::now();
                    return Ok(Some(OutPacket::Ack(seq)));
                }
            }
            let (guard, _) = self
                .0
                .ready
                .wait_timeout(q, timeout)
                .unwrap_or_else(|e| e.into_inner());
            q = guard;
            if q.packets.is_empty() && q.close.is_none() {
                if let Some(seq) = q.pending_ack {
                    if q.last_ack_sent.elapsed() >= ACK_TIME_THRESHOLD {
                        q.acked_seq = seq;
                        q.pending_ack = None;
                        q.last_ack_sent = Instant::now();
                        return Ok(Some(OutPacket::Ack(seq)));
                    }
                }
                return Ok(None);
            }
        }
    }
}

pub(crate) struct RemoteReader {
    stream: StreamHandle,
    writer: RemoteWriter,
}

impl RemoteReader {
    pub(crate) fn read(&mut self) -> io::Result<RemoteFrame> {
        let item = self.stream.recv()?;
        match item {
            StreamItem::Data { payload, .. } => {
                let frame = decode_subframe(&payload)?;
                match &frame {
                    RemoteFrame::Control(enabled) => self.writer.set_control(*enabled),
                    RemoteFrame::State(update) => self.writer.apply_state(update),
                    RemoteFrame::Process(proc_state) => self.writer.apply_process(proc_state),
                    RemoteFrame::Exit(_) => self.writer.close(false),
                    RemoteFrame::Output { .. } => {}
                }
                Ok(frame)
            }
            StreamItem::Closed(_) => {
                self.writer.close(false);
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "remote terminal stream closed",
                ))
            }
        }
    }
}

impl Drop for RemoteReader {
    fn drop(&mut self) {
        self.writer.close(false);
    }
}

pub(crate) struct RemoteStream {
    reader: RemoteReader,
}

impl RemoteStream {
    pub(crate) fn split(self) -> (RemoteWriter, RemoteReader) {
        (self.reader.writer.clone(), self.reader)
    }

    pub(crate) fn open(
        bridge: &Bridge,
        req: TerminalOpenReq,
    ) -> Result<(Self, Weak<RemoteWriter>, TerminalOpenResp)> {
        ensure!(req.cols > 0 && req.rows > 0, "Invalid terminal dimensions");
        let params = serde_json::to_value(&req)?;
        let (stream, resp_val) =
            bridge.open_stream("terminal.open", params, TERM_WINDOW, Duration::from_secs(5))?;
        let resp: TerminalOpenResp =
            serde_json::from_value(resp_val).context("Invalid terminal.open response")?;
        let writer = RemoteWriter::new(&resp);
        let owner = Arc::new(writer.clone());
        let lease = Arc::downgrade(&owner);
        let pump_stream = stream.clone();
        let pump_writer = writer.clone();
        thread::Builder::new()
            .name("remote-term-out".into())
            .spawn(move || {
                loop {
                    match pump_writer.pop_next_timeout(ACK_TIME_THRESHOLD) {
                        Ok(Some(pkt)) => {
                            if pump_stream.send_data(pkt.encode(), 0).is_err() {
                                pump_writer.close(false);
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(tag) => {
                            let _ = pump_stream.send_data(vec![tag], 0);
                            pump_stream.close(None);
                            break;
                        }
                    }
                }
                // Keep lease alive until outbound close tag is flushed.
                let _ = pump_writer.take_close_tag();
                drop(owner);
            })?;
        let reader = RemoteReader { stream, writer };
        Ok((Self { reader }, lease, resp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_resp(writable: bool) -> TerminalOpenResp {
        TerminalOpenResp {
            session_id: "sess-1".into(),
            start_seq: 10,
            truncated: false,
            writable,
            conn_state: "connected".into(),
            tool: "bash".into(),
        }
    }

    #[test]
    fn subframe_decode_accepts_valid_and_rejects_malformed() -> io::Result<()> {
        for bad in [
            &b""[..],
            b"O\0\0\0\0\0\0\0\x01",
            b"C",
            b"C\x02",
            b"X\0\0",
            b"Snot-json",
            b"Pnot-json",
            b"Z\0",
        ] {
            assert!(decode_subframe(bad).is_err(), "expected error for {bad:?}");
        }
        let mut out = vec![b'O'];
        out.extend_from_slice(&42u64.to_be_bytes());
        out.extend_from_slice(b"hi");
        assert_eq!(
            decode_subframe(&out)?,
            RemoteFrame::Output {
                seq: 42,
                bytes: b"hi".to_vec()
            }
        );
        assert_eq!(decode_subframe(b"C\x00")?, RemoteFrame::Control(false));
        assert_eq!(decode_subframe(b"C\x01")?, RemoteFrame::Control(true));
        let mut exit = vec![b'X'];
        exit.extend_from_slice(&(-7i32).to_be_bytes());
        assert_eq!(decode_subframe(&exit)?, RemoteFrame::Exit(-7));
        assert!(matches!(
            decode_subframe(br#"S{"connState":"reconnecting","role":"reader","truncated":true}"#)?,
            RemoteFrame::State(s) if s.truncated && s.conn_state == "reconnecting"
        ));
        assert!(matches!(
            decode_subframe(br#"P{"state":"own"}"#)?,
            RemoteFrame::Process(p) if p.allows_cli_input()
        ));
        Ok(())
    }

    #[test]
    fn control_false_drops_queued_input_and_downgrades_terminate() {
        let w = RemoteWriter::new(&sample_resp(true));
        assert!(w.writable());
        assert!(w.input(b"echo DANGER\n".to_vec()));
        assert!(w.resize(120, 40));
        w.set_control(false);
        assert!(!w.writable());
        assert!(!w.input(b"more".to_vec()));
        let q = w.queue();
        assert_eq!(q.packets.len(), 1);
        assert!(matches!(q.packets.front(), Some(OutPacket::Resize(_))));
        drop(q);
        w.close(true);
        assert_eq!(w.take_close_tag(), Some(b'D'));
    }

    #[test]
    fn ack_coalesces_until_threshold_and_enforces_input_backpressure() {
        let w = RemoteWriter::new(&sample_resp(true));
        assert!(!w.input(vec![0u8; MAX_INPUT + 1]));
        assert!(w.input(vec![1u8; MAX_INPUT]));
        assert!(!w.input(vec![1u8]));

        // Small consumed delta stays pending before 50 ms.
        w.ack_consumed(10 + 1024);
        assert_eq!(w.queue().pending_ack, Some(10 + 1024));
        assert_eq!(w.last_consumed_seq(), 10 + 1024);

        // Crossing 16 KiB emits an Ack packet immediately.
        w.ack_consumed(10 + ACK_BYTES_THRESHOLD);
        let q = w.queue();
        assert_eq!(q.pending_ack, None);
        assert_eq!(q.acked_seq, 10 + ACK_BYTES_THRESHOLD);
        assert!(matches!(
            q.packets.back(),
            Some(OutPacket::Ack(seq)) if *seq == 10 + ACK_BYTES_THRESHOLD
        ));
    }

    #[test]
    fn disconnect_state_freezes_writer_immediately() {
        let w = RemoteWriter::new(&sample_resp(true));
        assert!(w.input(b"queued".to_vec()));
        w.apply_state(&TerminalStateUpdate {
            conn_state: "reconnecting".into(),
            role: "writer".into(),
            truncated: true,
            reason: Some("net".into()),
        });
        assert!(!w.writable());
        assert_eq!(w.conn_state(), RemoteConnState::Reconnecting);
        assert!(w.truncated());
        assert!(w.queue().packets.is_empty());
    }
}
