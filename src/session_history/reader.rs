use super::parse::{self, Conversation};
use crate::{
    extensions::{local_metadata, local_path},
    files::is_link,
    model::Tool,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) const TOOLS: [Tool; 2] = [Tool::Codex, Tool::Claude];
const MAX_VISITS: usize = 8192;
const MAX_FILES: usize = 80;
const HEAD: u64 = 192 * 1024;
const PREVIEW: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    codex: Option<PathBuf>,
    claude: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_home: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    claude_home: Option<PathBuf>,
}

impl Sources {
    pub fn valid(&self) -> bool {
        TOOLS.into_iter().all(|tool| {
            self.get(tool).is_none_or(local)
                && self
                    .home(tool)
                    .is_none_or(crate::model::cli_home::valid_parent)
        })
    }
    pub(crate) fn home(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Codex => self.codex_home.as_deref(),
            Tool::Claude => self.claude_home.as_deref(),
            _ => None,
        }
    }
    pub(crate) fn set_home(&mut self, tool: Tool, path: Option<PathBuf>) {
        match tool {
            Tool::Codex => self.codex_home = path,
            Tool::Claude => self.claude_home = path,
            _ => {}
        }
    }
    pub(crate) fn get(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Codex => self.codex.as_deref(),
            Tool::Claude => self.claude.as_deref(),
            _ => None,
        }
    }
    pub(crate) fn set(&mut self, tool: Tool, path: Option<PathBuf>) {
        match tool {
            Tool::Codex => self.codex = path,
            Tool::Claude => self.claude = path,
            _ => {}
        }
    }
    pub(crate) fn empty(&self) -> bool {
        self.codex.is_none() && self.claude.is_none()
    }
}

#[derive(Default)]
pub(super) struct Stats {
    pub unavailable: bool,
    pub skipped: usize,
    pub limited: bool,
    pub shown: usize,
}

#[derive(Default)]
pub(super) struct Index {
    pub stats: [Stats; 2],
    pub entries: Vec<Entry>,
    pub related: Vec<Entry>,
}

#[derive(Clone)]
pub(super) struct Entry {
    pub id: u64,
    pub tool: Tool,
    pub title: String,
    pub when: String,
    pub cwd: Option<PathBuf>,
    pub native_id: Option<String>,
    pub parent_id: Option<String>,
    pub agent_count: usize,
    pub native_source: bool,
    pub(super) root: PathBuf,
    pub(super) file: Candidate,
}

#[derive(Clone)]
pub(super) struct Candidate {
    path: PathBuf,
    pub(super) modified: SystemTime,
    pub(super) size: u64,
}

fn local(path: &Path) -> bool {
    path.file_name().is_some() && local_path(path)
}

pub(super) fn directory(path: &Path) -> bool {
    local(path) && local_metadata(path).is_some_and(|m| m.is_dir())
}

fn collect(root: &Path, stats: &mut Stats, current: &impl Fn() -> bool) -> Vec<Candidate> {
    let mut stack = vec![(root.to_owned(), 0)];
    let mut found = Vec::new();
    let mut visited = 0;
    'scan: while let Some((dir, depth)) = stack.pop() {
        if !current() {
            break;
        }
        let entries = if directory(&dir) {
            fs::read_dir(&dir).ok()
        } else {
            None
        };
        let Some(entries) = entries else {
            if depth == 0 {
                stats.unavailable = true;
            } else {
                stats.skipped += 1;
            }
            continue;
        };
        for entry in entries {
            if !current() {
                break 'scan;
            }
            if visited >= MAX_VISITS {
                stats.limited = true;
                break 'scan;
            }
            visited += 1;
            let Ok(entry) = entry else {
                stats.skipped += 1;
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                stats.skipped += 1;
                continue;
            };
            if is_link(&meta) {
                stats.skipped += 1;
                continue;
            }
            if meta.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.')
                    || matches!(name.as_ref(), "node_modules" | "subagents" | "tool-results")
                {
                    continue;
                }
                if depth < 4 {
                    stack.push((path, depth + 1));
                } else {
                    stats.limited = true;
                }
            } else if meta.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
                && (root != dir
                    || !matches!(
                        path.file_name().and_then(|s| s.to_str()),
                        Some("history.jsonl" | "session_index.jsonl")
                    ))
            {
                found.push(Candidate {
                    path,
                    modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    size: meta.len(),
                });
            }
        }
    }
    found.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    found
}

// 价格识别不建标题、预览或父子树；按两个来源合并后的新旧顺序共用用量读取预算。
pub(super) fn price_files(
    sources: &Sources,
    current: &impl Fn() -> bool,
) -> (Vec<(Tool, Candidate)>, bool) {
    let mut files = Vec::new();
    let mut stats = Stats::default();
    for tool in TOOLS {
        if let Some(root) = sources.get(tool) {
            let found = collect(root, &mut stats, current);
            if !current() {
                return (Vec::new(), true);
            }
            files.extend(found.into_iter().map(|file| (tool, file)));
        }
    }
    files.sort_by_key(|(_, file)| std::cmp::Reverse(file.modified));
    (
        files,
        stats.limited || stats.unavailable || stats.skipped > 0,
    )
}

fn complete_head(bytes: &[u8]) -> &[u8] {
    bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(&[][..], |i| &bytes[..i])
}

pub(super) fn usage_source(
    tool: Tool,
    bytes: &[u8],
    current: &impl Fn() -> bool,
) -> (Option<String>, Option<PathBuf>) {
    // 用已读字节复用会话页的身份判定，不为目录中每个文件额外读取 192 KiB。
    let head = if bytes.len() > HEAD as usize {
        complete_head(&bytes[..HEAD as usize])
    } else {
        bytes
    };
    let parsed = parse::parse(tool, head, current);
    (parsed.identity.value().map(str::to_owned), parsed.cwd)
}

impl Candidate {
    fn read(&self, tool: Tool, tail: bool, current: impl Fn() -> bool) -> io::Result<Conversation> {
        let mut file = self.open()?;
        let max = if tail { PREVIEW } else { HEAD };
        if tail && self.size > max {
            file.seek(SeekFrom::End(-(max as i64)))?;
        }
        let mut bytes = Vec::new();
        file.take(max).read_to_end(&mut bytes)?;
        let mut slice = bytes.as_slice();
        if self.size > max {
            slice = if tail {
                slice
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(&[][..], |i| &slice[i + 1..])
            } else {
                complete_head(slice)
            };
        }
        let mut data = parse::parse(tool, slice, current);
        data.limited |= self.size > max;
        Ok(data)
    }

    pub(super) fn open(&self) -> io::Result<File> {
        if !local(&self.path) || !self.path.parent().is_some_and(directory) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let meta = fs::symlink_metadata(&self.path)?;
        if is_link(&meta) || !meta.is_file() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = options.open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || is_link(&meta)
            || meta.len() != self.size
            || meta.modified().unwrap_or(SystemTime::UNIX_EPOCH) != self.modified
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }
}

impl Entry {
    pub(super) fn agent_source(&self) -> Option<crate::subagents::Source> {
        if self.parent_id.is_some()
            || !crate::subagents::native_filename(
                self.tool,
                &self.file.path,
                self.native_id.as_deref()?,
            )
        {
            return None;
        }
        Some(crate::subagents::Source {
            tool: self.tool,
            root: self.root.clone(),
            cwd: self.cwd.clone()?,
            parent: self.native_id.clone()?,
            file: self.file.path.clone(),
        })
    }
    pub(super) fn belongs_to(&self, root: &Path) -> bool {
        same_directory(&self.root, root)
    }
    pub(super) fn verified_header(&self, id: &str) -> Option<Conversation> {
        self.file
            .read(self.tool, false, || true)
            .ok()
            .filter(|head| {
                head.identity.value() == Some(id)
                    && head.cwd == self.cwd
                    && head.parent_id.is_none()
            })
    }
}

pub(crate) fn same_directory(cwd: &Path, project: &Path) -> bool {
    if !cfg!(windows) || cwd == project {
        return cwd == project;
    }
    fn plain(path: &Path) -> &Path {
        path.to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map(Path::new)
            .unwrap_or(path)
    }
    plain(cwd)
        .as_os_str()
        .eq_ignore_ascii_case(plain(project).as_os_str())
}

pub(super) fn scan(sources: &Sources, project: Option<&Path>, current: impl Fn() -> bool) -> Index {
    let mut index = Index::default();
    let zone = jiff::tz::TimeZone::system();
    for (slot, tool) in TOOLS.into_iter().enumerate() {
        let Some(root) = sources.get(tool) else {
            continue;
        };
        let stats = &mut index.stats[slot];
        let native_source = super::resume::native_source(tool, root, sources.home(tool));
        let mut files = collect(root, stats, &current);
        if files.len() > MAX_FILES {
            stats.limited = true;
            files.truncate(MAX_FILES);
        }
        for file in files {
            if !current() {
                return Index::default();
            }
            let Ok(head) = file.read(tool, false, &current) else {
                stats.skipped += 1;
                continue;
            };
            if let Some(project) = project
                && !head
                    .cwd
                    .as_ref()
                    .is_some_and(|cwd| same_directory(cwd, project))
            {
                continue;
            }
            let first = head
                .turns
                .iter()
                .find(|t| t.user)
                .or_else(|| head.turns.front());
            if first.is_none() && head.parent_id.is_none() && (!head.limited || head.cwd.is_none())
            {
                if head.malformed != 0 || head.limited {
                    stats.skipped += 1;
                }
                continue;
            }
            let title = first
                .map(|t| {
                    t.text
                        .chars()
                        .take(100)
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let when = jiff::Timestamp::try_from(file.modified)
                .map(|ts| {
                    ts.to_zoned(zone.clone())
                        .strftime("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mut key = DefaultHasher::new();
            tool.command().hash(&mut key);
            file.path.hash(&mut key);
            index.entries.push(Entry {
                id: key.finish(),
                tool,
                title,
                when,
                root: root.to_owned(),
                native_source,
                parent_id: head.parent_id,
                agent_count: 0,
                native_id: head.identity.value().map(str::to_owned),
                cwd: head.cwd,
                file,
            });
            stats.shown += 1;
        }
    }
    // 列表分组不改变用量输入，缺失、重名、循环或跨目录的父链保留为独立的只读记录。
    let roots: Vec<_> = index
        .entries
        .iter()
        .map(|e| root_session(e, &index.entries))
        .collect();
    for root in roots.iter().flatten() {
        index.entries[*root].agent_count += 1;
    }
    let mut visible = Vec::new();
    for (entry, root) in index.entries.into_iter().zip(roots) {
        if root.is_some() {
            index.related.push(entry);
        } else {
            visible.push(entry);
        }
    }
    index.stats[0].shown -= index.related.len();
    index.entries = visible;
    index
        .entries
        .sort_by_key(|item| std::cmp::Reverse(item.file.modified));
    index
}

fn root_session(item: &Entry, entries: &[Entry]) -> Option<usize> {
    let mut parent = item.parent_id.as_deref()?;
    let child_id = item.native_id.as_deref()?;
    if !crate::subagents::native_filename(item.tool, &item.file.path, child_id)
        || entries.iter().any(|other| {
            other.id != item.id && other.tool == item.tool && other.native_id == item.native_id
        })
    {
        return None;
    }
    let cwd = item.cwd.as_deref()?;
    // 每个来源至多 80 条，无须维护另一份可变索引。
    for _ in 0..crate::subagents::MAX_GENERATIONS {
        let mut matches = entries.iter().enumerate().filter(|(_, entry)| {
            entry.tool == Tool::Codex && entry.native_id.as_deref() == Some(parent)
        });
        let (index, entry) = matches.next()?;
        if matches.next().is_some() || !same_directory(cwd, entry.cwd.as_deref()?) {
            return None;
        }
        if let Some(next) = &entry.parent_id {
            parent = next;
        } else {
            return entry.agent_source().map(|_| index);
        }
    }
    None
}

pub(super) fn preview(item: &Entry, current: impl Fn() -> bool) -> io::Result<Conversation> {
    item.file.read(item.tool, true, current)
}
