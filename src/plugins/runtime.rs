//! One supervised native plugin. All blocking calls run on the plugin worker,
//! never the GPUI thread. v1 allows one in-flight request and no notifications.
use crate::platform::plugin_process::Group;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    thread,
    time::{Duration, Instant},
};

pub(crate) mod bridge;
#[cfg(windows)]
pub(super) mod component;
pub(crate) mod remote_terminal;
pub(crate) mod terminal;
#[cfg(test)]
mod tests;

const START_TIMEOUT: Duration = Duration::from_secs(5);
const PING_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_FRAME: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct Unresponsive;

impl std::fmt::Display for Unresponsive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("插件无响应 / Plugin unresponsive")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    jsonrpc: String,
    id: u64,
    result: Value,
}

fn read_response(reader: &mut impl BufRead) -> Option<Response> {
    let mut frame = Vec::new();
    reader
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut frame)
        .ok()?;
    if frame.len() > MAX_FRAME || frame.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&frame).ok()
}

pub(super) struct Process {
    child: Child,
    group: Option<Group>,
    requests: Option<SyncSender<Vec<u8>>>,
    responses: Receiver<Response>,
    serial: u64,
    last_response: Instant,
    event_cursor: u64,
    last_activity: Option<&'static str>,
    terminals: Vec<std::sync::Weak<terminal::Writer>>,
    remote_terminals: Vec<std::sync::Weak<remote_terminal::RemoteWriter>>,
    bridge: Option<bridge::Bridge>,
    panel: Option<PanelGrant>,
    dashboard: bool,
}

struct PanelGrant {
    busy: bool,
    poll: Option<String>,
    project: Option<u64>,
    confirmed: Vec<String>,
    choices: Vec<(String, bool)>,
    options: std::collections::HashMap<String, Vec<String>>,
}

impl Process {
    fn command(executable: &Path, storage: &Path) -> Result<Command> {
        ensure!(
            executable.is_absolute() && storage.is_absolute(),
            "插件路径必须为绝对路径 / Absolute plugin paths required"
        );
        #[cfg(windows)]
        ensure!(
            executable
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
            "Windows 原生插件必须是 EXE / Native Windows plugins must be EXE files"
        );
        let mut command = Command::new(executable);
        command
            .current_dir(storage)
            .env_clear()
            .env("HOME", storage)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // A plugin may emit arbitrary data on stderr, including secrets.
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            let root =
                std::env::var_os("SystemRoot").context("缺少系统目录 / Missing SystemRoot")?;
            command
                .env("SystemRoot", &root)
                .env("PATH", Path::new(&root).join("System32"))
                .env("USERPROFILE", storage)
                .env("TEMP", storage)
                .env("TMP", storage);
        }
        #[cfg(unix)]
        command
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", storage)
            .env("LANG", "en_US.UTF-8");
        Ok(command)
    }

    pub(super) fn open_terminal(
        &mut self,
        executable: &Path,
        storage: &Path,
        command: &str,
        cols: u16,
        rows: u16,
        binding: Option<u64>,
    ) -> Result<terminal::Stream> {
        ensure!(!self.exited(), "插件已停止 / Plugin stopped");
        self.terminals.retain(|lease| lease.strong_count() != 0);
        ensure!(
            self.terminals.len() < 8,
            "每个插件最多 8 个终端 / Terminal limit reached"
        );
        ensure!(cols > 0 && rows > 0, "Invalid terminal dimensions");
        let mut cmd = Self::command(executable, storage)?;
        if let Some(binding) = binding {
            cmd.env("CLIM_PROJECT_BINDING", binding.to_string());
        }
        cmd.args(["--clim-terminal-v1", command])
            .arg(cols.to_string())
            .arg(rows.to_string());
        let (stream, lease) = terminal::Stream::start(&mut cmd)?;
        self.terminals.push(lease);
        ensure!(!self.exited(), "插件已停止 / Plugin stopped");
        Ok(stream)
    }

    pub(super) fn open_remote_terminal(
        &mut self,
        req: remote_terminal::TerminalOpenReq,
    ) -> Result<(
        remote_terminal::RemoteStream,
        remote_terminal::TerminalOpenResp,
    )> {
        ensure!(!self.exited(), "插件已停止 / Plugin stopped");
        self.remote_terminals
            .retain(|lease| lease.strong_count() != 0);
        ensure!(
            self.remote_terminals.len() < remote_terminal::MAX_REMOTE_TERMINALS,
            "每个插件最多 24 个远程终端 / Remote terminal limit reached"
        );
        let bridge = self
            .bridge
            .as_ref()
            .context("插件未启用远程桥接通道 / Plugin bridge not available")?
            .clone();
        let (stream, lease, resp) = remote_terminal::RemoteStream::open(&bridge, req)?;
        self.remote_terminals.push(lease);
        ensure!(!self.exited(), "插件已停止 / Plugin stopped");
        Ok((stream, resp))
    }

    pub(super) fn bridge(&self) -> Option<&bridge::Bridge> {
        self.bridge.as_ref()
    }

    fn detach_terminals(&mut self) {
        for lease in &self.terminals {
            if let Some(writer) = lease.upgrade() {
                writer.close(false);
            }
        }
        for lease in &self.remote_terminals {
            if let Some(writer) = lease.upgrade() {
                writer.close(false);
            }
        }
        if let Some(bridge) = self.bridge.take() {
            bridge.close();
        }
    }

    #[cfg(test)]
    pub(super) fn start(
        executable: &Path,
        storage: &Path,
        id: &str,
        version: &str,
    ) -> Result<Self> {
        Self::start_with_bridge(executable, storage, id, version, false)
    }

    pub(super) fn start_with_bridge(
        executable: &Path,
        storage: &Path,
        id: &str,
        version: &str,
        enable_bridge: bool,
    ) -> Result<Self> {
        let mut command = Self::command(executable, storage)?;
        let bridge_accept = if enable_bridge {
            let listener = bridge::Bridge::prepare(storage)?;
            command
                .env(bridge::ENV_ENDPOINT, listener.endpoint())
                .env(bridge::ENV_TOKEN, listener.token_hex());
            Some(listener)
        } else {
            None
        };
        let (child, group) =
            Group::spawn(&mut command).context("无法启动插件进程 / Plugin launch failed")?;
        let accept_rx = if let Some(listener) = bridge_accept {
            let (tx, rx) = sync_channel(1);
            thread::Builder::new()
                .name("plugin-bridge-init".into())
                .spawn(move || {
                    let _ = tx.send(listener.accept(START_TIMEOUT));
                })?;
            Some(rx)
        } else {
            None
        };
        let (requests, outbound) = sync_channel::<Vec<u8>>(1);
        let (inbound, responses) = sync_channel(1);
        // Own the process before any fallible setup so every early return kills and reaps it.
        let mut process = Self {
            child,
            group: Some(group),
            requests: Some(requests),
            responses,
            serial: 0,
            last_response: Instant::now(),
            last_activity: None,
            event_cursor: 0,
            terminals: Vec::new(),
            remote_terminals: Vec::new(),
            bridge: None,
            panel: None,
            dashboard: false,
        };
        let mut input = process
            .child
            .stdin
            .take()
            .context("插件输入不可用 / Missing plugin stdin")?;
        let mut output = BufReader::new(
            process
                .child
                .stdout
                .take()
                .context("插件输出不可用 / Missing plugin stdout")?,
        );
        // A wedged child must not block timeout handling even when its stdin pipe fills.
        thread::Builder::new()
            .name("plugin-input".into())
            .spawn(move || {
                while let Ok(frame) = outbound.recv() {
                    if input.write_all(&frame).is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("plugin-output".into())
            .spawn(move || {
                while let Some(response) = read_response(&mut output) {
                    if inbound.try_send(response).is_err() {
                        break;
                    }
                }
            })?;

        let identity = json!({"apiVersion":1, "id":id, "version":version});
        let result = process.call("initialize", &identity, START_TIMEOUT)?;
        ensure!(
            result == identity,
            "插件身份、版本或协议版本不匹配 / Plugin identity or API version mismatch"
        );
        if let Some(rx) = accept_rx {
            let bridge = rx
                .recv_timeout(START_TIMEOUT)
                .context("插件桥接通道握手超时 / Plugin bridge handshake timed out")??;
            process.bridge = Some(bridge);
        }
        ensure!(
            !process.exited(),
            "插件在初始化后断开 / Plugin disconnected during initialization"
        );
        Ok(process)
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn exited(&mut self) -> bool {
        if self.group.is_none() {
            return true;
        }
        // No call is in flight: a frame here is unsolicited (v1 cannot resynchronize).
        if !matches!(self.child.try_wait(), Ok(None))
            || !matches!(self.responses.try_recv(), Err(TryRecvError::Empty))
        {
            self.detach_terminals();
            self.requests.take();
            self.group.take();
            return true;
        }
        false
    }

    fn call(&mut self, method: &str, params: &Value, timeout: Duration) -> Result<Value> {
        ensure!(
            !self.exited(),
            "插件进程已退出或通信中断 / Plugin exited or disconnected"
        );
        self.serial += 1;
        let request = json!({
            "jsonrpc":"2.0", "id":self.serial, "method":method, "params":params
        });
        let mut frame = serde_json::to_vec(&request)?;
        frame.push(b'\n');
        ensure!(
            frame.len() <= MAX_FRAME,
            "插件请求过长 / Plugin request too large"
        );
        self.requests
            .as_ref()
            .context("插件已停止 / Plugin stopped")?
            .try_send(frame)
            .map_err(|_| anyhow::anyhow!("无法发送插件请求 / Plugin request failed"))?;
        let reply = self.responses.recv_timeout(timeout).context(Unresponsive)?;
        ensure!(
            reply.jsonrpc == "2.0" && reply.id == self.serial,
            "插件响应序号或协议错误 / Invalid RPC version or sequence"
        );
        self.last_response = Instant::now();
        Ok(reply.result)
    }

    pub(super) fn show_panel(&mut self, project: Option<u64>, spec: &super::services::PanelSpec) {
        use super::services::Control;
        let mut grant = PanelGrant {
            busy: spec.live.as_ref().is_some_and(|live| live.busy),
            poll: spec.live.as_ref().and_then(|live| live.poll.clone()),
            project,
            confirmed: spec
                .actions
                .iter()
                .filter(|a| a.confirm && !a.paste)
                .map(|a| a.id.clone())
                .collect(),
            choices: spec
                .actions
                .iter()
                .map(|a| (a.id.clone(), a.paste))
                .collect(),
            options: Default::default(),
        };
        if let Some(live) = &spec.live {
            if let Some(id) = &live.poll {
                grant.choices.push((id.clone(), false));
            }
            for c in &live.controls {
                match c {
                    Control::Section { .. } => {}
                    Control::Toggle { id, .. } => grant.choices.push((id.clone(), false)),
                    Control::Input { id, .. } | Control::Path { id, .. } => {
                        grant.choices.push((id.clone(), true))
                    }
                    Control::Choice { id, options, .. } => {
                        grant.choices.push((id.clone(), true));
                        grant.options.insert(
                            id.clone(),
                            options.iter().map(|o| o.value.clone()).collect(),
                        );
                    }
                }
            }
        }
        // An in-flight inline operation only grants its read-only status poll.
        if spec.live.as_ref().is_some_and(|live| live.busy) {
            grant.confirmed.clear();
            grant.options.clear();
            grant
                .choices
                .retain(|(id, _)| Some(id) == grant.poll.as_ref());
        }
        self.panel = Some(grant);
    }

    pub(super) fn confirmed_button(&self, action: &str) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|p| p.confirmed.iter().any(|id| id == action))
    }

    pub(super) fn check_action(
        &mut self,
        project: Option<u64>,
        action: &str,
        text: Option<&str>,
    ) -> Result<bool> {
        let panel = self.panel.take();
        let valid = panel.as_ref().is_some_and(|grant| {
            grant.project == project
                && grant
                    .options
                    .get(action)
                    .is_none_or(|options| options.iter().any(|v| Some(v.as_str()) == text))
                && grant
                    .choices
                    .iter()
                    .any(|(id, paste)| id == action && *paste == text.is_some())
        });
        ensure!(
            valid && text.is_none_or(|s| super::contributions::label(s, 4096)),
            "面板已过期 / Stale panel action"
        );
        Ok(panel.is_some_and(|grant| grant.poll.as_deref() == Some(action)))
    }

    pub(super) fn invoke(
        &mut self,
        method: &str,
        mut params: Value,
        binding: Option<u64>,
    ) -> Result<Value> {
        self.panel = None;
        if let Some(binding) = binding {
            params["binding"] = json!(binding);
        }
        // One dashboard response can aggregate several independently timed requests.
        let slow = self.dashboard
            || method == "componentResult"
            || params.get("exchange").is_some()
            || params.get("component").is_some();
        self.call(
            method,
            &params,
            if params["component"] == true
                && matches!(
                    params["action"].as_str(),
                    Some("component.install" | "component.update")
                )
            {
                // A native plugin may download its own HTTPS artifact before staging it.
                Duration::from_secs(320)
            } else if method == "releaseFile"
                || (matches!(
                    params["action"].as_str(),
                    Some("component.uninstall" | "component.stop")
                ) && params["component"] == true)
            {
                // Bounded extraction, stopping and Windows uninstall can exceed a normal panel RPC.
                Duration::from_secs(100)
            } else if slow {
                Duration::from_secs(20)
            } else {
                START_TIMEOUT
            },
        )
    }

    pub(super) fn sync_context(&mut self, context: &Value) -> Result<()> {
        let result = self.call("hostContext", context, PING_TIMEOUT)?;
        self.dashboard = context["available"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|c| c == super::capabilities::DASHBOARD));
        ensure!(
            result.is_null(),
            "宿主能力协商失败 / Host context not acknowledged"
        );
        Ok(())
    }

    pub(super) fn activity(&mut self, state: Option<&'static str>) -> Result<()> {
        if self.last_activity == state {
            return Ok(());
        }
        // Clear an old indicator once when the user opts out. Non-subscribers
        // never receive this extension, including older v1 plugins.
        let value = self.call(
            "agentActivity",
            &json!({"state":state.unwrap_or("idle")}),
            PING_TIMEOUT,
        )?;
        ensure!(value.is_null(), "无效状态响应 / Invalid activity response");
        self.last_activity = state;
        Ok(())
    }

    pub(super) fn events(
        &mut self,
        id: &str,
        state: &str,
        journal: &super::events::Journal,
    ) -> Result<()> {
        if let Some(batch) = journal.pending(id, self.pid(), self.event_cursor) {
            let value = self.call(
                "agentEvents",
                &json!({"state":state,"events":batch.events,"dropped":batch.dropped}),
                PING_TIMEOUT,
            )?;
            ensure!(value.is_null(), "插件未确认事件 / Events not acknowledged");
            self.event_cursor = journal.cursor();
        }
        Ok(())
    }

    pub(super) fn ping(&mut self) -> Result<()> {
        let result = self
            .call("ping", &json!({}), PING_TIMEOUT)
            .and_then(|value| {
                ensure!(value == "pong", "插件未正确响应 / Invalid ping response");
                Ok(())
            });
        if result.is_err() {
            let _ = self.terminate();
        }
        result.map_err(|_| anyhow::Error::msg(Unresponsive))
    }

    pub(super) fn probe_due(&self) -> Option<Instant> {
        // Never interrupt a busy panel or detach a terminal for a background probe.
        (!self.in_progress()
            && !self.has_terminals()
            && self.last_response.elapsed() >= Duration::from_secs(10))
        .then_some(self.last_response)
    }

    pub(super) fn in_progress(&self) -> bool {
        self.panel.as_ref().is_some_and(|grant| grant.busy)
    }

    pub(super) fn has_terminals(&self) -> bool {
        self.terminals.iter().any(|lease| lease.strong_count() != 0)
            || self
                .remote_terminals
                .iter()
                .any(|lease| lease.strong_count() != 0)
    }

    pub(super) fn stop(&mut self) -> Result<()> {
        self.detach_terminals();
        let deadline = Instant::now() + STOP_TIMEOUT;
        if matches!(
            self.call("shutdown", &json!({}), STOP_TIMEOUT),
            Ok(Value::Null)
        ) {
            while Instant::now() < deadline && self.child.try_wait()?.is_none() {
                thread::sleep(Duration::from_millis(10));
            }
        }
        self.terminate()?;
        // Uninstall can immediately follow a successful stop. On Windows the
        // executable must no longer be held by any terminal child at that point.
        let until = deadline + STOP_TIMEOUT;
        while self.has_terminals() {
            ensure!(
                Instant::now() < until,
                "插件终端仍在退出 / Terminal process is still exiting"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn terminate(&mut self) -> Result<()> {
        self.detach_terminals();
        // Also reap helpers if the primary process exited without waiting for them.
        self.requests.take();
        self.group.take();
        if self.child.try_wait()?.is_none() {
            // The job / process group may have killed this child between try_wait and kill.
            if let Err(err) = self.child.kill()
                && self.child.try_wait()?.is_none()
            {
                return Err(err.into());
            }
            self.child.wait()?;
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}
