//! Persistent cross-platform PTY sessions with a 512 KiB replay ring buffer,
//! single-writer / multi-reader takeover state machine, and CLI process probing.
#![allow(dead_code)]

use super::launch::Launch;
use anyhow::{Result, ensure};
use clim_plugin_sdk::bridge::{
    ErrorCode, RpcError,
    terminal_v2::{RemoteProcessState, TerminalStateUpdate},
    workspace::RemoteSessionSummary,
};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::mpsc;

pub const RING_CAPACITY: usize = 512 * 1024;
pub const MAX_SESSIONS: usize = 64;

#[derive(Clone, Debug)]
pub enum PtyEvent {
    Output { seq: u64, bytes: Vec<u8> },
    Control(bool),
    State(TerminalStateUpdate),
    Process(RemoteProcessState),
    Exit(i32),
}

pub struct RingBuffer {
    cap: usize,
    start_seq: u64,
    head_seq: u64,
    data: VecDeque<u8>,
}

impl RingBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            start_seq: 0,
            head_seq: 0,
            data: VecDeque::new(),
        }
    }

    pub fn start_seq(&self) -> u64 {
        self.start_seq
    }

    pub fn head_seq(&self) -> u64 {
        self.head_seq
    }

    pub fn push(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return self.head_seq;
        }
        if bytes.len() >= self.cap {
            self.data.clear();
            let tail = &bytes[bytes.len() - self.cap..];
            self.data.extend(tail);
            self.head_seq += bytes.len() as u64;
            self.start_seq = self.head_seq - self.cap as u64;
            return self.head_seq;
        }
        let overflow = (self.data.len() + bytes.len()).saturating_sub(self.cap);
        if overflow > 0 {
            self.data.drain(..overflow);
            self.start_seq += overflow as u64;
        }
        self.data.extend(bytes);
        self.head_seq += bytes.len() as u64;
        self.head_seq
    }

    /// Returns `(replay_bytes, truncated)` for a client resuming from `last_acked_seq`.
    pub fn slice_from(&self, last_acked_seq: u64) -> (Vec<u8>, bool) {
        if last_acked_seq < self.start_seq || last_acked_seq > self.head_seq {
            return (self.data.iter().copied().collect(), true);
        }
        let offset = (last_acked_seq - self.start_seq) as usize;
        (self.data.iter().skip(offset).copied().collect(), false)
    }
}

pub struct AttachGrant {
    pub client_id: u64,
    pub start_seq: u64,
    pub head_seq: u64,
    pub replay: Vec<u8>,
    pub truncated: bool,
    pub writable: bool,
    pub rx: mpsc::UnboundedReceiver<PtyEvent>,
}

struct SessionState {
    ring: RingBuffer,
    writer_client: Option<u64>,
    subscribers: HashMap<u64, mpsc::UnboundedSender<PtyEvent>>,
    exited: Option<i32>,
    last_process: RemoteProcessState,
    native_parent: Option<String>,
}

type SpawnedPty = (
    Box<dyn PtyBackend>,
    Box<dyn Read + Send>,
    std::sync::mpsc::Receiver<i32>,
    u32,
);

trait PtyBackend: Send {
    fn write_input(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()>;
    fn kill(&mut self) -> io::Result<()>;
}

pub struct PtySession {
    pub session_id: String,
    pub remote_project_id: String,
    pub tool: String,
    pub created_ms: i64,
    pub root_pid: u32,
    pub hook_token: String,
    state: Arc<Mutex<SessionState>>,
    backend: Mutex<Box<dyn PtyBackend>>,
    done: Arc<AtomicBool>,
    next_client: AtomicU64,
}

impl PtySession {
    pub fn spawn(
        remote_project_id: String,
        cwd: &Path,
        tool: String,
        cols: u16,
        rows: u16,
        launch: Launch,
    ) -> Result<Arc<Self>> {
        ensure!(cols > 0 && rows > 0, "invalid terminal dimensions");
        let session_id = format!("s-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let hook_token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let Launch {
            args,
            mut env,
            startup,
        } = launch;
        env.push(("CLIM_REMOTE_HOOK_CHANNEL".into(), hook_token.clone()));
        let (mut backend, mut reader, wait_rx, root_pid) =
            platform::spawn_pty(cwd, &tool, &args, cols, rows, env)?;

        let created_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let state = Arc::new(Mutex::new(SessionState {
            ring: RingBuffer::new(RING_CAPACITY),
            writer_client: None,
            subscribers: HashMap::new(),
            exited: None,
            last_process: RemoteProcessState {
                state: "unknown".into(),
                other_tool: None,
            },
            native_parent: None,
        }));
        let done = Arc::new(AtomicBool::new(false));

        let reader_state = state.clone();
        let reader_done = done.clone();
        thread::Builder::new()
            .name(format!("pty-read-{session_id}"))
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = buf[..n].to_vec();
                            let mut st = reader_state.lock().unwrap_or_else(|e| e.into_inner());
                            let seq = st.ring.push(&chunk);
                            st.subscribers.retain(|_, tx| {
                                tx.send(PtyEvent::Output {
                                    seq,
                                    bytes: chunk.clone(),
                                })
                                .is_ok()
                            });
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let exit_code = wait_rx.recv().unwrap_or(0);
                reader_done.store(true, Ordering::Release);
                let mut st = reader_state.lock().unwrap_or_else(|e| e.into_inner());
                st.exited = Some(exit_code);
                for (_, tx) in st.subscribers.drain() {
                    let _ = tx.send(PtyEvent::Exit(exit_code));
                }
            })?;

        if let Some(input) = startup {
            backend.write_input(&input)?;
        }
        Ok(Arc::new(Self {
            session_id,
            remote_project_id,
            tool,
            created_ms,
            root_pid,
            hook_token,
            state,
            backend: Mutex::new(backend),
            done,
            next_client: AtomicU64::new(1),
        }))
    }

    /// 直接写入回放缓冲，不经过真实程序。
    #[cfg(test)]
    pub fn fill_replay(&self, bytes: &[u8]) {
        self.state.lock().unwrap().ring.push(bytes);
    }

    pub fn is_exited(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    pub fn summary(&self) -> RemoteSessionSummary {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let connected = !st.subscribers.is_empty();
        let role = if st.writer_client.is_some() {
            "writer"
        } else if connected {
            "reader"
        } else {
            "detached"
        };
        RemoteSessionSummary {
            session_id: self.session_id.clone(),
            remote_project_id: self.remote_project_id.clone(),
            tool: self.tool.clone(),
            role: role.into(),
            connected,
            created_ms: self.created_ms,
        }
    }

    pub fn attach(&self, last_acked_seq: Option<u64>) -> AttachGrant {
        self.attach_with_mode(last_acked_seq, false)
    }

    pub fn attach_with_mode(&self, last_acked_seq: Option<u64>, read_only: bool) -> AttachGrant {
        let client_id = self.next_client.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let writable = !read_only && st.writer_client.is_none() && st.exited.is_none();
        if writable {
            st.writer_client = Some(client_id);
        }
        let (replay, truncated) = match last_acked_seq {
            Some(seq) => st.ring.slice_from(seq),
            None => (st.ring.data.iter().copied().collect(), false),
        };
        let head_seq = st.ring.head_seq();
        let start_seq = if truncated {
            st.ring.start_seq()
        } else {
            last_acked_seq.unwrap_or(st.ring.start_seq())
        };
        if let Some(code) = st.exited {
            let _ = tx.send(PtyEvent::Exit(code));
        } else {
            st.subscribers.insert(client_id, tx);
        }
        AttachGrant {
            client_id,
            start_seq,
            head_seq,
            replay,
            truncated,
            writable,
            rx,
        }
    }

    pub fn detach(&self, client_id: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.subscribers.remove(&client_id);
        if st.writer_client == Some(client_id) {
            st.writer_client = None;
        }
    }

    pub fn take_control(&self, new_client_id: u64) -> Result<(), RpcError> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.subscribers.contains_key(&new_client_id) {
            return Err(RpcError::new(
                ErrorCode::SessionNotFound,
                "subscriber not attached",
            ));
        }
        if st.writer_client == Some(new_client_id) {
            return Ok(());
        }
        // Strictly revoke old writer BEFORE granting control to the new writer.
        if let Some(old_id) = st.writer_client.take()
            && let Some(old_tx) = st.subscribers.get(&old_id)
        {
            let _ = old_tx.send(PtyEvent::Control(false));
            let _ = old_tx.send(PtyEvent::State(TerminalStateUpdate {
                conn_state: "connected".into(),
                role: "reader".into(),
                truncated: false,
                reason: Some("control taken over".into()),
            }));
        }
        st.writer_client = Some(new_client_id);
        if let Some(new_tx) = st.subscribers.get(&new_client_id) {
            let _ = new_tx.send(PtyEvent::Control(true));
            let _ = new_tx.send(PtyEvent::State(TerminalStateUpdate {
                conn_state: "connected".into(),
                role: "writer".into(),
                truncated: false,
                reason: None,
            }));
        }
        Ok(())
    }

    pub fn write_input(&self, client_id: u64, bytes: &[u8]) -> Result<(), RpcError> {
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.writer_client != Some(client_id) {
                return Err(RpcError::new(ErrorCode::ReadOnly, "session is read-only"));
            }
            if st.exited.is_some() {
                return Err(RpcError::new(
                    ErrorCode::SessionNotFound,
                    "session has exited",
                ));
            }
        }
        self.backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_input(bytes)
            .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to write PTY input"))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), RpcError> {
        if cols == 0 || rows == 0 {
            return Err(RpcError::new(ErrorCode::Internal, "invalid resize"));
        }
        self.backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resize(cols, rows)
            .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to resize PTY"))
    }

    pub fn terminate_by_client(&self, client_id: u64) -> Result<(), RpcError> {
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.writer_client != Some(client_id) {
                return Err(RpcError::new(
                    ErrorCode::ReadOnly,
                    "read-only client cannot terminate session",
                ));
            }
        }
        self.force_kill();
        Ok(())
    }

    pub fn force_kill(&self) {
        let _ = self
            .backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .kill();
    }

    pub fn refresh_process_state(&self) -> RemoteProcessState {
        let next = if self.is_exited() {
            RemoteProcessState {
                state: "nothing".into(),
                other_tool: None,
            }
        } else {
            inspect_process_state(self.root_pid, &self.tool)
        };
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.last_process != next {
            st.last_process = next.clone();
            for tx in st.subscribers.values() {
                let _ = tx.send(PtyEvent::Process(next.clone()));
            }
        }
        next
    }

    pub fn last_process_state(&self) -> RemoteProcessState {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_process
            .clone()
    }

    pub fn set_native_parent(&self, parent: String) {
        if !parent.is_empty() {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .native_parent = Some(parent);
        }
    }

    pub fn native_parent(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .native_parent
            .clone()
    }
}

pub fn inspect_process_state(root_pid: u32, expected_tool: &str) -> RemoteProcessState {
    if !matches!(expected_tool, "claude" | "codex" | "agy") {
        return RemoteProcessState {
            state: "unknown".into(),
            other_tool: None,
        };
    }
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let root = Pid::from_u32(root_pid);
    if sys.process(root).is_none() {
        return RemoteProcessState {
            state: "nothing".into(),
            other_tool: None,
        };
    }
    let depth_from_root = |pid: Pid| -> Option<usize> {
        let mut cur = pid;
        for d in 0..32 {
            if cur == root {
                return Some(d);
            }
            cur = sys.process(cur)?.parent()?;
        }
        None
    };
    let matches_cli = |name: &str, tool: &str| -> bool {
        match tool {
            "claude" => name == "claude",
            "codex" => name == "codex" || name.starts_with("codex-"),
            "agy" => name == "agy" || name == "antigravity",
            _ => false,
        }
    };
    let mut best: Option<(u8, usize, RemoteProcessState)> = None;
    for (pid, proc_) in sys.processes() {
        let Some(d) = depth_from_root(*pid) else {
            continue;
        };
        let raw = proc_.name().to_string_lossy().to_ascii_lowercase();
        let name = raw.strip_suffix(".exe").unwrap_or(&raw);
        let (prio, state) = if matches_cli(name, expected_tool) {
            (
                0,
                RemoteProcessState {
                    state: "own".into(),
                    other_tool: None,
                },
            )
        } else if matches!(name, "node" | "bun" | "deno") {
            (
                1,
                RemoteProcessState {
                    state: "host".into(),
                    other_tool: None,
                },
            )
        } else if let Some(other) = ["claude", "codex", "agy"]
            .into_iter()
            .find(|t| *t != expected_tool && matches_cli(name, t))
        {
            (
                2,
                RemoteProcessState {
                    state: "other".into(),
                    other_tool: Some(other.into()),
                },
            )
        } else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(bp, bd, _)| (prio, d) < (*bp, *bd))
        {
            best = Some((prio, d, state));
        }
    }
    best.map(|(_, _, s)| s).unwrap_or(RemoteProcessState {
        state: "nothing".into(),
        other_tool: None,
    })
}

#[derive(Default)]
pub struct PtyManager {
    sessions: HashMap<String, Arc<PtySession>>,
}

impl PtyManager {
    pub fn spawn(
        &mut self,
        remote_project_id: String,
        cwd: &Path,
        tool: String,
        cols: u16,
        rows: u16,
        launch: Launch,
    ) -> Result<Arc<PtySession>> {
        self.prune_exited();
        ensure!(self.sessions.len() < MAX_SESSIONS, "session limit reached");
        let sess = PtySession::spawn(remote_project_id, cwd, tool, cols, rows, launch)?;
        self.sessions.insert(sess.session_id.clone(), sess.clone());
        Ok(sess)
    }

    pub fn get(&self, session_id: &str) -> Option<Arc<PtySession>> {
        self.sessions.get(session_id).cloned()
    }

    pub fn find_by_hook_token(&self, token: &str) -> Option<Arc<PtySession>> {
        self.sessions
            .values()
            .find(|s| crate::tls::ct_eq(s.hook_token.as_bytes(), token.as_bytes()))
            .cloned()
    }

    pub fn list(&mut self) -> Vec<RemoteSessionSummary> {
        self.prune_exited();
        self.sessions.values().map(|s| s.summary()).collect()
    }

    pub fn kill(&mut self, session_id: &str) -> bool {
        let Some(sess) = self.sessions.remove(session_id) else {
            return false;
        };
        sess.force_kill();
        true
    }

    pub fn prune_exited(&mut self) {
        self.sessions.retain(|_, s| !s.is_exited());
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, STILL_ACTIVE},
        System::{
            Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole},
            Pipes::CreatePipe,
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
                EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTUPINFOEXW,
                TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    };

    struct WinConPty {
        hpcon: Option<HPCON>,
        input_write: OwnedHandle,
        process: Arc<OwnedHandle>,
    }

    // SAFETY: Windows HANDLE/HPCON values are process-global kernel tokens safe to move across threads.
    unsafe impl Send for WinConPty {}

    impl Drop for WinConPty {
        fn drop(&mut self) {
            if let Some(hpcon) = self.hpcon.take() {
                // SAFETY: hpcon is owned exclusively by this struct.
                unsafe { ClosePseudoConsole(hpcon) };
            }
        }
    }

    impl PtyBackend for WinConPty {
        fn write_input(&mut self, bytes: &[u8]) -> io::Result<()> {
            use windows_sys::Win32::Storage::FileSystem::WriteFile;
            let mut offset = 0usize;
            while offset < bytes.len() {
                let mut written = 0u32;
                let chunk = &bytes[offset..];
                let len = chunk.len().min(u32::MAX as usize) as u32;
                let ok = unsafe {
                    WriteFile(
                        self.input_write.as_raw_handle(),
                        chunk.as_ptr(),
                        len,
                        &mut written,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                offset += written as usize;
            }
            Ok(())
        }

        fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
            let Some(hpcon) = self.hpcon else {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ConPTY closed"));
            };
            let coord = COORD {
                X: cols as i16,
                Y: rows as i16,
            };
            let hr = unsafe { ResizePseudoConsole(hpcon, coord) };
            if hr != 0 {
                return Err(io::Error::from_raw_os_error(hr));
            }
            Ok(())
        }

        fn kill(&mut self) -> io::Result<()> {
            let ok = unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
            if let Some(hpcon) = self.hpcon.take() {
                // Closing HPCON unblocks ReadFile on out_read so the reader thread observes exit.
                unsafe { ClosePseudoConsole(hpcon) };
            }
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    struct PipeReader(OwnedHandle);
    unsafe impl Send for PipeReader {}

    impl Read for PipeReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            use windows_sys::Win32::Storage::FileSystem::ReadFile;
            let mut read = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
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
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(109) {
                    // ERROR_BROKEN_PIPE means child exited and pipe closed cleanly.
                    return Ok(0);
                }
                return Err(err);
            }
            Ok(read as usize)
        }
    }

    struct HandleBox(Arc<OwnedHandle>);
    unsafe impl Send for HandleBox {}

    fn wide_nul(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// 参数已排除引号和 cmd 控制符；`=`、`,`、`;` 会被批处理当成分隔符，也要加引号。
    fn quoted(arg: &str) -> String {
        let plain = |c: char| c.is_alphanumeric() || "-_./:\\@+".contains(c);
        if !arg.is_empty() && arg.chars().all(plain) {
            return arg.to_owned();
        }
        // 结尾的反斜线会转义右引号，要写成两个。
        let tail = arg.len() - arg.trim_end_matches('\\').len();
        format!("\"{arg}{}\"", "\\".repeat(tail))
    }

    /// `path` 是登录环境的 PATH；cmd 总在系统目录里，不用查找。
    pub(super) fn tool_command_line(
        tool: &str,
        args: &[String],
        path: &std::ffi::OsStr,
    ) -> Result<String> {
        let args = match tool {
            "powershell" | "pwsh" => " -NoLogo",
            "bash" => "",
            "claude" | "codex" | "agy" => {
                let mut line = format!("cmd.exe /k {tool}");
                for arg in args {
                    line.push(' ');
                    line.push_str(&quoted(arg));
                }
                return Ok(line);
            }
            _ => return Ok("cmd.exe".into()),
        };
        // 这段说明会原样显示在主控端。
        let exe = crate::agent::projects::find_shell(path, tool).ok_or_else(|| {
            anyhow::anyhow!(
                "对方电脑上找不到 {tool}，请换一个终端 / {tool} was not found on the remote computer; choose another shell"
            )
        })?;
        Ok(format!("\"{}\"{args}", exe.display()))
    }

    fn build_env_block(extra: Vec<(String, String)>) -> Vec<u16> {
        let mut map = crate::user_env::vars();
        for (k, v) in extra {
            crate::user_env::set(&mut map, k, v);
        }
        map.entry("TERM".into())
            .or_insert_with(|| "xterm-256color".into());
        let mut block = Vec::new();
        for (k, v) in map {
            block.extend(std::ffi::OsStr::new(&format!("{k}={v}")).encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    pub(super) fn spawn_pty(
        cwd: &Path,
        tool: &str,
        args: &[String],
        cols: u16,
        rows: u16,
        extra_env: Vec<(String, String)>,
    ) -> Result<SpawnedPty> {
        // 先确定要启动什么，找不到时还没有创建任何需要回收的句柄。
        let command = tool_command_line(tool, args, &crate::user_env::path().unwrap_or_default())?;
        let mut in_read: HANDLE = ptr::null_mut();
        let mut in_write: HANDLE = ptr::null_mut();
        let mut out_read: HANDLE = ptr::null_mut();
        let mut out_write: HANDLE = ptr::null_mut();
        unsafe {
            ensure!(
                CreatePipe(&mut in_read, &mut in_write, ptr::null(), 0) != 0,
                "CreatePipe(in) failed"
            );
            ensure!(
                CreatePipe(&mut out_read, &mut out_write, ptr::null(), 0) != 0,
                "CreatePipe(out) failed"
            );
        }
        let in_read = unsafe { OwnedHandle::from_raw_handle(in_read) };
        let in_write = unsafe { OwnedHandle::from_raw_handle(in_write) };
        let out_read = unsafe { OwnedHandle::from_raw_handle(out_read) };
        let out_write = unsafe { OwnedHandle::from_raw_handle(out_write) };

        let size = COORD {
            X: cols as i16,
            Y: rows as i16,
        };
        let mut hpcon: HPCON = 0;
        let hr = unsafe {
            CreatePseudoConsole(
                size,
                in_read.as_raw_handle(),
                out_write.as_raw_handle(),
                0,
                &mut hpcon,
            )
        };
        ensure!(hr == 0, "CreatePseudoConsole failed: 0x{hr:08x}");

        let mut attr_size = 0usize;
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut attr_size);
        }
        let mut attr_buf = vec![0u64; attr_size.div_ceil(8)];
        let attr_list: LPPROC_THREAD_ATTRIBUTE_LIST = attr_buf.as_mut_ptr().cast();
        ensure!(
            unsafe { InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) } != 0,
            "InitializeProcThreadAttributeList failed"
        );
        struct AttrGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
        impl Drop for AttrGuard {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) };
            }
        }
        let _attr = AttrGuard(attr_list);
        ensure!(
            unsafe {
                UpdateProcThreadAttribute(
                    attr_list,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                    hpcon as *const _,
                    size_of::<HPCON>(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            } != 0,
            "UpdateProcThreadAttribute failed"
        );

        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // Force child to bind to the attached ConPTY instead of inheriting the parent console.
        si.StartupInfo.dwFlags = 0x0000_0100; // STARTF_USESTDHANDLES
        si.lpAttributeList = attr_list;
        let mut pi = PROCESS_INFORMATION::default();

        let mut cmd_w = wide_nul(&command);
        let cwd_str = crate::agent::projects::strip_win_verbatim(cwd);
        let cwd_w = wide_nul(&cwd_str);
        let env_w = build_env_block(extra_env);

        let ok = unsafe {
            CreateProcessW(
                ptr::null(),
                cmd_w.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env_w.as_ptr().cast(),
                cwd_w.as_ptr(),
                &si.StartupInfo,
                &mut pi,
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            unsafe { ClosePseudoConsole(hpcon) };
            return Err(err.into());
        }
        unsafe { CloseHandle(pi.hThread) };
        let process = Arc::new(unsafe { OwnedHandle::from_raw_handle(pi.hProcess) });
        let root_pid = pi.dwProcessId;
        // Close child-side pipe ends in parent so EOF fires cleanly when ConPTY exits.
        drop(in_read);
        drop(out_write);

        let (wait_tx, wait_rx) = std::sync::mpsc::channel();
        let wait_proc = HandleBox(process.clone());
        thread::Builder::new()
            .name(format!("pty-wait-{root_pid}"))
            .spawn(move || {
                let h = wait_proc.0.as_raw_handle();
                unsafe { WaitForSingleObject(h, u32::MAX) };
                let mut code = 0u32;
                let ok = unsafe { GetExitCodeProcess(h, &mut code) };
                let exit = if ok != 0 && code != STILL_ACTIVE as u32 {
                    code as i32
                } else {
                    0
                };
                let _ = wait_tx.send(exit);
            })?;

        Ok((
            Box::new(WinConPty {
                hpcon: Some(hpcon),
                input_write: in_write,
                process,
            }),
            Box::new(PipeReader(out_read)),
            wait_rx,
            root_pid,
        ))
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        ffi::CString,
        fs::File,
        io::Write,
        os::unix::{
            ffi::OsStrExt,
            io::{FromRawFd, RawFd},
        },
        ptr,
    };

    unsafe extern "C" {
        static mut environ: *const *const libc::c_char;
    }

    struct UnixPty {
        master: File,
        child_pid: libc::pid_t,
    }

    impl PtyBackend for UnixPty {
        fn write_input(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.master.write_all(bytes)?;
            self.master.flush()
        }

        fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
            use std::os::unix::io::AsRawFd;
            let ws = libc::winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let rc = unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &ws) };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        fn kill(&mut self) -> io::Result<()> {
            unsafe { libc::kill(-self.child_pid, libc::SIGKILL) };
            unsafe { libc::kill(self.child_pid, libc::SIGKILL) };
            Ok(())
        }
    }

    pub(super) fn spawn_pty(
        cwd: &Path,
        tool: &str,
        args: &[String],
        cols: u16,
        rows: u16,
        extra_env: Vec<(String, String)>,
    ) -> Result<SpawnedPty> {
        let mut master_fd: RawFd = -1;
        let mut slave_fd: RawFd = -1;
        let mut ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut ws,
            )
        } != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        // fork 之后不能再分配内存，命令也在这之前备好。
        let words = std::iter::once(tool).chain(args.iter().map(String::as_str));
        let command = CString::new(format!("{}; exec sh", shlex::try_join(words)?))?;
        let prog = match tool {
            "bash" | "zsh" | "sh" => tool,
            _ => "sh",
        };
        let prog_c = CString::new(prog)?;
        let cwd_c = CString::new(cwd.as_os_str().as_bytes())?;
        let mut vars = crate::user_env::vars();
        for (k, v) in extra_env {
            crate::user_env::set(&mut vars, k, v);
        }
        crate::user_env::set(&mut vars, "TERM".into(), "xterm-256color".into());
        // fork 之后不能再分配内存，环境表在这之前备好。
        let env_c: Vec<CString> = vars
            .into_iter()
            .filter_map(|(k, v)| CString::new(format!("{k}={v}")).ok())
            .collect();
        let mut env_ptrs: Vec<*const libc::c_char> = env_c.iter().map(|kv| kv.as_ptr()).collect();
        env_ptrs.push(ptr::null());
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            unsafe {
                libc::close(master_fd);
                libc::close(slave_fd);
            }
            return Err(io::Error::last_os_error().into());
        }
        if pid == 0 {
            unsafe {
                libc::close(master_fd);
                libc::setsid();
                libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0);
                libc::dup2(slave_fd, 0);
                libc::dup2(slave_fd, 1);
                libc::dup2(slave_fd, 2);
                if slave_fd > 2 {
                    libc::close(slave_fd);
                }
                libc::chdir(cwd_c.as_ptr());
                // 整体替换而不是逐个追加，execvp 也随之按新的 PATH 查找。
                environ = env_ptrs.as_ptr();
                if matches!(tool, "claude" | "codex" | "agy") {
                    let arg_c = CString::new("-c").unwrap();
                    let sh_c = CString::new("sh").unwrap();
                    let argv = [sh_c.as_ptr(), arg_c.as_ptr(), command.as_ptr(), ptr::null()];
                    libc::execvp(sh_c.as_ptr(), argv.as_ptr());
                } else {
                    let argv = [prog_c.as_ptr(), ptr::null()];
                    libc::execvp(prog_c.as_ptr(), argv.as_ptr());
                }
                libc::_exit(127);
            }
        }
        unsafe { libc::close(slave_fd) };
        let master = unsafe { File::from_raw_fd(master_fd) };
        let reader = master.try_clone()?;
        let (wait_tx, wait_rx) = std::sync::mpsc::channel();
        thread::Builder::new()
            .name(format!("pty-wait-{pid}"))
            .spawn(move || {
                let mut status = 0;
                unsafe { libc::waitpid(pid, &mut status, 0) };
                let code = if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else {
                    -1
                };
                let _ = wait_tx.send(code);
            })?;
        Ok((
            Box::new(UnixPty {
                master,
                child_pid: pid,
            }),
            Box::new(reader),
            wait_rx,
            pid as u32,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_replays_delta_and_flags_truncation_on_wrap() {
        let mut ring = RingBuffer::new(10);
        assert_eq!(ring.push(b"012345"), 6);
        assert_eq!(ring.slice_from(2), (b"2345".to_vec(), false));
        assert_eq!(ring.push(b"6789abcd"), 14);
        assert_eq!(ring.start_seq(), 4);
        assert_eq!(ring.slice_from(2), (b"456789abcd".to_vec(), true));
        assert_eq!(ring.slice_from(10), (b"abcd".to_vec(), false));
        assert_eq!(ring.slice_from(99), (b"456789abcd".to_vec(), true));
    }

    #[cfg(windows)]
    #[test]
    fn cli_arguments_are_quoted_for_cmd() {
        let args = ["--model", "opus 4", "a=b", "C:\\x y\\", ""].map(String::from);
        let line = platform::tool_command_line("claude", &args, "".as_ref()).unwrap();
        assert_eq!(
            line,
            r#"cmd.exe /k claude --model "opus 4" "a=b" "C:\x y\\" """#
        );
    }

    /// 插件的 PATH 只有系统目录，Shell 必须按登录环境解析成完整路径再启动。
    #[cfg(windows)]
    #[test]
    fn shells_are_started_by_full_path_from_the_login_environment() {
        let bin = tempfile::tempdir().unwrap();
        let dir = bin.path().join("with space");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("pwsh.exe"), b"").unwrap();
        std::fs::write(dir.join("bash.cmd"), b"").unwrap();
        let line = |tool: &str| platform::tool_command_line(tool, &[], dir.as_os_str());
        assert_eq!(
            line("pwsh").unwrap(),
            format!("\"{}\" -NoLogo", dir.join("pwsh.exe").display())
        );
        // PATH 里没有时退回系统自带的位置。
        assert!(
            line("powershell")
                .unwrap()
                .ends_with("powershell.exe\" -NoLogo")
        );
        assert!(line("bash").unwrap_err().to_string().contains("bash"));
        assert_eq!(line("codex").unwrap(), "cmd.exe /k codex");
    }

    #[cfg(windows)]
    #[test]
    fn windows_powershell_really_starts() {
        let dir = tempfile::tempdir().unwrap();
        let sess = PtySession::spawn(
            "p-1".into(),
            dir.path(),
            "powershell".into(),
            100,
            30,
            Launch::default(),
        )
        .unwrap();
        let mut seat = sess.attach(None);
        sess.write_input(seat.client_id, b"echo ('PS_' + 'OK')\r\n")
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut text = String::new();
        while !text.contains("PS_OK") && std::time::Instant::now() < deadline {
            match seat.rx.try_recv() {
                Ok(PtyEvent::Output { bytes, .. }) => {
                    text.push_str(&String::from_utf8_lossy(&bytes))
                }
                _ => thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        sess.terminate_by_client(seat.client_id).unwrap();
        assert!(text.contains("PS_OK"), "{text:?}");
    }

    #[test]
    fn real_shell_supports_detach_keepalive_takeover_and_terminate() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let shell = "cmd";
        #[cfg(not(windows))]
        let shell = "sh";
        let sess = PtySession::spawn(
            "p-1".into(),
            dir.path(),
            shell.into(),
            100,
            30,
            Launch::default(),
        )
        .unwrap();

        let mut g1 = sess.attach(None);
        let mut g2 = sess.attach(None);
        assert!(g1.writable);
        assert!(!g2.writable);

        // Read-only client cannot write or terminate.
        assert_eq!(
            sess.write_input(g2.client_id, b"echo NO\r\n")
                .unwrap_err()
                .code,
            ErrorCode::ReadOnly as i32
        );
        assert_eq!(
            sess.terminate_by_client(g2.client_id).unwrap_err().code,
            ErrorCode::ReadOnly as i32
        );
        assert!(!sess.is_exited());

        // Takeover revokes old writer before granting new writer.
        sess.take_control(g2.client_id).unwrap();
        assert!(matches!(g1.rx.try_recv(), Ok(PtyEvent::Control(false))));
        assert!(matches!(g1.rx.try_recv(), Ok(PtyEvent::State(_))));
        assert!(matches!(g2.rx.try_recv(), Ok(PtyEvent::Control(true))));
        assert!(matches!(g2.rx.try_recv(), Ok(PtyEvent::State(_))));

        // Detach keeps session alive.
        sess.detach(g1.client_id);
        sess.detach(g2.client_id);
        assert!(!sess.is_exited());

        // Re-attach as writer, send command, observe output, then terminate.
        let mut g3 = sess.attach(None);
        assert!(g3.writable);
        sess.write_input(g3.client_id, b"echo CLIM_REMOTE_OK\r\n")
            .unwrap();
        let mut collected = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(PtyEvent::Output { bytes, .. }) = g3.rx.try_recv() {
                collected.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&collected).contains("CLIM_REMOTE_OK") {
                    break;
                }
            } else {
                thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        assert!(
            String::from_utf8_lossy(&collected).contains("CLIM_REMOTE_OK"),
            "did not observe echo output: {:?}",
            String::from_utf8_lossy(&collected)
        );
        sess.terminate_by_client(g3.client_id).unwrap();
        let kill_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !sess.is_exited() && std::time::Instant::now() < kill_deadline {
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(sess.is_exited());
    }
}
