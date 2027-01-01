mod catalog;
pub(super) use catalog::{catalog, search};

use super::parse::{self, Conversation};
use crate::{
    files::is_link,
    local_fs::{local_metadata, local_path},
    model::Tool,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) const TOOLS: [Tool; 2] = [Tool::Codex, Tool::Claude];
pub(super) const ARCHIVE_TOOLS: [Tool; 3] = [Tool::Codex, Tool::Claude, Tool::Agy];
const MAX_VISITS: usize = 8192;
pub(super) const HEAD: u64 = 192 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) extra: std::collections::BTreeMap<super::adapters::Kind, Extra>,
    codex: Option<PathBuf>,
    claude: Option<PathBuf>,
    // 停用的路径单独保留。旧版只读取 codex/claude，回退时也不会继续索引停用的目录。
    #[serde(skip_serializing_if = "Option::is_none")]
    disabled_codex: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disabled_claude: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_home: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    claude_home: Option<PathBuf>,
    // 用户保存、停用或清除过该来源后不再自动探测默认目录。
    #[serde(skip_serializing_if = "is_false")]
    codex_explicit: bool,
    #[serde(skip_serializing_if = "is_false")]
    claude_explicit: bool,
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    extra_explicit: std::collections::BTreeSet<super::adapters::Kind>,
    // 发行版用户主目录的 UNC 路径，每个发行版一项。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wsl: Vec<PathBuf>,
    // 用户移除过的发行版不再自动加入。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    wsl_removed: Vec<String>,
}

/// 一个工具的一处历史目录。`native` 表示它就是 CLI 在该环境中实际使用的目录。
pub(super) struct Root {
    pub path: PathBuf,
    pub native: bool,
}

fn same_distro(home: &Path, name: &str) -> bool {
    crate::wsl::unc(home).is_some_and(|(distro, _)| distro.eq_ignore_ascii_case(name))
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Extra {
    pub path: PathBuf,
    pub enabled: bool,
}

impl Sources {
    pub(crate) fn import_locations(&mut self, data: &serde_json::Value) -> usize {
        let sources = &data["historySourceSettings"];
        let mut skipped = 0;
        for (tool, name, folder) in [
            (Tool::Codex, "codex", "sessions"),
            (Tool::Claude, "claude", "projects"),
        ] {
            let source = &sources[name];
            let root = data[format!("{name}HookConfigDir")]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| source["activeInstance"]["locations"]["configRoot"].as_str());
            if let Some(root) = root {
                let path = Path::new(root).join(folder);
                if !directory(&path) {
                    skipped += 1;
                    continue;
                }
                self.set(tool, Some(path));
            }
            if source["enabled"] == false {
                self.disable(tool);
            }
        }
        for kind in super::adapters::Kind::ALL {
            let source = &sources[kind.id()];
            let slot = if kind.database() {
                "sessionDb"
            } else if kind.config_root() {
                "configRoot"
            } else {
                "sessionRoot"
            };
            let path = source["activeInstance"]["locations"][slot]
                .as_str()
                .map(PathBuf::from)
                .or_else(|| {
                    if kind == super::adapters::Kind::Grok {
                        data["grokHookConfigDir"]
                            .as_str()
                            .map(|s| Path::new(s).join("sessions"))
                    } else {
                        None
                    }
                });
            if let Some(path) = path {
                if !local(&path) || !kind.valid(&path) {
                    skipped += 1;
                    continue;
                }
                self.extra.insert(
                    kind,
                    Extra {
                        path,
                        enabled: source["enabled"].as_bool().unwrap_or(true),
                    },
                );
                self.extra_explicit.insert(kind);
            }
        }
        skipped
    }

    pub fn valid(&self) -> bool {
        self.extra.values().all(|v| local(&v.path))
            && TOOLS.into_iter().all(|tool| {
                (self.get(tool).is_none() || self.disabled(tool).is_none())
                    && self.configured(tool).is_none_or(local)
                    && self
                        .home(tool)
                        .is_none_or(crate::model::cli_home::valid_parent)
            })
            // 其他平台没有 WSL，保留随配置带来的条目但不使用。
            && (!cfg!(windows)
                || self.wsl.iter().all(|home| {
                    crate::wsl::unc(home).is_some()
                        && crate::model::cli_home::valid_parent(home)
                }))
    }
    pub(super) fn wsl_homes(&self) -> &[PathBuf] {
        if cfg!(windows) { &self.wsl } else { &[] }
    }
    pub(super) fn wsl_decided(&self, distro: &str) -> bool {
        self.wsl.iter().any(|home| same_distro(home, distro))
            || self
                .wsl_removed
                .iter()
                .any(|name| name.eq_ignore_ascii_case(distro))
    }
    pub(super) fn add_wsl(&mut self, home: PathBuf) -> bool {
        let Some((distro, _)) = crate::wsl::unc(&home) else {
            return false;
        };
        if !crate::model::cli_home::valid_parent(&home) {
            return false;
        }
        self.wsl.retain(|old| !same_distro(old, &distro));
        self.wsl_removed
            .retain(|name| !name.eq_ignore_ascii_case(&distro));
        self.wsl.push(home);
        true
    }
    pub(super) fn remove_wsl(&mut self, distro: &str) {
        self.wsl.retain(|home| !same_distro(home, distro));
        if !self.wsl_decided(distro) {
            self.wsl_removed.push(distro.to_owned());
        }
    }
    // 为此工具指定了同一发行版内的 CLI Home 时，读取那里的记录。
    fn wsl_home(&self, tool: Tool, home: &Path) -> PathBuf {
        let distro = crate::wsl::unc(home).map(|(distro, _)| distro);
        self.home(tool)
            .filter(|own| distro.is_some_and(|name| same_distro(own, &name)))
            .unwrap_or(home)
            .to_owned()
    }
    pub(super) fn roots(&self, tool: Tool) -> Vec<Root> {
        let mut roots = Vec::new();
        if let Some(path) = self.get(tool) {
            roots.push(Root {
                path: path.to_owned(),
                native: super::native_source(tool, path, self.home(tool)),
            });
        }
        for home in self.wsl_homes() {
            let home = self.wsl_home(tool, home);
            if let Some(path) = crate::model::cli_home::history_dir(tool, Some(&home)) {
                roots.push(Root {
                    path,
                    native: self.home(tool).is_none_or(|own| same_directory(own, &home)),
                });
            }
        }
        roots
    }
    /// CLI 在给定环境中运行时使用的历史目录；尚未加入或配置冲突时返回 None。
    pub(crate) fn root_in(&self, tool: Tool, place: Option<&crate::wsl::Place>) -> Option<PathBuf> {
        if let Some(kind) = super::adapters::Kind::from_tool(tool) {
            let Some(place) = place else {
                if let Some(extra) = self.extra.get(&kind) {
                    return (extra.enabled && kind.valid(&extra.path)).then(|| extra.path.clone());
                }
                return kind.detect();
            };
            let distro = place.distro.as_deref()?;
            let home = self
                .wsl_homes()
                .iter()
                .find(|home| same_distro(home, distro))?;
            let sub = match tool {
                Tool::Agy => ".gemini/antigravity-cli",
                Tool::Pi => ".pi/agent/sessions",
                Tool::Omp => ".omp/agent/sessions",
                Tool::Kimi => ".kimi-code",
                Tool::Grok => ".grok/sessions",
                Tool::OpenCode => ".local/share/opencode/opencode.db",
                _ => return None,
            };
            let path = home.join(sub);
            return crate::wsl::metadata(&path).map(|_| path);
        }
        let Some(place) = place else {
            return self.get(tool).map(Path::to_owned);
        };
        if let Some(own) = self.home(tool)
            && crate::wsl::unc(own).is_none()
            && place.translate(own).is_some()
        {
            return self
                .get(tool)
                .filter(|path| super::native_source(tool, path, Some(own)))
                .map(Path::to_owned);
        }
        let distro = place.distro.as_deref()?;
        self.roots(tool)
            .into_iter()
            .find(|root| root.native && same_distro(&root.path, distro))
            .map(|root| root.path)
    }
    pub(crate) fn has(&self, tool: Tool) -> bool {
        self.get(tool).is_some() || TOOLS.contains(&tool) && !self.wsl_homes().is_empty()
    }
    pub(crate) fn home(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Codex => self.codex_home.as_deref(),
            Tool::Claude => self.claude_home.as_deref(),
            _ => None,
        }
    }
    // Hook 与历史共享用户确认的配置根，不把历史读取位置注入新终端的环境变量。
    pub(crate) fn hook_home(&self, tool: Tool) -> Option<&Path> {
        let root = self.get(tool)?;
        let home = self.home(tool);
        if super::native_source(tool, root, home) {
            return home;
        }
        let parent = root.parent()?.parent()?;
        (crate::model::cli_home::valid_parent(parent)
            && super::native_source(tool, root, Some(parent)))
        .then_some(parent)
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
    fn disabled(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Codex => self.disabled_codex.as_deref(),
            Tool::Claude => self.disabled_claude.as_deref(),
            _ => None,
        }
    }
    pub(super) fn configured(&self, tool: Tool) -> Option<&Path> {
        self.get(tool).or_else(|| self.disabled(tool))
    }
    pub(super) fn disable(&mut self, tool: Tool) {
        match tool {
            Tool::Codex if self.codex.is_some() => {
                self.disabled_codex = self.codex.take();
                self.codex_explicit = true;
            }
            Tool::Claude if self.claude.is_some() => {
                self.disabled_claude = self.claude.take();
                self.claude_explicit = true;
            }
            _ => {}
        }
    }
    pub(crate) fn set(&mut self, tool: Tool, path: Option<PathBuf>) {
        match tool {
            Tool::Codex => {
                self.codex = path;
                self.disabled_codex = None;
                self.codex_explicit = true;
            }
            Tool::Claude => {
                self.claude = path;
                self.disabled_claude = None;
                self.claude_explicit = true;
            }
            _ => {}
        }
    }
    pub(super) fn can_adopt(&self, tool: Tool) -> bool {
        match tool {
            Tool::Codex => {
                !self.codex_explicit && self.codex.is_none() && self.disabled_codex.is_none()
            }
            Tool::Claude => {
                !self.claude_explicit && self.claude.is_none() && self.disabled_claude.is_none()
            }
            _ => false,
        }
    }
    // 自动探测只补空位，不视为用户保存；用户之后清除时仍可被记录为显式决定。
    pub(super) fn adopt(&mut self, tool: Tool, path: PathBuf) -> bool {
        if !self.can_adopt(tool) {
            return false;
        }
        match tool {
            Tool::Codex => self.codex = Some(path),
            Tool::Claude => self.claude = Some(path),
            _ => return false,
        }
        true
    }
    pub(super) fn can_adopt_extra(&self, kind: super::adapters::Kind) -> bool {
        !self.extra_explicit.contains(&kind) && !self.extra.contains_key(&kind)
    }
    pub(super) fn adopt_extra(&mut self, kind: super::adapters::Kind, path: PathBuf) -> bool {
        if !self.can_adopt_extra(kind) {
            return false;
        }
        self.extra.insert(
            kind,
            Extra {
                path,
                enabled: true,
            },
        );
        true
    }
    pub(super) fn set_extra(&mut self, kind: super::adapters::Kind, path: Option<PathBuf>) {
        if let Some(path) = path {
            self.extra.insert(
                kind,
                Extra {
                    path,
                    enabled: true,
                },
            );
        } else {
            self.extra.remove(&kind);
        }
        self.extra_explicit.insert(kind);
    }
    pub(super) fn disable_extra(&mut self, kind: super::adapters::Kind) {
        if let Some(v) = self.extra.get_mut(&kind) {
            v.enabled = false;
            self.extra_explicit.insert(kind);
        }
    }
    pub(crate) fn empty(&self) -> bool {
        self.codex.is_none()
            && self.claude.is_none()
            && self.wsl_homes().is_empty()
            && !self.extra.values().any(|v| v.enabled)
    }
}

#[derive(Clone, Default)]
pub(super) struct Stats {
    pub unavailable: bool,
    pub skipped: usize,
    pub limited: bool,
    pub shown: usize,
}

#[derive(Clone, Default)]
pub(super) struct Index {
    pub stats: [Stats; 13],
    pub entries: Vec<Entry>,
    pub related: Vec<Entry>,
}

impl Index {
    // 仅用于首次扫描期间的只读首屏。最终索引会重新判断父链、排序与数量。
    pub(super) fn preview(
        entries: &[Entry],
        tool: Option<Tool>,
        cwd: Option<&Path>,
    ) -> Option<Self> {
        let mut index = Self::default();
        for item in entries
            .iter()
            .filter(|item| {
                tool.is_none_or(|tool| item.adapter.is_none() && item.tool == tool)
                    && cwd.is_none_or(|path| {
                        item.cwd.as_deref().is_some_and(|p| same_directory(path, p))
                    })
            })
            .take(20)
        {
            index.entries.push(item.clone());
        }
        if index.entries.is_empty() {
            return None;
        }
        index
            .entries
            .sort_by_key(|item| std::cmp::Reverse(item.file.modified));
        index.stats[0].shown = index
            .entries
            .iter()
            .filter(|e| e.adapter.is_none() && e.tool == Tool::Codex)
            .count();
        catalog::group(&mut index);
        Some(index)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub(super) adapter: Option<super::adapters::Kind>,
    pub id: u64,
    pub tool: Tool,
    pub title: String,
    pub when: String,
    pub cwd: Option<PathBuf>,
    pub native_id: Option<String>,
    pub parent_id: Option<String>,
    pub root_id: Option<u64>,
    pub agent_count: usize,
    pub message_count: usize,
    pub partial: bool,
    #[serde(skip)]
    pub(super) spans: std::sync::Arc<[std::ops::Range<u64>]>,
    pub native_source: bool,
    pub(super) root: PathBuf,
    pub(super) file: Candidate,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Candidate {
    pub(super) path: PathBuf,
    // 目录枚举不逐项开文件。只有索引后的记录绑定到读取时的卷与文件 ID。
    pub(super) file_id: Option<(u64, u64)>,
    pub(super) modified: SystemTime,
    pub(super) size: u64,
}

fn local(path: &Path) -> bool {
    path.file_name().is_some() && local_path(path)
}

pub(super) fn directory(path: &Path) -> bool {
    local(path) && local_metadata(path).is_some_and(|m| m.is_dir())
}

fn collect_wsl(root: &Path, stats: &mut Stats) -> Vec<Candidate> {
    let Ok((found, partial)) = crate::wsl::find_records(root, 5) else {
        stats.unavailable = true;
        return Vec::new();
    };
    stats.limited |= partial || found.len() > MAX_VISITS;
    let ignored = ["history.jsonl", "session_index.jsonl"].map(|name| root.join(name));
    found
        .into_iter()
        .filter(|item| !ignored.contains(&item.path))
        .take(MAX_VISITS)
        .map(|item| Candidate {
            path: item.path,
            file_id: None,
            modified: item.modified,
            size: item.size,
        })
        .collect()
}

fn collect(root: &Path, stats: &mut Stats, current: &impl Fn() -> bool) -> Vec<Candidate> {
    if crate::wsl::unc(root).is_some() {
        return collect_wsl(root, stats);
    }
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
                    file_id: None,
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

// 价格识别和今日统计共用来源枚举，不建标题、预览或父子树。
pub(super) fn price_files(
    sources: &Sources,
    current: &impl Fn() -> bool,
) -> (Vec<(Tool, Candidate)>, bool) {
    let mut files = Vec::new();
    let mut stats = Stats::default();
    for tool in TOOLS {
        for root in sources.roots(tool) {
            let found = collect(&root.path, &mut stats, current);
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
    if tool == Tool::Claude
        && parsed.cwd.is_none()
        && let Some((id, cwd)) = parse::claude_origin(head)
    {
        return (Some(id), Some(cwd));
    }
    (parsed.identity.value().map(str::to_owned), parsed.cwd)
}

impl Candidate {
    fn header(
        &self,
        file: &mut File,
        tool: Tool,
        current: impl Fn() -> bool,
    ) -> io::Result<Conversation> {
        let mut bytes = Vec::new();
        file.take(HEAD).read_to_end(&mut bytes)?;
        let slice = if self.size > HEAD {
            complete_head(&bytes)
        } else {
            &bytes
        };
        let mut data = parse::parse(tool, slice, &current);
        // Claude 的首条用户记录可能在文件快照之后，Codex 指令也可能把
        // session_meta 本身撑过 HEAD。仅缺失身份时继续读取，仍拒绝半行。
        let limit = self.size.min(super::transcript::LINE_LIMIT as u64);
        while (bytes.len() as u64) < limit
            && (data.identity.value().is_none() || data.cwd.is_none())
        {
            if !current() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let offset = bytes.len() as u64;
            let next = offset.min(limit - offset);
            if next == 0 || file.take(next).read_to_end(&mut bytes)? as u64 != next {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let slice = if self.size > bytes.len() as u64 {
                complete_head(&bytes)
            } else {
                &bytes
            };
            data = parse::extended_header(tool, slice, &current);
        }
        data.cwd = data.cwd.map(|dir| crate::wsl::record_dir(&self.path, dir));
        data.limited |= self.size > HEAD;
        Ok(data)
    }

    pub(super) fn open(&self) -> io::Result<File> {
        let path = &self.path;
        if !local(path) && crate::wsl::unc(path).is_none() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let file = open_regular(path)?;
        self.verify(&file)?;
        Ok(file)
    }

    pub(super) fn verify(&self, file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        // 发行版报告的时间经 9P 后可能丢失秒以下的精度。
        let same_time = modified == self.modified
            || crate::wsl::unc(&self.path).is_some()
                && modified
                    .duration_since(self.modified)
                    .unwrap_or_else(|err| err.duration())
                    < std::time::Duration::from_secs(1);
        if !meta.is_file() || is_link(&meta) || meta.len() != self.size || !same_time {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(expected) = self.file_id
            && crate::files::text_buffer::identity(file)?.0 != expected
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub(super) use crate::platform::files::open_regular;

#[cfg(not(target_os = "macos"))]
pub(super) fn open_regular(path: &Path) -> io::Result<File> {
    let wsl = crate::wsl::unc(path).is_some();
    if !wsl && !path.parent().is_some_and(directory) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let meta = fs::symlink_metadata(path)?;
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
    options.open(path)
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.file.path
    }

    pub(super) fn agent_source(&self) -> Option<crate::subagents::Source> {
        if self.parent_id.is_some() {
            return None;
        }
        let id = self.native_id.as_deref()?;
        if self.adapter.is_some() {
            if !crate::subagents::extra_live(self.tool)
                || !crate::subagents::valid_live_id(self.tool, id)
            {
                return None;
            }
        } else if !crate::subagents::native_filename(self.tool, &self.file.path, id) {
            return None;
        }
        Some(crate::subagents::Source {
            tool: self.tool,
            root: self.root.clone(),
            cwd: self.cwd.clone()?,
            parent: id.to_owned(),
            file: self.file.path.clone(),
        })
    }
    pub(super) fn belongs_to(&self, root: &Path) -> bool {
        same_directory(&self.root, root)
    }
    pub(super) fn verify_relation(&self, file: &mut File) -> bool {
        use std::io::Seek;
        if self.tool != Tool::Codex || self.root_id.is_none() && self.agent_count == 0 {
            return true;
        }
        let Ok(head) = self.file.header(file, self.tool, || true) else {
            return false;
        };
        file.rewind().is_ok()
            && self.native_id.is_some()
            && head.identity.value() == self.native_id.as_deref()
            && self.cwd == head.cwd
            && self.parent_id == head.parent_id
    }
    pub(super) fn verified_header(&self, id: &str) -> Option<Conversation> {
        let mut file = self.file.open().ok()?;
        let head = self.file.header(&mut file, self.tool, || true).ok()?;
        self.file.verify(&file).ok()?;
        (head.identity.value() == Some(id) && head.cwd == self.cwd && head.parent_id.is_none())
            .then_some(head)
    }
}

#[cfg(target_os = "macos")]
pub(crate) use crate::platform::paths::same_path as same_directory;

#[cfg(not(target_os = "macos"))]
pub(crate) fn same_directory(cwd: &Path, project: &Path) -> bool {
    if !cfg!(windows) || cwd == project {
        return cwd == project;
    }
    // 发行版名称不分大小写，其中的路径区分大小写。
    match (crate::wsl::unc(cwd), crate::wsl::unc(project)) {
        (Some(a), Some(b)) => return a.0.eq_ignore_ascii_case(&b.0) && a.1 == b.1,
        (None, None) => {}
        _ => return false,
    }
    fn plain(path: &Path) -> &Path {
        path.to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map(Path::new)
            .unwrap_or(path)
    }
    let mut right = plain(project).components();
    plain(cwd).components().all(|a| {
        right
            .next()
            .is_some_and(|b| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
    }) && right.next().is_none()
}

#[cfg(windows)]
#[test]
fn handoff_windows_paths_match_case_and_separators_but_not_siblings() {
    let cwd = Path::new(r"\\?\F:\Work\项目");
    assert!(same_directory(cwd, Path::new("f:/work/项目/")));
    assert!(!same_directory(cwd, Path::new("f:/work/项目/child")));
    assert!(!same_directory(cwd, Path::new("f:/work/项目2")));
    assert!(!same_directory(cwd, Path::new("g:/work/项目")));
}

#[cfg(test)]
pub(super) fn scan(
    sources: &Sources,
    project: Option<&Path>,
    current: impl Fn() -> bool + Sync,
) -> Index {
    catalog(sources, project, Index::default(), current, |_, _, _| {})
}
