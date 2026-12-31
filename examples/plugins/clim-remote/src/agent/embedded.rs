//! Embedded auto-started Agent manager for the desktop plugin.
//!
//! Runs `AgentState` + local admin IPC + a hot-rebindable TLS 1.3 listener in
//! the background without requiring any CLI invocation. Rebinding IP/port only
//! swaps the `TcpListener`; active PTY sessions stay alive untouched.
use super::{
    AgentState, admin_ipc, devices::PasswordMode, projects::host::HostTree, serve_listener_until,
};
use crate::{net_if, tls::write_secret_file, wire::PairUri};
use anyhow::{Context, Result, bail};
use clim_plugin_sdk::bridge::RpcError;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, runtime::Runtime, sync::watch};

pub const DEFAULT_PORT: u16 = 7420;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPrefs {
    pub bind_ip: String,
    pub port: u16,
    #[serde(default)]
    pub password_mode: PasswordMode,
    #[serde(default)]
    pub fixed_password: Option<String>,
    #[serde(default)]
    pub incoming_read_only: bool,
}

#[derive(Clone, Debug)]
pub struct ControlledDeviceInfo {
    pub id: String,
    /// 显示用的名字：有备注名时是备注名。
    pub name: String,
    /// 对方上报的电脑名。
    pub device_name: String,
    pub last_seen_ms: i64,
    pub read_only: bool,
    pub online: bool,
    pub ip: Option<String>,
}

impl Default for AgentPrefs {
    fn default() -> Self {
        Self {
            bind_ip: net_if::default_bind_ip().to_string(),
            port: DEFAULT_PORT,
            password_mode: PasswordMode::Temp,
            fixed_password: None,
            incoming_read_only: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EmbeddedStatus {
    pub running: bool,
    pub bind_ip: IpAddr,
    pub port: u16,
    pub endpoint: String,
    pub password_mode: PasswordMode,
    pub password: String,
    pub project_count: usize,
    pub device_count: usize,
    pub last_error: Option<String>,
}

struct Inner {
    prefs_file: PathBuf,
    prefs: AgentPrefs,
    state: Arc<AgentState>,
    listener_stop: Option<watch::Sender<bool>>,
    last_error: Option<String>,
    rt: Arc<Runtime>,
}

#[derive(Clone)]
pub struct EmbeddedAgent {
    inner: Arc<Mutex<Inner>>,
}

impl EmbeddedAgent {
    pub fn start_auto(data_dir: &Path) -> Result<Self> {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        let prefs_file = data_dir.join("agent_prefs.json");
        let mut prefs = if prefs_file.exists() {
            serde_json::from_slice::<AgentPrefs>(&fs::read(&prefs_file)?).unwrap_or_default()
        } else {
            AgentPrefs::default()
        };
        if prefs.port == 0 {
            prefs.port = DEFAULT_PORT;
        }
        let mut bind_ip: IpAddr = prefs
            .bind_ip
            .parse()
            .unwrap_or_else(|_| net_if::default_bind_ip());
        // Never allow implicit 0.0.0.0 / :: wildcard bind on auto-start.
        if bind_ip.is_unspecified() {
            bind_ip = net_if::default_bind_ip();
            prefs.bind_ip = bind_ip.to_string();
        }
        let initial_addr = SocketAddr::new(bind_ip, prefs.port);
        let state = AgentState::load(data_dir, initial_addr)?;
        state
            .desktop
            .store(true, std::sync::atomic::Ordering::Release);
        state.default_read_only.store(
            prefs.incoming_read_only,
            std::sync::atomic::Ordering::Release,
        );

        // Initialize access password (temp random 8-digit or saved fixed password).
        {
            let mut pm = state.pairing.lock().unwrap_or_else(|e| e.into_inner());
            let fixed_ok = match (prefs.password_mode, prefs.fixed_password.as_deref()) {
                (PasswordMode::Fixed, Some(fixed)) => {
                    pm.set_fixed_password(fixed.to_owned()).is_ok()
                }
                _ => false,
            };
            if !fixed_ok {
                prefs.password_mode = PasswordMode::Temp;
                pm.refresh_temp_password();
            }
        }

        // Start local admin IPC so `--agent projects/pair/devices/sessions/hooks` CLI works seamlessly.
        if let Ok(admin_ep) = admin_ipc::endpoint_for_data_dir(data_dir) {
            let admin_state = state.clone();
            let admin_dir = data_dir.to_path_buf();
            let _ = std::thread::Builder::new()
                .name("embedded-agent-admin".into())
                .spawn(move || {
                    let _ = admin_ipc::serve(&admin_dir, &admin_ep, move |req| {
                        admin_state.handle_admin(req)
                    });
                });
        }

        let agent = Self {
            inner: Arc::new(Mutex::new(Inner {
                prefs_file,
                prefs,
                state,
                listener_stop: None,
                last_error: None,
                rt,
            })),
        };
        let _ = agent.start_listener();
        Ok(agent)
    }

    fn save_prefs(inner: &Inner) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&inner.prefs) {
            let _ = write_secret_file(&inner.prefs_file, &bytes);
        }
    }

    pub fn start_listener(&self) -> Result<SocketAddr> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.listener_stop.is_some() {
            return Ok(inner.state.bind_addr());
        }
        let ip: IpAddr = inner
            .prefs
            .bind_ip
            .parse()
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let port = inner.prefs.port;
        match bind_on_runtime(&inner.rt, ip, port) {
            Ok((listener, actual)) => {
                inner.state.set_bind_addr(actual);
                let (stop_tx, stop_rx) = watch::channel(false);
                let st = inner.state.clone();
                inner.rt.spawn(async move {
                    let _ = serve_listener_until(st, listener, stop_rx).await;
                });
                inner.listener_stop = Some(stop_tx);
                inner.last_error = None;
                Self::save_prefs(&inner);
                Ok(actual)
            }
            Err(err) => {
                inner.last_error = Some(format!("{err:#}"));
                Err(err)
            }
        }
    }

    pub fn stop_listener(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = inner.listener_stop.take() {
            tx.send_replace(true);
        }
        inner.last_error = None;
    }

    /// Hot-rebind the TLS 1.3 listener to a new IP/port without dropping active PTYs.
    pub fn rebind(&self, ip: IpAddr, port: u16) -> Result<SocketAddr> {
        if ip.is_unspecified() {
            bail!("Refusing wildcard bind address; choose a specific interface IP");
        }
        if port == 0 {
            bail!("Port must be between 1 and 65535");
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Bind new listener first; if it fails (e.g. port in use), keep old listener running!
        let (listener, actual) = match bind_on_runtime(&inner.rt, ip, port) {
            Ok(pair) => pair,
            Err(err) => {
                inner.last_error = Some(format!("{err:#}"));
                return Err(err);
            }
        };
        if let Some(old_tx) = inner.listener_stop.take() {
            old_tx.send_replace(true);
        }
        inner.prefs.bind_ip = actual.ip().to_string();
        inner.prefs.port = actual.port();
        inner.state.set_bind_addr(actual);
        let (stop_tx, stop_rx) = watch::channel(false);
        let st = inner.state.clone();
        inner.rt.spawn(async move {
            let _ = serve_listener_until(st, listener, stop_rx).await;
        });
        inner.listener_stop = Some(stop_tx);
        inner.last_error = None;
        Self::save_prefs(&inner);
        Ok(actual)
    }

    pub fn refresh_password(&self) -> String {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let code = inner
            .state
            .pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .refresh_temp_password();
        inner.prefs.password_mode = PasswordMode::Temp;
        Self::save_prefs(&inner);
        code
    }

    pub fn set_password_mode(&self, mode: PasswordMode) -> String {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prefs.password_mode = mode;
        let saved_fixed = inner.prefs.fixed_password.clone();
        let (pw, new_fixed) = {
            let mut pm = inner
                .state
                .pairing
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match mode {
                PasswordMode::Fixed => {
                    if let Some(saved) = saved_fixed
                        && pm.set_fixed_password(saved.clone()).is_ok()
                    {
                        (saved, None)
                    } else {
                        let initial = pm.refresh_temp_password();
                        let _ = pm.set_fixed_password(initial.clone());
                        (initial.clone(), Some(initial))
                    }
                }
                PasswordMode::Temp => (pm.refresh_temp_password(), None),
            }
        };
        if let Some(f) = new_fixed {
            inner.prefs.fixed_password = Some(f);
        }
        Self::save_prefs(&inner);
        pw
    }

    pub fn set_fixed_password(&self, password: &str) -> Result<String> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .state
            .pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_fixed_password(password.to_owned())
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        let trimmed = password.trim().to_owned();
        inner.prefs.password_mode = PasswordMode::Fixed;
        inner.prefs.fixed_password = Some(trimmed.clone());
        Self::save_prefs(&inner);
        Ok(trimmed)
    }

    pub fn add_projects_with_meta(&self, rows: &[clim_plugin_sdk::ProjectRef]) -> usize {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut store = inner
            .state
            .projects
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut shared = Vec::with_capacity(rows.len());
        for r in rows {
            if r.path.is_empty() {
                continue;
            }
            let opt_name = (!r.name.is_empty()).then(|| r.name.clone());
            if let Ok(project) = store.add_with_meta(
                Path::new(&r.path),
                opt_name,
                Some(r.id),
                r.group.clone(),
                r.tool.clone(),
                r.icon.clone(),
                r.color,
                false,
            ) {
                shared.push(project.id);
            }
        }
        // 顺序和外观只影响对端显示，写入失败不算共享失败。
        let _ = store.follow_host(rows);
        drop(store);
        inner.state.announce_projects();
        shared.len()
    }

    pub fn state(&self) -> Arc<AgentState> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.state.clone()
    }

    /// 本机项目树变化后更新已共享的部分，有变化才通知已连接的设备。
    pub fn follow_tree(&self, tree: &HostTree, asked: &[u64]) -> Result<bool, RpcError> {
        let state = self.state();
        let changed = state
            .projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .follow_tree(tree, asked)?;
        if changed {
            state.announce_projects();
        }
        Ok(changed)
    }

    pub fn bound_project_ids(&self) -> Vec<u64> {
        let state = self.state();
        let store = state.projects.lock().unwrap_or_else(|e| e.into_inner());
        store.bound_projects()
    }

    pub fn bound_folder_ids(&self) -> Vec<u64> {
        let state = self.state();
        let store = state.projects.lock().unwrap_or_else(|e| e.into_inner());
        store.bound_folders()
    }

    pub fn clear_projects(&self) -> Result<usize> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let removed = inner
            .state
            .projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear()?;
        inner.state.announce_projects();
        Ok(removed)
    }

    pub fn incoming_read_only(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prefs.incoming_read_only
    }

    pub fn set_incoming_read_only(&self, read_only: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.prefs.incoming_read_only = read_only;
        inner
            .state
            .default_read_only
            .store(read_only, std::sync::atomic::Ordering::Release);
        if read_only {
            let ids: Vec<String> = inner
                .state
                .devices
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .list()
                .iter()
                .map(|d| d.id.clone())
                .collect();
            let mut devs = inner
                .state
                .devices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for id in ids {
                devs.kick_connections(&id);
            }
        }
        Self::save_prefs(&inner);
    }

    pub fn controlled_devices(&self) -> Vec<ControlledDeviceInfo> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let store = inner
            .state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<ControlledDeviceInfo> = store
            .list()
            .iter()
            .map(|d| ControlledDeviceInfo {
                id: d.id.clone(),
                name: d.display_name().to_owned(),
                device_name: d.name.clone(),
                last_seen_ms: d.last_seen_ms,
                read_only: d.read_only,
                online: store.is_online(&d.id),
                ip: d.last_ip.clone(),
            })
            .collect();
        list.sort_by(|a, b| {
            b.online
                .cmp(&a.online)
                .then(b.last_seen_ms.cmp(&a.last_seen_ms))
        });
        list
    }

    pub fn set_device_read_only(&self, device_id: &str, read_only: bool) -> Result<bool> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ok = inner
            .state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_read_only(device_id, read_only)?;
        Ok(ok)
    }

    pub fn rename_device(&self, device_id: &str, alias: &str) -> Result<bool> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ok = inner
            .state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_alias(device_id, alias)?;
        Ok(ok)
    }

    pub fn revoke_device(&self, device_id: &str) -> Result<bool> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ok = inner
            .state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .revoke(device_id)?;
        Ok(ok)
    }

    pub fn pair_uri(&self) -> Result<(String, String, u64)> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ch = inner
            .state
            .pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .start(Duration::from_secs(120))
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        let addr = inner.state.bind_addr();
        let uri = PairUri {
            addr: addr.to_string(),
            fingerprint_hex: inner.state.identity.fingerprint_hex(),
            code: ch.code.clone(),
        };
        Ok((uri.format(), ch.code, ch.expires_at_ms as u64))
    }

    pub fn status(&self) -> EmbeddedStatus {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let running = inner.listener_stop.is_some();
        let bind_addr = inner.state.bind_addr();
        let (mode, password) = inner
            .state
            .pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current_password()
            .map(|(m, p)| (m, p.to_owned()))
            .unwrap_or((inner.prefs.password_mode, String::new()));
        let project_count = inner
            .state
            .projects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list()
            .len();
        let device_count = inner
            .state
            .devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list()
            .len();
        EmbeddedStatus {
            running,
            bind_ip: bind_addr.ip(),
            port: bind_addr.port(),
            endpoint: bind_addr.to_string(),
            password_mode: mode,
            password,
            project_count,
            device_count,
            last_error: inner.last_error.clone(),
        }
    }
}

fn bind_on_runtime(rt: &Runtime, ip: IpAddr, port: u16) -> Result<(TcpListener, SocketAddr)> {
    let target = SocketAddr::new(ip, port);
    rt.block_on(async move {
        let listener = TcpListener::bind(target)
            .await
            .with_context(|| format!("cannot bind {target}"))?;
        let actual = listener.local_addr()?;
        Ok((listener, actual))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_agent_auto_starts_rebinds_and_updates_password() {
        let dir = tempfile::tempdir().unwrap();
        let agent = EmbeddedAgent::start_auto(dir.path()).unwrap();
        // Bind to an ephemeral loopback port to avoid interfering with any running instance.
        let ep1 = agent
            .rebind(IpAddr::V4(Ipv4Addr::LOCALHOST), probe_free_port())
            .unwrap();
        let st1 = agent.status();
        assert!(st1.running);
        assert_eq!(st1.endpoint, ep1.to_string());
        assert_eq!(st1.password.len(), 8);

        // Hot rebind to a second free port succeeds and updates endpoint.
        let ep2 = agent
            .rebind(IpAddr::V4(Ipv4Addr::LOCALHOST), probe_free_port())
            .unwrap();
        assert_ne!(ep1.port(), ep2.port());
        assert_eq!(agent.status().endpoint, ep2.to_string());

        // Reject wildcard 0.0.0.0 rebind.
        assert!(
            agent
                .rebind(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 7420)
                .is_err()
        );

        // Password refresh & fixed mode persist properly.
        let old = agent.status().password;
        let new_temp = agent.refresh_password();
        assert_ne!(old, new_temp);
        let fixed = agent.set_fixed_password("lan-secret-123").unwrap();
        assert_eq!(fixed, "lan-secret-123");
        assert_eq!(agent.status().password_mode, PasswordMode::Fixed);
        assert_eq!(agent.status().password, "lan-secret-123");

        agent.stop_listener();
        assert!(!agent.status().running);
    }

    #[test]
    fn sharing_and_clearing_projects_notify_connected_devices_once() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = AgentPrefs {
            bind_ip: Ipv4Addr::LOCALHOST.to_string(),
            port: probe_free_port(),
            ..AgentPrefs::default()
        };
        fs::write(
            dir.path().join("agent_prefs.json"),
            serde_json::to_vec(&prefs).unwrap(),
        )
        .unwrap();
        let agent = EmbeddedAgent::start_auto(dir.path()).unwrap();
        let mut events = agent.inner.lock().unwrap().state.hooks_tx.subscribe();
        let work = tempfile::tempdir().unwrap();
        let row = |id: u64, name: &str, group: &str| clim_plugin_sdk::ProjectRef {
            id,
            name: name.into(),
            path: work.path().display().to_string(),
            group: vec![group.into()],
            tool: None,
            icon: None,
            color: None,
        };
        let mut names = |event: &str| {
            let sent = events.try_recv().unwrap();
            assert_eq!(sent.event, event);
            assert!(events.try_recv().is_err());
            let rows = sent.data["projects"].as_array().unwrap().clone();
            rows.iter()
                .map(|p| format!("{}/{}", p["group"][0], p["name"]).replace('"', ""))
                .collect::<Vec<_>>()
        };
        let changed = crate::wire::PROJECTS_CHANGED;
        assert_eq!(agent.add_projects_with_meta(&[row(1, "old", "")]), 1);
        assert_eq!(names(changed), ["null/old"]);
        // 重新共享补上文件夹，并按本机项目树的顺序排列。
        let rows = [row(2, "api", "Work"), row(1, "old", "Work")];
        assert_eq!(agent.add_projects_with_meta(&rows), 2);
        assert_eq!(names(changed), ["Work/api", "Work/old"]);
        // 本机移动、改名、换顺序后自动跟上；没有共享的项目不会因此出现。
        let moved = serde_json::json!({ "projects": [
            { "id": 1, "name": "renamed", "group": ["Home"] },
            { "id": 2, "name": "api", "group": ["Work"] },
            { "id": 3, "name": "private", "group": ["Work"] },
        ] });
        let moved = HostTree::parse(&moved).unwrap();
        assert!(agent.follow_tree(&moved, &[]).unwrap());
        assert_eq!(names(changed), ["Home/renamed", "Work/api"]);
        assert!(!agent.follow_tree(&moved, &[]).unwrap());
        assert!(agent.inner.lock().unwrap().state.hooks_tx.is_empty());
        assert_eq!(agent.clear_projects().unwrap(), 2);
        assert!(names(changed).is_empty());
        agent.stop_listener();
    }

    fn probe_free_port() -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }
}
