//! 第三方 CLI 历史只读适配。路径仅来自用户指定的根及其固定布局，不跟随会话正文里的路径。
mod formats;
#[cfg(any(windows, target_os = "macos"))]
mod opencode;
#[cfg(any(windows, target_os = "macos"))]
mod sqlite;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use sqlite::{antigravity_title, codex_goal_row, codex_thread_name};
#[cfg(test)]
mod tests;

use super::{
    reader::{Candidate, Entry, Stats},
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
};

const LIMIT: usize = 8192;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Gemini,
    Copilot,
    Antigravity,
    Grok,
    Kimi,
    Pi,
    Omp,
    OpenCode,
    Kiro,
    Cursor,
    Cline,
}

impl Kind {
    pub(super) const ALL: [Self; 11] = [
        Self::Gemini,
        Self::Copilot,
        Self::Antigravity,
        Self::Grok,
        Self::Kimi,
        Self::Pi,
        Self::Omp,
        Self::OpenCode,
        Self::Kiro,
        Self::Cursor,
        Self::Cline,
    ];

    pub(crate) fn from_tool(tool: Tool) -> Option<Self> {
        match tool {
            Tool::Gemini => Some(Self::Gemini),
            Tool::Copilot => Some(Self::Copilot),
            Tool::Agy => Some(Self::Antigravity),
            Tool::Grok => Some(Self::Grok),
            Tool::Kimi => Some(Self::Kimi),
            Tool::Pi => Some(Self::Pi),
            Tool::Omp => Some(Self::Omp),
            Tool::OpenCode => Some(Self::OpenCode),
            Tool::Cline => Some(Self::Cline),
            _ => None,
        }
    }

    pub(crate) fn to_tool(self) -> Option<Tool> {
        match self {
            Self::Gemini => Some(Tool::Gemini),
            Self::Copilot => Some(Tool::Copilot),
            Self::Antigravity => Some(Tool::Agy),
            Self::Grok => Some(Tool::Grok),
            Self::Kimi => Some(Tool::Kimi),
            Self::Pi => Some(Tool::Pi),
            Self::Omp => Some(Tool::Omp),
            Self::OpenCode => Some(Tool::OpenCode),
            Self::Cline => Some(Tool::Cline),
            Self::Kiro | Self::Cursor => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini CLI",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Antigravity => "Antigravity",
            Self::Grok => "Grok Build",
            Self::Kimi => "Kimi Code",
            Self::Pi => "Pi",
            Self::Omp => "Oh My Pi",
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
            Self::Omp => "omp",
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
    pub(crate) fn valid(self, path: &Path) -> bool {
        path.file_name().is_some()
            && local_drive_metadata(path).is_some_and(|m| {
                if self.database() {
                    m.is_file()
                } else {
                    m.is_dir()
                }
            })
    }
    pub(crate) fn detect(self) -> Option<PathBuf> {
        let home = dirs::home_dir()?;
        self.detect_in(&home, dirs::data_dir().as_deref())
    }
    pub(super) fn detect_in(self, home: &Path, app: Option<&Path>) -> Option<PathBuf> {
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
            Self::Omp => ".omp/agent/sessions",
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
            (Self::Pi | Self::Omp, [.., f]) => f.ends_with(".jsonl"),
            (Self::Kiro, [.., f]) => *f != "sessions.json" && f.ends_with(".json"),
            (Self::Cursor, [_, "agent-transcripts", .., f]) => f.ends_with(".jsonl"),
            (Self::Cline, [_, "api_conversation_history.json"]) => true,
            _ => false,
        }
    }
    fn bases(self, root: &Path) -> Vec<PathBuf> {
        let options: &[&str] = match self {
            Self::Pi | Self::Omp => &["sessions"],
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
            tool: kind.to_tool().unwrap_or(Tool::Claude),
            native_source: kind
                .detect()
                .is_some_and(|default| super::reader::same_directory(&default, root)),
            agent_count: 0,
            parent_id: None,
            root_id: None,
            spans: Default::default(),
            root: root.to_owned(),
            file,
            id: u64::from_le_bytes(key),
            when,
            cwd,
            message_count,
            partial: self.partial,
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

pub(super) fn scan(
    kind: Kind,
    root: &Path,
    previous: Vec<Entry>,
    current: &impl Fn() -> bool,
) -> (Vec<Entry>, Stats) {
    scan_with_cutoff(kind, root, previous, None, current)
}

pub(super) fn scan_modified_since(
    kind: Kind,
    root: &Path,
    since: std::time::SystemTime,
    current: &impl Fn() -> bool,
) -> (Vec<Entry>, Stats) {
    scan_with_cutoff(kind, root, Vec::new(), Some(since), current)
}

fn scan_with_cutoff(
    kind: Kind,
    root: &Path,
    previous: Vec<Entry>,
    modified_since: Option<std::time::SystemTime>,
    current: &impl Fn() -> bool,
) -> (Vec<Entry>, Stats) {
    let mut results = Vec::new();
    let mut stats = Stats::default();
    if !kind.valid(root) {
        stats.unavailable = true;
        return (results, stats);
    }
    if kind.database() {
        #[cfg(any(windows, target_os = "macos"))]
        match candidate(root).and_then(|file| opencode::catalog(file, current)) {
            Ok(mut rows) => {
                stats.limited = rows.len() > LIMIT;
                rows.truncate(LIMIT);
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
    let context = match formats::Context::load(kind, root, current) {
        Ok(ctx) => ctx,
        Err(_) => {
            stats.unavailable = true;
            return (results, stats);
        }
    };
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
                if let Some(since) = modified_since
                    && meta.modified().is_ok_and(|m| m < since)
                {
                    continue;
                }
                let Ok(file) = candidate(&path) else {
                    stats.skipped += 1;
                    continue;
                };
                if context.deleted(&file) {
                    continue;
                }
                if !matches!(
                    kind,
                    Kind::Kimi | Kind::Grok | Kind::Cline | Kind::Antigravity
                ) && let Some(item) = cache.remove(&path)
                    && file.file_id == item.file.file_id
                    && file.size == item.file.size
                    && file.modified == item.file.modified
                {
                    results.push(item);
                    continue;
                }
                match formats::decode(kind, &file, current).and_then(|mut data| {
                    context.metadata(kind, &file, &mut data)?;
                    data.entry(kind, root, file, None, None)
                        .ok_or_else(|| io::ErrorKind::InvalidData.into())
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

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn open_opencode_db(file: &Candidate) -> io::Result<crate::sqlite::Connection> {
    sqlite::open(file)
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
