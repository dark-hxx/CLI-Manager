//! Runtime-only remote workspace state (`RemoteRegistry`), tab metadata,
//! and bounded in-memory JSONL log ring buffer (`RemoteLogBuffer`).
//!
//! 远程主机和项目不写入本机 `workspace.json`。文件与 Git 只通过 [`place::Place`] 的虚拟路径
//! 走远程调用；虚拟路径在本机文件系统里不存在，漏判时也不会碰到本机磁盘。
#![allow(dead_code)]

pub(crate) mod events;
pub(crate) mod link;
pub(crate) mod place;
mod project_write;
pub(crate) mod scope;

use crate::{model::Tool, plugins::remote_terminal::RemoteProcessState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, RwLock},
};

pub(crate) const MAX_HOSTS_PER_PLUGIN: usize = 64;
pub(crate) const MAX_PROJECTS_PER_HOST: usize = 512;
const MAX_FOLDER_DEPTH: usize = 32;
pub(crate) const REMOTE_LOG_MAX_BYTES: usize = 12 * 1024 * 1024;
pub(crate) const REMOTE_IMAGE_MAX_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const REMOTE_IMAGE_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const LOG_FLAG_RESET: u8 = 0x01;
const LOG_FLAG_TRUNCATED: u8 = 0x02;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteHookSignal {
    pub host_id: String,
    pub session_id: String,
    pub tool: String,
    pub kind: String,
    #[serde(default, alias = "parent")]
    pub native_parent: String,
    #[serde(default)]
    pub switched: bool,
    #[serde(default)]
    pub sent_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParsedLogFrame<'a> {
    pub flags: u8,
    pub file_id: u64,
    pub offset: u64,
    pub reset_parent: Option<&'a str>,
    pub lines: &'a [u8],
}

pub(crate) fn parse_log_frame(raw: &[u8]) -> Option<ParsedLogFrame<'_>> {
    if raw.len() < 17 {
        return None;
    }
    let flags = raw[0];
    let file_id = u64::from_be_bytes(raw[1..9].try_into().ok()?);
    let offset = u64::from_be_bytes(raw[9..17].try_into().ok()?);
    let mut rest = &raw[17..];
    let reset_parent = if flags & LOG_FLAG_RESET != 0 {
        if rest.len() < 2 {
            return None;
        }
        let plen = u16::from_be_bytes(rest[..2].try_into().ok()?) as usize;
        rest = &rest[2..];
        if rest.len() < plen {
            return None;
        }
        let parent = std::str::from_utf8(&rest[..plen]).ok()?;
        rest = &rest[plen..];
        Some(parent)
    } else {
        None
    };
    Some(ParsedLogFrame {
        flags,
        file_id,
        offset,
        reset_parent,
        lines: rest,
    })
}

/// Strictly in-memory FIFO cache for remote transcript images (max 20 MiB/image, 64 MiB total).
#[derive(Default)]
pub(crate) struct RemoteImageCache {
    total_bytes: usize,
    entries: std::collections::VecDeque<(String, std::sync::Arc<[u8]>)>,
    pending: HashSet<String>,
    failed: HashSet<String>,
}

impl RemoteImageCache {
    pub(crate) fn get(&self, key: &str) -> Option<std::sync::Arc<[u8]>> {
        self.entries
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, bytes)| bytes.clone())
    }

    pub(crate) fn is_pending_or_failed(&self, key: &str) -> bool {
        self.pending.contains(key) || self.failed.contains(key)
    }

    pub(crate) fn mark_pending(&mut self, key: String) -> bool {
        if self.failed.contains(&key) || self.get(&key).is_some() {
            return false;
        }
        self.pending.insert(key)
    }

    pub(crate) fn finish_err(&mut self, key: &str) {
        self.pending.remove(key);
        if self.failed.len() < 1024 {
            self.failed.insert(key.to_owned());
        }
    }

    pub(crate) fn finish_ok(
        &mut self,
        key: String,
        bytes: Vec<u8>,
    ) -> Option<std::sync::Arc<[u8]>> {
        self.pending.remove(&key);
        if bytes.is_empty() || bytes.len() > REMOTE_IMAGE_MAX_BYTES {
            self.finish_err(&key);
            return None;
        }
        self.failed.remove(&key);
        self.insert(key, bytes)
    }

    pub(crate) fn insert(&mut self, key: String, bytes: Vec<u8>) -> Option<std::sync::Arc<[u8]>> {
        if bytes.len() > REMOTE_IMAGE_MAX_BYTES {
            return None;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            if let Some((_, old)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old.len());
            }
        }
        while self.total_bytes + bytes.len() > REMOTE_IMAGE_CACHE_MAX_BYTES {
            let Some((_, old)) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(old.len());
        }
        let arc: std::sync::Arc<[u8]> = bytes.into();
        self.total_bytes += arc.len();
        self.entries.push_back((key, arc.clone()));
        Some(arc)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteOs {
    Linux,
    Macos,
    Windows,
    Other,
}

impl RemoteOs {
    pub(crate) fn badge(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Macos => "macOS",
            Self::Windows => "Win",
            Self::Other => "OS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RemoteHostState {
    Offline,
    Connecting,
    Online,
    AuthRevoked,
    Incompatible,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteHost {
    pub host_id: String,
    pub label: String,
    pub endpoint_hint: String,
    pub state: RemoteHostState,
    pub os: RemoteOs,
    /// Linux 发行版编号，如 `ubuntu`；其他系统或旧版对端为空。
    #[serde(default)]
    pub distro: Option<String>,
    pub arch: String,
    pub fingerprint_short: String,
    #[serde(default)]
    pub error: Option<String>,
    /// 对方支持的能力，如 `files.v1`；旧版对端为空。
    #[serde(default)]
    pub features: Vec<String>,
    /// 本机只能观看：对方限制了这台设备，或本机把它设成了「仅观看」。
    #[serde(default)]
    pub read_only: bool,
}

impl RemoteHost {
    pub(crate) fn supports(&self, feature: &str) -> bool {
        self.state == RemoteHostState::Online && self.features.iter().any(|f| f == feature)
    }

    /// 系统名称、图标和品牌色。没有品牌色的跟随文字颜色，认不出的系统没有图标。
    pub(crate) fn system(&self) -> (&'static str, Option<(&'static str, Option<u32>)>) {
        let (name, icon, color) = match (self.os, self.distro.as_deref()) {
            (RemoteOs::Windows, _) => (self.os.badge(), "os/windows", Some(0x0078d4)),
            (RemoteOs::Macos, _) => (self.os.badge(), "os/apple", None),
            (RemoteOs::Linux, Some("ubuntu")) => ("Ubuntu", "os/ubuntu", Some(0xe95420)),
            (RemoteOs::Linux, Some("deepin")) => ("deepin", "os/deepin", Some(0x007cff)),
            (RemoteOs::Linux, Some("debian")) => ("Debian", "os/debian", Some(0xd70a53)),
            (RemoteOs::Linux, Some("fedora")) => ("Fedora", "os/fedora", Some(0x51a2da)),
            (RemoteOs::Linux, Some("arch")) => ("Arch", "os/archlinux", Some(0x1793d1)),
            (RemoteOs::Linux, _) => (self.os.badge(), "os/linux", None),
            (RemoteOs::Other, _) => return (self.os.badge(), None),
        };
        (name, Some((icon, color)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteTool {
    pub id: String,
    pub label: String,
    pub is_cli: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSessionSummary {
    pub session_id: String,
    pub remote_project_id: String,
    pub tool: String,
    pub role: String,
    pub connected: bool,
    pub created_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteProject {
    pub host_id: String,
    pub remote_project_id: String,
    pub name: String,
    /// Native OS path on the remote machine (display-only on host B).
    pub display_path: String,
    pub available_tools: Vec<RemoteTool>,
    #[serde(default)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteFolder {
    pub path: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct RemoteLogCursor {
    pub generation: u64,
    pub offset: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LogDelta {
    Unchanged,
    Reset {
        native_parent: String,
        truncated: bool,
        lines: Vec<u8>,
        more: bool,
    },
    Append {
        lines: Vec<u8>,
        more: bool,
    },
}

/// Strictly in-memory bounded JSONL ring buffer shared by conversation mode
/// and live stats. Never written to local disk.
pub(crate) struct RemoteLogBuffer {
    pub tool: Tool,
    pub native_parent: String,
    pub file_id: u64,
    pub generation: u64,
    pub base_offset: u64,
    pub end_offset: u64,
    pub truncated: bool,
    bytes: Vec<u8>,
}

impl RemoteLogBuffer {
    pub(crate) fn new(tool: Tool) -> Self {
        Self {
            tool,
            native_parent: String::new(),
            file_id: 0,
            generation: 0,
            base_offset: 0,
            end_offset: 0,
            truncated: false,
            bytes: Vec::new(),
        }
    }

    pub(crate) fn push_reset(
        &mut self,
        file_id: u64,
        offset: u64,
        native_parent: String,
        truncated: bool,
        lines: &[u8],
    ) {
        self.file_id = file_id;
        self.native_parent = native_parent;
        self.generation = self.generation.wrapping_add(1);
        self.base_offset = offset;
        self.end_offset = offset;
        self.truncated = truncated;
        self.bytes.clear();
        self.push_append_inner(lines);
    }

    pub(crate) fn push_append(&mut self, file_id: u64, truncated: bool, lines: &[u8]) {
        if file_id != self.file_id {
            return;
        }
        if truncated {
            self.truncated = true;
        }
        self.push_append_inner(lines);
    }

    fn push_append_inner(&mut self, lines: &[u8]) {
        if lines.is_empty() {
            return;
        }
        // Keep only complete newline-terminated records and never exceed 12 MiB.
        if lines.len() > REMOTE_LOG_MAX_BYTES {
            let tail = &lines[lines.len() - REMOTE_LOG_MAX_BYTES..];
            self.truncated = true;
            self.bytes.clear();
            if let Some(nl) = memchr::memchr(b'\n', tail) {
                let valid = &tail[nl + 1..];
                let dropped = lines.len() - valid.len();
                self.base_offset = self.end_offset + dropped as u64;
                self.bytes.extend_from_slice(valid);
            } else {
                self.base_offset = self.end_offset + lines.len() as u64;
            }
            self.end_offset += lines.len() as u64;
            return;
        }
        self.bytes.extend_from_slice(lines);
        self.end_offset += lines.len() as u64;
        if self.bytes.len() > REMOTE_LOG_MAX_BYTES {
            let excess = self.bytes.len() - REMOTE_LOG_MAX_BYTES;
            let cut = memchr::memchr(b'\n', &self.bytes[excess..])
                .map(|idx| excess + idx + 1)
                .unwrap_or(self.bytes.len());
            self.bytes.drain(..cut);
            self.base_offset += cut as u64;
            self.truncated = true;
        }
    }

    pub(crate) fn stamp(&self) -> (u64, u64) {
        (self.generation, self.end_offset)
    }

    pub(crate) fn apply_frame(&mut self, raw: &[u8]) -> bool {
        let Some(frame) = parse_log_frame(raw) else {
            return false;
        };
        let truncated = frame.flags & LOG_FLAG_TRUNCATED != 0;
        if frame.flags & LOG_FLAG_RESET != 0 {
            self.push_reset(
                frame.file_id,
                frame.offset,
                frame.reset_parent.unwrap_or_default().to_owned(),
                truncated,
                frame.lines,
            );
        } else {
            self.push_append(frame.file_id, truncated, frame.lines);
        }
        true
    }

    pub(crate) fn set_parent_hint(&mut self, parent: String) {
        if self.native_parent.is_empty() && !parent.is_empty() {
            self.native_parent = parent;
        }
    }

    pub(crate) fn snapshot_bytes(&self) -> ((u64, u64), String, Vec<u8>) {
        (self.stamp(), self.native_parent.clone(), self.bytes.clone())
    }

    pub(crate) fn read_since(&self, cursor: &mut RemoteLogCursor, max_bytes: usize) -> LogDelta {
        if cursor.generation == self.generation && cursor.offset == self.end_offset {
            return LogDelta::Unchanged;
        }
        let is_reset = cursor.generation != self.generation
            || cursor.offset < self.base_offset
            || cursor.offset > self.end_offset;
        let start_logical = if is_reset {
            self.base_offset
        } else {
            cursor.offset
        };
        let rel_start = (start_logical - self.base_offset) as usize;
        let avail = &self.bytes[rel_start..];
        let limit = max_bytes.max(1).min(avail.len());
        let (chunk, more) = if limit < avail.len() {
            match memchr::memrchr(b'\n', &avail[..limit]) {
                Some(nl) => (&avail[..nl + 1], true),
                None => match memchr::memchr(b'\n', avail) {
                    Some(nl) => (&avail[..nl + 1], nl + 1 < avail.len()),
                    None => (avail, false),
                },
            }
        } else {
            (avail, false)
        };
        cursor.generation = self.generation;
        cursor.offset = start_logical + chunk.len() as u64;
        if is_reset {
            LogDelta::Reset {
                native_parent: self.native_parent.clone(),
                truncated: self.truncated,
                lines: chunk.to_vec(),
                more,
            }
        } else {
            LogDelta::Append {
                lines: chunk.to_vec(),
                more,
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct RemoteTabMeta {
    pub plugin_id: String,
    pub host_id: String,
    pub host_label: String,
    pub remote_project_id: String,
    pub project_name: String,
    pub display_path: String,
    pub os: RemoteOs,
    pub session_id: String,
    pub tool_name: String,
    pub git_branch: Option<String>,
    pub process_state: RemoteProcessState,
    pub log_buffer: Arc<RwLock<RemoteLogBuffer>>,
    pub image_cache: Arc<std::sync::Mutex<RemoteImageCache>>,
}

impl RemoteTabMeta {
    /// 标签所在项目的根，文件与 Git 界面用它的虚拟路径当目录。
    pub(crate) fn place(&self) -> place::Place {
        place::Place {
            plugin_id: self.plugin_id.clone(),
            host_id: self.host_id.clone(),
            project_id: self.remote_project_id.clone(),
            rel: String::new(),
        }
    }
}

#[derive(Default)]
pub(crate) struct RemoteRegistry {
    hosts_by_plugin: HashMap<String, Vec<RemoteHost>>,
    projects_by_host: HashMap<(String, String), Vec<RemoteProject>>,
    folders_by_host: HashMap<(String, String), Vec<RemoteFolder>>,
    pub collapsed_hosts: HashSet<(String, String)>,
    pub collapsed_folders: HashSet<(String, String, String)>,
    pub section_collapsed: bool,
    pub pinned: Option<scope::Pinned>,
}

fn safe_text(s: &str, max: usize) -> bool {
    s.is_empty() || crate::plugins::label(s, max)
}

fn sanitize_host(mut h: RemoteHost) -> Option<RemoteHost> {
    if h.host_id.is_empty()
        || h.host_id.len() > 64
        || !h
            .host_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return None;
    }
    if !safe_text(&h.label, 80) || !safe_text(&h.endpoint_hint, 128) || !safe_text(&h.arch, 32) {
        return None;
    }
    if h.error.as_deref().is_some_and(|e| !safe_text(e, 200)) {
        h.error = None;
    }
    h.distro = h.distro.filter(|d| safe_text(d, 32));
    h.features.truncate(64);
    Some(h)
}

fn sanitize_project(mut p: RemoteProject) -> Option<RemoteProject> {
    if p.host_id.is_empty()
        || p.remote_project_id.is_empty()
        || !safe_text(&p.name, 120)
        || !safe_text(&p.display_path, 4096)
    {
        return None;
    }
    p.group.retain(|g| safe_text(g, 80) && !g.is_empty());
    p.group.truncate(MAX_FOLDER_DEPTH);
    if p.icon.as_deref().is_some_and(|i| !safe_text(i, 64)) {
        p.icon = None;
    }
    if p.default_tool.as_deref().is_some_and(|t| !safe_text(t, 32)) {
        p.default_tool = None;
    }
    Some(p)
}

// 目录按整条路径定位，删掉其中一级就会指向别的目录，因此不合格的整条不要。
fn sanitize_folder(mut f: RemoteFolder) -> Option<RemoteFolder> {
    if f.path.is_empty()
        || f.path.len() > MAX_FOLDER_DEPTH
        || f.path.iter().any(|g| g.is_empty() || !safe_text(g, 80))
    {
        return None;
    }
    if f.icon.as_deref().is_some_and(|i| !safe_text(i, 64)) {
        f.icon = None;
    }
    Some(f)
}

impl RemoteRegistry {
    pub(crate) fn is_empty(&self) -> bool {
        self.hosts_by_plugin.values().all(Vec::is_empty)
    }

    pub(crate) fn hosts(&self) -> Vec<(String, RemoteHost)> {
        let mut out = Vec::new();
        for (plugin_id, list) in &self.hosts_by_plugin {
            for h in list {
                out.push((plugin_id.clone(), h.clone()));
            }
        }
        out.sort_by(|a, b| {
            a.1.label
                .cmp(&b.1.label)
                .then(a.1.host_id.cmp(&b.1.host_id))
        });
        out
    }

    pub(crate) fn projects_for(&self, plugin_id: &str, host_id: &str) -> &[RemoteProject] {
        self.projects_by_host
            .get(&(plugin_id.to_owned(), host_id.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 对方声明的目录，含没有项目的；旧版本为空。
    pub(crate) fn folders_for(&self, plugin_id: &str, host_id: &str) -> &[RemoteFolder] {
        self.folders_by_host
            .get(&(plugin_id.to_owned(), host_id.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn find_host(&self, plugin_id: &str, host_id: &str) -> Option<&RemoteHost> {
        self.hosts_by_plugin
            .get(plugin_id)?
            .iter()
            .find(|h| h.host_id == host_id)
    }

    pub(crate) fn find_project(
        &self,
        plugin_id: &str,
        host_id: &str,
        remote_project_id: &str,
    ) -> Option<&RemoteProject> {
        self.projects_for(plugin_id, host_id)
            .iter()
            .find(|p| p.remote_project_id == remote_project_id)
    }

    pub(crate) fn set_hosts(&mut self, plugin_id: &str, hosts: Vec<RemoteHost>) {
        let filtered: Vec<RemoteHost> = hosts
            .into_iter()
            .filter_map(sanitize_host)
            .take(MAX_HOSTS_PER_PLUGIN)
            .collect();
        let live_ids: HashSet<String> = filtered.iter().map(|h| h.host_id.clone()).collect();
        self.projects_by_host
            .retain(|(pid, hid), _| pid != plugin_id || live_ids.contains(hid));
        self.folders_by_host
            .retain(|(pid, hid), _| pid != plugin_id || live_ids.contains(hid));
        self.hosts_by_plugin.insert(plugin_id.to_owned(), filtered);
    }

    pub(crate) fn set_projects(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        projects: Vec<RemoteProject>,
    ) {
        let filtered: Vec<RemoteProject> = projects
            .into_iter()
            .filter_map(sanitize_project)
            .take(MAX_PROJECTS_PER_HOST)
            .collect();
        self.projects_by_host
            .insert((plugin_id.to_owned(), host_id.to_owned()), filtered);
    }

    fn set_folders(&mut self, plugin_id: &str, host_id: &str, folders: Vec<RemoteFolder>) {
        let folders = folders
            .into_iter()
            .filter_map(sanitize_folder)
            .take(MAX_PROJECTS_PER_HOST)
            .collect();
        self.folders_by_host
            .insert((plugin_id.to_owned(), host_id.to_owned()), folders);
    }

    pub(crate) fn clear_plugin(&mut self, plugin_id: &str) {
        self.hosts_by_plugin.remove(plugin_id);
        self.projects_by_host.retain(|(pid, _), _| pid != plugin_id);
        self.folders_by_host.retain(|(pid, _), _| pid != plugin_id);
        self.collapsed_hosts.retain(|(pid, _)| pid != plugin_id);
        self.collapsed_folders
            .retain(|(pid, _, _)| pid != plugin_id);
    }

    pub(crate) fn toggle_host(&mut self, plugin_id: &str, host_id: &str) {
        let key = (plugin_id.to_owned(), host_id.to_owned());
        if !self.collapsed_hosts.remove(&key) {
            self.collapsed_hosts.insert(key);
        }
    }

    pub(crate) fn is_host_collapsed(&self, plugin_id: &str, host_id: &str) -> bool {
        self.collapsed_hosts
            .contains(&(plugin_id.to_owned(), host_id.to_owned()))
    }

    pub(crate) fn toggle_folder(&mut self, plugin_id: &str, host_id: &str, path_key: &str) {
        let key = (
            plugin_id.to_owned(),
            host_id.to_owned(),
            path_key.to_owned(),
        );
        if !self.collapsed_folders.remove(&key) {
            self.collapsed_folders.insert(key);
        }
    }

    pub(crate) fn is_folder_collapsed(
        &self,
        plugin_id: &str,
        host_id: &str,
        path_key: &str,
    ) -> bool {
        self.collapsed_folders.contains(&(
            plugin_id.to_owned(),
            host_id.to_owned(),
            path_key.to_owned(),
        ))
    }

    pub(crate) fn apply_event(&mut self, plugin_id: &str, event: &str, data: &Value) -> bool {
        match event {
            "workspace.hosts_changed" => {
                if let Ok(hosts) = serde_json::from_value::<Vec<RemoteHost>>(data["hosts"].clone())
                {
                    self.set_hosts(plugin_id, hosts);
                    return true;
                }
            }
            "workspace.projects_changed" => {
                if let Some(host_id) = data["hostId"].as_str()
                    && let Ok(projects) =
                        serde_json::from_value::<Vec<RemoteProject>>(data["projects"].clone())
                {
                    self.set_projects(plugin_id, host_id, projects);
                    let folders = serde_json::from_value(data["folders"].clone());
                    self.set_folders(plugin_id, host_id, folders.unwrap_or_default());
                    return true;
                }
            }
            "workspace.sessions_changed" => {
                if let Some(host_id) = data["hostId"].as_str()
                    && let Ok(sessions) = serde_json::from_value::<Vec<RemoteSessionSummary>>(
                        data["sessions"].clone(),
                    )
                    && let Some(projects) = self
                        .projects_by_host
                        .get_mut(&(plugin_id.to_owned(), host_id.to_owned()))
                {
                    for p in projects.iter_mut() {
                        p.active_sessions = sessions
                            .iter()
                            .filter(|s| s.remote_project_id == p.remote_project_id)
                            .cloned()
                            .collect();
                    }
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

pub(crate) fn remote_tool_key(tool: Tool) -> Option<&'static str> {
    Some(match tool {
        Tool::PowerShell => "powershell",
        Tool::Zsh => "zsh",
        Tool::Bash => "bash",
        Tool::Fish => "fish",
        Tool::Sh => "sh",
        Tool::Cmd => "cmd",
        Tool::GitBash => "gitbash",
        Tool::Pwsh => "pwsh",
        Tool::Wsl => "wsl",
        Tool::CustomShell(_) => return None,
        Tool::Codex => "codex",
        Tool::Claude => "claude",
        Tool::Pi => "pi",
        Tool::Agy => "agy",
        Tool::Grok => "grok",
        Tool::DeepSeek => "deepseek",
        Tool::OpenCode => "opencode",
        Tool::Kimi => "kimi",
        Tool::Qwen => "qwen",
        Tool::Gemini => "gemini",
        Tool::Copilot => "copilot",
        Tool::Cline => "cline",
        Tool::Omp => "omp",
        Tool::ZCode => "zcode",
    })
}

pub(crate) fn parse_remote_tool(raw: &str) -> Tool {
    match raw {
        "claude" => Tool::Claude,
        "codex" => Tool::Codex,
        "agy" => Tool::Agy,
        "pi" => Tool::Pi,
        "grok" => Tool::Grok,
        "deepseek" => Tool::DeepSeek,
        "opencode" => Tool::OpenCode,
        "kimi" => Tool::Kimi,
        "qwen" => Tool::Qwen,
        "gemini" => Tool::Gemini,
        "copilot" => Tool::Copilot,
        "cline" => Tool::Cline,
        "omp" => Tool::Omp,
        "zcode" => Tool::ZCode,
        "bash" => Tool::Bash,
        "zsh" => Tool::Zsh,
        "fish" => Tool::Fish,
        "sh" => Tool::Sh,
        "gitbash" => Tool::GitBash,
        "pwsh" => Tool::Pwsh,
        "powershell" => Tool::PowerShell,
        "cmd" => Tool::Cmd,
        "wsl" => Tool::Wsl,
        _ => Tool::Bash,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_arrive_with_projects_and_bad_paths_are_dropped_whole() {
        let mut reg = RemoteRegistry::default();
        let data = serde_json::json!({
            "hostId": "h",
            "projects": [],
            "folders": [
                { "path": ["工作", "后端"], "color": 255 },
                { "path": ["工作", ""] },
                { "path": [] },
            ],
        });
        assert!(reg.apply_event("p", "workspace.projects_changed", &data));
        let folders = reg.folders_for("p", "h");
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].path, ["工作", "后端"]);
        // 旧版本不发目录。
        let old = serde_json::json!({ "hostId": "h", "projects": [] });
        assert!(reg.apply_event("p", "workspace.projects_changed", &old));
        assert!(reg.folders_for("p", "h").is_empty());
    }

    #[test]
    fn remote_log_buffer_evicts_by_whole_line_and_resets_stale_cursor() {
        let mut buf = RemoteLogBuffer::new(Tool::Codex);
        buf.push_reset(1, 0, "p-1".into(), false, b"{\"i\":0}\n");
        let mut cur = RemoteLogCursor::default();
        match buf.read_since(&mut cur, 1024) {
            LogDelta::Reset {
                native_parent,
                truncated,
                lines,
                more,
            } => {
                assert_eq!(native_parent, "p-1");
                assert!(!truncated && !more);
                assert_eq!(lines, b"{\"i\":0}\n");
            }
            _ => panic!("expected reset"),
        }
        assert_eq!(buf.read_since(&mut cur, 1024), LogDelta::Unchanged);

        // Push > 16 MiB to force sliding eviction while staying <= 12 MiB.
        let line = format!("{}\n", "x".repeat(4095));
        let mut stale = cur;
        for _ in 0..4200 {
            buf.push_append(1, false, line.as_bytes());
        }
        assert!(buf.bytes.len() <= REMOTE_LOG_MAX_BYTES);
        assert!(buf.truncated);
        assert!(buf.base_offset > 0);
        // Remaining buffer still starts cleanly on a complete line boundary.
        assert!(buf.bytes.starts_with(b"xxx"));
        assert!(buf.bytes.ends_with(b"\n"));

        match buf.read_since(&mut stale, 64 * 1024) {
            LogDelta::Reset {
                truncated, more, ..
            } => {
                assert!(truncated && more);
            }
            _ => panic!("stale cursor must trigger Reset"),
        }
    }

    #[test]
    fn system_icons_follow_the_reported_os_and_distro() {
        let host = |os: &str, distro: serde_json::Value| -> RemoteHost {
            serde_json::from_value(serde_json::json!({
                "hostId": "h", "label": "B", "endpointHint": "", "state": "offline",
                "os": os, "distro": distro, "arch": "", "fingerprintShort": "",
            }))
            .unwrap()
        };
        for (os, distro, name, icon) in [
            ("windows", None, "Win", Some("os/windows")),
            ("macos", None, "macOS", Some("os/apple")),
            ("linux", Some("ubuntu"), "Ubuntu", Some("os/ubuntu")),
            ("linux", Some("deepin"), "deepin", Some("os/deepin")),
            ("linux", Some("debian"), "Debian", Some("os/debian")),
            ("linux", Some("fedora"), "Fedora", Some("os/fedora")),
            ("linux", Some("arch"), "Arch", Some("os/archlinux")),
            ("linux", Some("nixos"), "Linux", Some("os/linux")),
            ("linux", None, "Linux", Some("os/linux")),
            ("other", None, "OS", None),
        ] {
            let host = host(os, distro.into());
            let (label, art) = host.system();
            assert_eq!((label, art.map(|a| a.0)), (name, icon));
            if let Some((icon, _)) = art {
                use gpui::AssetSource;
                assert!(crate::artwork::Artwork.load(icon).unwrap().is_some());
            }
        }
    }

    #[test]
    fn registry_filters_control_chars_and_enforces_limits() {
        let mut reg = RemoteRegistry::default();
        let bad = RemoteHost {
            host_id: "bad\nid".into(),
            label: "Bad".into(),
            endpoint_hint: "1:2".into(),
            state: RemoteHostState::Online,
            os: RemoteOs::Linux,
            distro: None,
            arch: "x86_64".into(),
            fingerprint_short: "0123456789abcdef".into(),
            error: None,
            features: Vec::new(),
            read_only: false,
        };
        let good = RemoteHost {
            host_id: "h-1".into(),
            label: "DevBox".into(),
            endpoint_hint: "192.168.1.20:7420".into(),
            state: RemoteHostState::Online,
            os: RemoteOs::Linux,
            distro: None,
            arch: "x86_64".into(),
            fingerprint_short: "0123456789abcdef".into(),
            error: None,
            features: Vec::new(),
            read_only: false,
        };
        reg.set_hosts("p", vec![bad, good]);
        assert_eq!(reg.hosts().len(), 1);
        assert_eq!(reg.hosts()[0].1.host_id, "h-1");

        let too_many: Vec<RemoteProject> = (0..600)
            .map(|i| RemoteProject {
                host_id: "h-1".into(),
                remote_project_id: format!("p-{i}"),
                name: "same-name".into(),
                display_path: format!("/home/u/p-{i}"),
                available_tools: Vec::new(),
                active_sessions: Vec::new(),
                group: Vec::new(),
                default_tool: None,
                icon: None,
                color: None,
                pinned: false,
            })
            .collect();
        reg.set_projects("p", "h-1", too_many);
        assert_eq!(reg.projects_for("p", "h-1").len(), MAX_PROJECTS_PER_HOST);

        reg.clear_plugin("p");
        assert!(reg.is_empty());
    }

    #[test]
    fn remote_image_cache_enforces_single_and_total_fifo_limits() {
        let mut cache = RemoteImageCache::default();
        // Reject > 20 MiB single image and remember failure.
        assert!(cache.mark_pending("big.png".into()));
        assert!(
            cache
                .finish_ok("big.png".into(), vec![1u8; REMOTE_IMAGE_MAX_BYTES + 1])
                .is_none()
        );
        assert!(cache.is_pending_or_failed("big.png"));
        assert!(!cache.mark_pending("big.png".into()));

        // Insert 4 x 18 MiB = 72 MiB; oldest entry evicted to stay <= 64 MiB.
        for i in 0..4 {
            let key = format!("img-{i}.png");
            assert!(cache.mark_pending(key.clone()));
            assert!(
                cache
                    .finish_ok(key, vec![i as u8; 18 * 1024 * 1024])
                    .is_some()
            );
        }
        assert!(cache.total_bytes <= REMOTE_IMAGE_CACHE_MAX_BYTES);
        assert!(cache.get("img-0.png").is_none());
        assert!(cache.get("img-1.png").is_some());
        assert!(cache.get("img-3.png").is_some());
    }

    #[test]
    fn remote_hook_signal_accepts_sdk_parent_alias() {
        let sig: RemoteHookSignal = serde_json::from_value(serde_json::json!({
            "hostId": "h-1",
            "sessionId": "s-1",
            "tool": "claude",
            "kind": "SessionStart",
            "parent": "uuid-abc",
            "switched": true,
            "sentMs": 123
        }))
        .unwrap();
        assert_eq!(sig.native_parent, "uuid-abc");
        assert!(sig.switched);

        let sig2: RemoteHookSignal = serde_json::from_value(serde_json::json!({
            "hostId": "h-1",
            "sessionId": "s-1",
            "tool": "claude",
            "kind": "Stop",
            "nativeParent": "uuid-def"
        }))
        .unwrap();
        assert_eq!(sig2.native_parent, "uuid-def");
    }
}
