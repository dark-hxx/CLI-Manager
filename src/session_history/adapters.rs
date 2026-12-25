//! 第三方 CLI 历史只读适配。路径仅来自用户指定的根及其固定布局，不跟随会话正文里的路径。
mod formats;
#[cfg(any(windows, target_os = "macos"))]
mod opencode;
#[cfg(any(windows, target_os = "macos"))]
mod sqlite;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use sqlite::codex_goal_row;
#[cfg(test)]
mod tests;

use super::{
    reader::{Candidate, Entry, ScanMode, Stats},
    transcript,
};
use crate::{local_fs::local_drive_metadata, model::Tool};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

const LIMIT: usize = 8192;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Gemini,
    Copilot,
    Antigravity,
    Grok,
    Kimi,
    Pi,
    OpenCode,
    Kiro,
    Cursor,
    Cline,
}

impl Kind {
    pub(super) const ALL: [Self; 10] = [
        Self::Gemini,
        Self::Copilot,
        Self::Antigravity,
        Self::Grok,
        Self::Kimi,
        Self::Pi,
        Self::OpenCode,
        Self::Kiro,
        Self::Cursor,
        Self::Cline,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini CLI",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Antigravity => "Antigravity",
            Self::Grok => "Grok Build",
            Self::Kimi => "Kimi Code",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
            Self::Kiro => "Kiro",
            Self::Cursor => "Cursor",
            Self::Cline => "Cline",
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::Copilot => "copilot",
            Self::Antigravity => "antigravity",
            Self::Grok => "grok",
            Self::Kimi => "kimi",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::Kiro => "kiro",
            Self::Cursor => "cursor",
            Self::Cline => "cline",
        }
    }
    pub(super) fn config_root(self) -> bool {
        matches!(self, Self::Gemini | Self::Antigravity | Self::Kimi)
    }
    pub(super) fn database(self) -> bool {
        self == Self::OpenCode
    }
    pub(super) fn valid(self, path: &Path) -> bool {
        path.file_name().is_some()
            && local_drive_metadata(path).is_some_and(|m| {
                if self.database() {
                    m.is_file()
                } else {
                    m.is_dir()
                }
            })
    }
    pub(super) fn detect(self) -> Option<PathBuf> {
        let home = dirs::home_dir()?;
        self.detect_in(&home, dirs::data_dir().as_deref())
    }
    fn detect_in(self, home: &Path, app: Option<&Path>) -> Option<PathBuf> {
        let mut roots = Vec::new();
        if let Some(app) = app {
            if self == Self::Kiro && !cfg!(target_os = "macos") {
                roots.push(app.join("Kiro/User/globalStorage/kiro.kiroagent/workspace-sessions"));
            }
            if self == Self::Cline {
                for editor in ["Code", "Cursor"] {
                    for ext in ["saoudrizwan.claude-dev", "cline.cline"] {
                        roots.push(app.join(editor).join("User/globalStorage").join(ext));
                    }
                }
            }
        }
        if self == Self::Kimi
            && let Some(path) = std::env::var_os("KIMI_CODE_HOME")
        {
            roots.push(path.into());
        }
        if self == Self::Antigravity {
            roots.push(home.join(".gemini/antigravity-cli"));
        }
        roots.push(home.join(match self {
            Self::Gemini => ".gemini",
            Self::Copilot => ".copilot/session-state",
            Self::Antigravity => ".gemini/antigravity",
            Self::Grok => ".grok/sessions",
            Self::Kimi => ".kimi-code",
            Self::Pi => ".pi/agent/sessions",
            Self::OpenCode => ".local/share/opencode/opencode.db",
            Self::Kiro => ".kiro/workspace-sessions",
            Self::Cursor => ".cursor/projects",
            Self::Cline => ".cline",
        }));
        #[cfg(target_os = "macos")]
        if self == Self::Kiro
            && let Some(app) = app
        {
            roots.push(app.join("Kiro/User/globalStorage/kiro.kiroagent/workspace-sessions"));
        }
        roots.into_iter().find(|p| self.valid(p))
    }
    fn layout(self, relative: &Path) -> bool {
        let components: Vec<_> = relative
            .iter()
            .map(|s| s.to_str().unwrap_or_default())
            .collect();
        match (self, components.as_slice()) {
            (Self::Gemini, ["tmp", _, "chats", f]) => {
                f.starts_with("session-") && f.ends_with(".json")
            }
            (Self::Copilot, [_, "events.jsonl"]) => true,
            (Self::Antigravity, ["brain", _, ".system_generated", "logs", "transcript.jsonl"]) => {
                true
            }
            (Self::Grok, [.., _, "updates.jsonl"]) => true,
            (Self::Kimi, ["sessions", _, _, "agents", "main", "wire.jsonl"]) => true,
            (Self::Pi, [.., f]) => f.ends_with(".jsonl"),
            (Self::Kiro, [.., f]) => *f != "sessions.json" && f.ends_with(".json"),
            (Self::Cursor, [_, "agent-transcripts", .., f]) => f.ends_with(".jsonl"),
            (Self::Cline, [_, "api_conversation_history.json"]) => true,
            _ => false,
        }
    }
    fn bases(self, root: &Path) -> Vec<PathBuf> {
        let options: &[&str] = match self {
            Self::Pi => &["sessions"],
            Self::Cline => &["tasks", "data/tasks"],
            Self::Copilot => &["session-state"],
            Self::Cursor => &["projects"],
            Self::Grok => &["sessions"],
            _ => &[],
        };
        let paths: Vec<_> = options
            .iter()
            .map(|p| root.join(p))
            .filter(|p| self.valid(p))
            .collect();
        if paths.is_empty() {
            vec![root.into()]
        } else {
            paths
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    User,
    Assistant,
    Call,
    Result,
    Error,
}
pub(super) struct Message {
    pub role: Role,
    pub timestamp: Option<Timestamp>,
    pub label: String,
    pub text: String,
}
#[derive(Default)]
pub(super) struct Conversation {
    pub messages: Vec<Message>,
    pub partial: bool,
    id: String,
    title: String,
    cwd: String,
    bytes: usize,
    full: bool,
}

impl Conversation {
    fn push(&mut self, role: Role, when: Option<Timestamp>, label: &str, text: String) {
        if self.full || text.trim().is_empty() {
            return;
        }
        self.bytes = self.bytes.saturating_add(text.len());
        if self.messages.len() >= 120_000 || self.bytes > MAX_BYTES {
            self.partial = true;
            self.full = true;
            return;
        }
        let label = if !label.is_empty() {
            label
        } else {
            match role {
                Role::User => "用户",
                Role::Assistant => "助手",
                Role::Call => "工具调用",
                Role::Result => "工具结果",
                Role::Error => "错误",
            }
        };
        self.messages.push(Message {
            role,
            timestamp: when,
            label: label.chars().take(256).collect(),
            text,
        });
    }

    fn entry(
        self,
        kind: Kind,
        root: &Path,
        file: Candidate,
        updated: Option<Timestamp>,
        count: Option<usize>,
    ) -> Option<Entry> {
        let message_count = count.unwrap_or_else(|| {
            self.messages
                .iter()
                .filter(|m| matches!(m.role, Role::User | Role::Assistant))
                .count()
        });
        if message_count == 0 {
            return None;
        }
        let title = if !self.title.trim().is_empty() {
            &self.title
        } else {
            self.messages
                .iter()
                .find(|m| m.role == Role::User)
                .or_else(|| self.messages.first())
                .map(|m| &m.text)
                .unwrap_or(&self.id)
        };
        let mut hash = Sha1::new();
        hash.update(kind.id());
        hash.update([0]);
        hash.update(file.path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(&self.id);
        let mut key = [0; 8];
        key.copy_from_slice(&hash.finalize()[..8]);
        let when = updated
            .or_else(|| Timestamp::try_from(file.modified).ok())
            .map(|t| {
                t.to_zoned(TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let cwd = if self.cwd.starts_with("file:") {
            url::Url::parse(&self.cwd)
                .ok()
                .and_then(|u| u.to_file_path().ok())
        } else {
            Some(PathBuf::from(self.cwd))
        }
        .filter(|p| p.is_absolute() && p.as_os_str().len() <= 32768);
        Some(Entry {
            adapter: Some(kind),
            tool: Tool::Claude,
            native_source: false,
            agent_count: 0,
            parent_id: None,
            root_id: None,
            spans: Default::default(),
            root: root.to_owned(),
            file,
            id: u64::from_le_bytes(key),
            when,
            branch: None,
            cwd,
            message_count,
            record_count: count.unwrap_or(self.messages.len()).max(message_count),
            updated_ms: updated.map(|t| t.as_millisecond()),
            partial: self.partial,
            inspected_offset: 0,
            tail_stamp: None,
            sidecar_stamp: None,
            fallback_events: false,
            title: title
                .chars()
                .take(100)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            native_id: (!self.id.is_empty() && self.id.len() <= 512).then_some(self.id),
        })
    }
}

fn candidate(path: &Path) -> io::Result<Candidate> {
    let meta = local_drive_metadata(path)
        .filter(|m| m.is_file())
        .ok_or(io::ErrorKind::PermissionDenied)?;
    let mut file = Candidate {
        path: path.into(),
        size: meta.len(),
        modified: meta.modified()?,
        file_id: None,
    };
    file.file_id = Some(crate::files::text_buffer::identity(&file.open()?)?.0);
    Ok(file)
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn meta_stamp(paths: &[Option<PathBuf>]) -> Option<[u8; 32]> {
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    for path in paths.iter().flatten() {
        <sha2::Sha256 as sha2::Digest>::update(&mut hasher, path.as_os_str().as_encoded_bytes());
        <sha2::Sha256 as sha2::Digest>::update(&mut hasher, [0]);
        match fs::symlink_metadata(path) {
            Ok(m) if !crate::files::is_link(&m) && m.is_file() => {
                <sha2::Sha256 as sha2::Digest>::update(&mut hasher, [1]);
                <sha2::Sha256 as sha2::Digest>::update(&mut hasher, m.len().to_le_bytes());
                let nanos = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map_or(0u128, |d| d.as_nanos());
                <sha2::Sha256 as sha2::Digest>::update(&mut hasher, nanos.to_le_bytes());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                <sha2::Sha256 as sha2::Digest>::update(&mut hasher, [0]);
            }
            _ => return None,
        }
    }
    Some(<sha2::Sha256 as sha2::Digest>::finalize(hasher).into())
}

fn uses_sidecar(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Kimi | Kind::Grok | Kind::Cline | Kind::Antigravity | Kind::OpenCode
    )
}

fn sidecar_stamp(kind: Kind, root: &Path, path: &Path) -> Option<[u8; 32]> {
    match kind {
        Kind::Kimi => meta_stamp(&[
            Some(root.join("session_index.jsonl")),
            path.ancestors().nth(3).map(|p| p.join("state.json")),
        ]),
        Kind::Antigravity => meta_stamp(&[
            Some(root.join("history.jsonl")),
            Some(path.with_file_name("transcript_full.jsonl")),
        ]),
        Kind::Grok => meta_stamp(&[path.parent().map(|d| d.join("summary.json"))]),
        Kind::Cline => meta_stamp(&[
            path.parent().map(|d| d.join("task_metadata.json")),
            path.parent().map(|d| d.join("metadata.json")),
        ]),
        Kind::OpenCode => meta_stamp(&[
            Some(path.to_path_buf()),
            Some(append_suffix(path, "-wal")),
            Some(append_suffix(path, "-shm")),
            Some(append_suffix(path, "-journal")),
        ]),
        _ => None,
    }
}

pub(super) fn scan(
    kind: Kind,
    root: &Path,
    previous: Vec<Entry>,
    mode: ScanMode,
    current: &impl Fn() -> bool,
) -> (Vec<Entry>, Stats) {
    let mut results = Vec::new();
    let mut stats = Stats::default();
    if !kind.valid(root) {
        stats.unavailable = true;
        return (results, stats);
    }
    if kind.database() {
        let db_stamp = sidecar_stamp(kind, root, root);
        if mode == ScanMode::Fast
            && let Some(stamp) = db_stamp
            && let Ok(meta) = fs::symlink_metadata(root)
            && !crate::files::is_link(&meta)
            && meta.is_file()
            && let Ok(modified) = meta.modified()
        {
            let size = meta.len();
            let cached: Vec<_> = previous
                .iter()
                .filter(|e| {
                    e.adapter == Some(kind)
                        && e.root == root
                        && e.sidecar_stamp == Some(stamp)
                        && e.file.size == size
                        && e.file.modified == modified
                })
                .cloned()
                .collect();
            if !cached.is_empty() && cached.len() == previous.iter().filter(|e| e.adapter == Some(kind) && e.root == root).count() {
                stats.shown = cached.len();
                return (cached, stats);
            }
        }
        #[cfg(any(windows, target_os = "macos"))]
        match candidate(root).and_then(|file| opencode::catalog(file, current)) {
            Ok(mut rows) => {
                stats.limited = rows.len() > LIMIT;
                rows.truncate(LIMIT);
                for row in &mut rows {
                    row.sidecar_stamp = db_stamp;
                }
                results = rows;
            }
            Err(_) => stats.unavailable = true,
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            stats.unavailable = true;
        }
        stats.shown = results.len();
        return (results, stats);
    }
    let mut cache: HashMap<_, _> = previous
        .into_iter()
        .filter(|e| e.adapter == Some(kind) && e.root == root)
        .map(|e| (e.path().to_owned(), e))
        .collect();
    let mut context: Option<formats::Context> = None;
    let mut visits = 0;
    'all: for base in kind.bases(root) {
        let mut pending = vec![(base.clone(), 0)];
        while let Some((dir, depth)) = pending.pop() {
            if !current() {
                break 'all;
            }
            let Ok(items) = fs::read_dir(&dir) else {
                stats.skipped += 1;
                continue;
            };
            for item in items {
                visits += 1;
                if !current() || visits > LIMIT * 8 || results.len() >= LIMIT {
                    stats.limited = true;
                    break 'all;
                }
                let Ok(item) = item else {
                    stats.skipped += 1;
                    continue;
                };
                let path = item.path();
                let Ok(relative) = path.strip_prefix(&base) else {
                    continue;
                };
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    stats.skipped += 1;
                    continue;
                };
                if crate::files::is_link(&meta) {
                    stats.skipped += 1;
                    continue;
                }
                if meta.is_dir() {
                    if matches!(
                        item.file_name().to_str(),
                        Some("node_modules" | ".git" | "tool-results")
                    ) {
                        continue;
                    }
                    let prefix = match kind {
                        Kind::Gemini => Some("tmp"),
                        Kind::Antigravity => Some("brain"),
                        Kind::Kimi => Some("sessions"),
                        _ => None,
                    };
                    if prefix.is_some_and(|p| !relative.starts_with(p)) {
                        continue;
                    }
                    if depth < 7 {
                        pending.push((path, depth + 1));
                    } else {
                        stats.limited = true;
                    }
                    continue;
                }
                if !meta.is_file() || !kind.layout(relative) {
                    continue;
                }
                let stamp = sidecar_stamp(kind, root, &path);
                let size = meta.len();
                let modified = meta.modified().ok();
                if let Some(entry) = cache.get(&path)
                    && entry.file.modified != SystemTime::UNIX_EPOCH
                    && modified == Some(entry.file.modified)
                    && entry.file.size == size
                    && (!uses_sidecar(kind) || (stamp.is_some() && entry.sidecar_stamp == stamp))
                    && (mode == ScanMode::Fast
                        || entry
                            .file
                            .open()
                            .and_then(|f| entry.file.verify(&f))
                            .is_ok())
                    && let Some(entry) = cache.remove(&path)
                {
                    results.push(entry);
                    continue;
                }
                let ctx = match &context {
                    Some(ctx) => ctx,
                    None => match formats::Context::load(kind, root, current) {
                        Ok(loaded) => context.insert(loaded),
                        Err(_) => {
                            stats.unavailable = true;
                            return (results, stats);
                        }
                    },
                };
                let Ok(file) = candidate(&path) else {
                    stats.skipped += 1;
                    continue;
                };
                if ctx.deleted(&file) {
                    continue;
                }
                match formats::decode(kind, &file, current).and_then(|mut data| {
                    ctx.metadata(kind, &file, &mut data)?;
                    let mut entry = data
                        .entry(kind, root, file, None, None)
                        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
                    entry.sidecar_stamp = stamp;
                    Ok(entry)
                }) {
                    Ok(entry) => results.push(entry),
                    Err(_) => stats.skipped += 1,
                }
            }
        }
    }
    stats.shown = results.len();
    (results, stats)
}

pub(super) fn read(entry: &Entry, current: &impl Fn() -> bool) -> io::Result<Conversation> {
    let kind = entry.adapter.ok_or(io::ErrorKind::InvalidInput)?;
    if !kind.valid(&entry.root) || !entry.path().starts_with(&entry.root) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if kind.database() {
        #[cfg(any(windows, target_os = "macos"))]
        return opencode::read(entry, current);
        #[cfg(not(any(windows, target_os = "macos")))]
        return Err(io::ErrorKind::Unsupported.into());
    }
    formats::decode(kind, &entry.file, current)
}

pub(super) fn search(
    entry: &Entry,
    query: &str,
    current: &impl Fn() -> bool,
) -> io::Result<Option<String>> {
    let query = query.to_lowercase();
    let data = read(entry, current)?;
    for message in data.messages {
        if !current() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if matches!(message.role, Role::User | Role::Assistant)
            && let Some(pos) = message.text.to_lowercase().find(&query)
        {
            let start = message
                .text
                .floor_char_boundary(pos.saturating_sub(80).min(message.text.len()));
            let text = message.text[start..].chars().take(160).collect::<String>();
            return Ok(Some(text.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
    }
    Ok(None)
}

#[allow(dead_code)]
pub(super) struct RawUsageEvent {
    pub session_id: String,
    pub timestamp_ms: i64,
    pub model: String,
    pub tokens: [u64; 4],
    /// 整条消息的耗时；没有起止时间时为 0。
    pub latency_ms: i64,
}

pub(super) fn read_opencode_usage(
    file: &Candidate,
    current: &impl Fn() -> bool,
) -> io::Result<Vec<RawUsageEvent>> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        opencode::read_usage(file, current)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (file, current);
        Ok(Vec::new())
    }
}
