//! 仅查找用户选定的本机历史目录。目录和文件名是候选条件，不是会话身份证明。
use crate::{
    files::is_link,
    local_fs::{local_drive_metadata, local_path},
    model::Tool,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_ENTRIES: usize = 8192;
const MAX_FILES: usize = 96;
const MAX_USAGE: usize = 512;
pub(crate) const MAX_GENERATIONS: usize = 8;
const HEADER: u64 = 256 * 1024;
const PROBE: u64 = 64 * 1024;
const PREVIEW: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Source {
    pub(crate) tool: Tool,
    pub(crate) root: PathBuf,
    pub(crate) cwd: PathBuf,
    pub(crate) parent: String,
    pub(crate) file: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Child {
    pub(crate) id: String,
    pub(crate) parent: String,
    pub(crate) name: String,
    pub(crate) file: PathBuf,
    pub(crate) size: u64,
    pub(crate) modified: SystemTime,
    pub(crate) ended: bool,
    // 从根会话到直接上级之间的中间记录，打开时逐级重验，不能只信列表的 parent。
    pub(crate) ancestors: Vec<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Listing {
    pub(crate) items: Vec<Child>,
    pub(crate) limited: bool,
}

fn require(condition: bool) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(ErrorKind::InvalidData.into())
    }
}

fn check(current: &impl Fn() -> bool) -> io::Result<()> {
    if current() {
        Ok(())
    } else {
        Err(ErrorKind::Interrupted.into())
    }
}

pub(crate) fn extra_live(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Agy | Tool::Pi | Tool::Kimi | Tool::Grok | Tool::OpenCode
    )
}

pub(crate) fn valid_live_id(tool: Tool, id: &str) -> bool {
    match tool {
        Tool::Claude | Tool::Codex | Tool::Agy => crate::session_history::valid_id(id),
        Tool::OpenCode => id.strip_prefix("ses_").is_some_and(|s| {
            !s.is_empty() && s.len() <= 124 && s.bytes().all(|b| b.is_ascii_alphanumeric())
        }),
        Tool::Pi | Tool::Kimi | Tool::Grok => valid_child(id),
        _ => false,
    }
}

pub(super) fn valid_child(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn metadata(path: &Path) -> Option<fs::Metadata> {
    local_drive_metadata(path).or_else(|| crate::wsl::metadata(path))
}

// Windows 版 CLI 可能将规范化的工作目录写作 \\?\C:\...。仅供比较，不据此访问磁盘。
fn project_path(path: &Path) -> Option<&Path> {
    if crate::wsl::unc(path).is_some() {
        return Some(path);
    }
    #[cfg(windows)]
    let raw = path.to_str()?;
    #[cfg(windows)]
    let path = Path::new(raw.strip_prefix(r"\\?\").unwrap_or(raw));
    local_path(path).then_some(path)
}

// `file` 是记录所在的文件；发行版内的记录写的是 Linux 路径，先换算再比较。
pub(crate) fn same_cwd(raw: &str, file: &Path, expected: &Path) -> bool {
    let normalized =
        crate::wsl::unc(expected).and_then(|(_, dir)| crate::wsl::linux_to_drive(&dir));
    let expected = normalized.as_deref().unwrap_or(expected);
    project_path(&crate::wsl::record_dir(file, raw.into()))
        .zip(project_path(expected))
        .is_some_and(|(a, b)| crate::session_history::same_directory(a, b))
}

fn folder(path: &Path) -> bool {
    path.file_name().is_some() && metadata(path).is_some_and(|m| m.is_dir())
}

fn open(root: &Path, path: &Path) -> io::Result<File> {
    if !path.starts_with(root) || !metadata(path).is_some_and(|m| m.is_file()) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "macos")]
    let file = crate::platform::files::open_regular(path)?;
    #[cfg(not(target_os = "macos"))]
    let file = {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        options.open(path)?
    };
    let meta = file.metadata()?;
    require(meta.is_file() && !is_link(&meta))?;
    Ok(file)
}

fn stem(file: &Path) -> Option<&str> {
    file.file_name()?.to_str()?.strip_suffix(".jsonl")
}

pub(crate) fn native_filename(tool: Tool, path: &Path, id: &str) -> bool {
    stem(path).is_some_and(|name| parent_name(tool, name, id))
}

fn parent_name(tool: Tool, name: &str, id: &str) -> bool {
    match tool {
        Tool::Claude => name == id,
        Tool::Codex => {
            name.starts_with("rollout-") && name.strip_suffix(id).is_some_and(|s| s.ends_with('-'))
        }
        _ => false,
    }
}

// 找父记录时仅比对文件名。轮询只检查最近的一批候选，不顺着链接或历史中的路径继续找。
fn candidates(
    start: &Path,
    depth: usize,
    accept: impl Fn(&str) -> bool,
    current: &impl Fn() -> bool,
) -> io::Result<(Vec<PathBuf>, bool)> {
    recent(start, depth, MAX_FILES, accept, current)
}

fn recent(
    start: &Path,
    depth: usize,
    max: usize,
    accept: impl Fn(&str) -> bool,
    current: &impl Fn() -> bool,
) -> io::Result<(Vec<PathBuf>, bool)> {
    if crate::wsl::unc(start).is_some() {
        let (found, mut limited) = crate::wsl::find_records(start, depth + 1)?;
        check(current)?;
        let mut paths: Vec<_> = found
            .into_iter()
            .map(|item| item.path)
            .filter(|path| stem(path).is_some_and(&accept))
            .collect();
        limited |= paths.len() > max;
        paths.truncate(max);
        return Ok((paths, limited));
    }
    let mut pending = vec![(start.to_owned(), depth)];
    let mut found = Vec::new();
    let mut visited = 0;
    let mut limited = false;
    'walk: while let Some((dir, remaining)) = pending.pop() {
        check(current)?;
        if !folder(&dir) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let first_new = pending.len();
        for entry in fs::read_dir(&dir)? {
            check(current)?;
            if visited >= MAX_ENTRIES {
                limited = true;
                break 'walk;
            }
            visited += 1;
            let Ok(entry) = entry else {
                limited = true;
                continue;
            };
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                limited = true;
                continue;
            };
            if is_link(&meta) || !local_path(&path) {
                continue;
            }
            if meta.is_file() && stem(&path).is_some_and(&accept) {
                found.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path));
            } else if meta.is_dir()
                && remaining > 0
                && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    !n.starts_with('.')
                        && !matches!(n, "node_modules" | "subagents" | "tool-results")
                })
            {
                pending.push((path, remaining - 1));
            }
        }
        // Codex 的年/月/日分层按倒序访问，碰到上限也优先覆盖最近记录。
        pending[first_new..].sort_unstable();
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    limited |= found.len() > max;
    Ok((
        found.into_iter().take(max).map(|(_, p)| p).collect(),
        limited,
    ))
}

pub(crate) fn locate(
    tool: Tool,
    root: &Path,
    cwd: &Path,
    parent: &str,
    current: impl Fn() -> bool,
) -> io::Result<Source> {
    if extra_live(tool) {
        return locate_extra(tool, root, cwd, parent, &current);
    }
    require(matches!(tool, Tool::Codex | Tool::Claude) && project_path(cwd).is_some())?;
    require(crate::session_history::valid_id(parent))?;
    let mut paths = if crate::wsl::unc(root).is_some() {
        let pattern = if tool == Tool::Claude {
            format!("{parent}.jsonl")
        } else {
            format!("*{parent}.jsonl")
        };
        let (found, limited) = crate::wsl::find_named_records(root, 5, &pattern)?;
        check(&current)?;
        let paths: Vec<_> = found
            .into_iter()
            .map(|item| item.path)
            .filter(|path| stem(path).is_some_and(|name| parent_name(tool, name, parent)))
            .collect();
        require(paths.len() == 1 || (!limited && paths.is_empty()))?;
        paths
    } else {
        let (paths, limited) =
            candidates(root, 4, |name| parent_name(tool, name, parent), &current)?;
        require(!limited && paths.len() <= 1)?;
        paths
    };
    let source = Source {
        tool,
        root: root.to_owned(),
        cwd: cwd.to_owned(),
        parent: parent.to_owned(),
        file: paths.pop().ok_or(ErrorKind::NotFound)?,
    };
    check(&current)?;
    linked_parent(&source)?;
    Ok(source)
}

/// Claude Code 按工作目录命名的项目文件夹：字母数字以外都换成横线。
fn claude_folder(root: &Path, cwd: &Path) -> Option<PathBuf> {
    let name = if crate::wsl::unc(root).is_some() {
        crate::wsl::unc(cwd)
            .map(|(_, dir)| dir)
            .or_else(|| crate::wsl::drive_to_linux(cwd))?
    } else {
        project_path(cwd)?.to_str()?.to_owned()
    };
    let name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(root.join(name))
}

/// 已知会话编号时直接打开对应文件，不遍历所有项目。目录、编号与父链照常核对。
pub(crate) fn locate_named(tool: Tool, root: &Path, cwd: &Path, id: &str) -> Option<Source> {
    if tool == Tool::Agy {
        return locate(tool, root, cwd, id, || true).ok();
    }
    let source = Source {
        tool,
        root: root.to_owned(),
        cwd: cwd.to_owned(),
        parent: id.to_owned(),
        file: claude_folder(root, cwd)?.join(format!("{id}.jsonl")),
    };
    if tool == Tool::Claude && valid_child(id) && linked_parent(&source).is_ok() {
        return Some(source);
    }
    locate(tool, root, cwd, id, || true).ok()
}

/// 会话编号，与它的每句提问和时刻。
pub(crate) type Said = (String, Vec<(String, i64)>);

/// Antigravity CLI 每发一句，都在 `history.jsonl` 记下文字、目录、时刻与会话编号。
/// 返回本目录下在此之后的提问，按会话归在一起。
pub(crate) fn antigravity_prompts(root: &Path, cwd: &Path, since: i64) -> io::Result<Vec<Said>> {
    const TAIL: u64 = 1024 * 1024;
    let names = [
        root.join("history.jsonl"),
        root.join("antigravity-cli").join("history.jsonl"),
    ];
    let (file, mut handle) = names
        .iter()
        .find_map(|path| Some((path, open(root, path).ok()?)))
        .ok_or(ErrorKind::NotFound)?;
    let size = handle.metadata()?.len();
    handle.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut bytes = Vec::new();
    handle.take(TAIL).read_to_end(&mut bytes)?;
    let mut found: Vec<Said> = Vec::new();
    // 从中间开始读时，第一行可能不完整，解析不出就跳过。
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        // 新会话的第一句会写两次，先写的那次还没有编号。
        let (Some(id), Some(text), Some(at)) = (
            row["conversationId"]
                .as_str()
                .filter(|id| valid_live_id(Tool::Agy, id)),
            row["display"].as_str(),
            row["timestamp"].as_i64(),
        ) else {
            continue;
        };
        if at < since
            || !row["workspace"]
                .as_str()
                .is_some_and(|dir| same_cwd(dir, file, cwd))
        {
            continue;
        }
        let said = (text.to_owned(), at);
        match found.iter_mut().find(|(known, _)| known == id) {
            Some((_, prompts)) => prompts.push(said),
            None => found.push((id.to_owned(), vec![said])),
        }
    }
    Ok(found)
}

/// 本目录下在此之后写过的主会话，新的在前。逐个核对目录与身份，不含子代理。
pub(crate) fn written_since(
    tool: Tool,
    root: &Path,
    cwd: &Path,
    since: SystemTime,
    current: &impl Fn() -> bool,
) -> io::Result<Vec<Source>> {
    require(matches!(tool, Tool::Codex | Tool::Claude))?;
    let (start, depth) = match tool {
        Tool::Claude => (claude_folder(root, cwd).ok_or(ErrorKind::NotFound)?, 0),
        _ => (root.to_owned(), 3),
    };
    let id = |name: &str| -> Option<String> {
        let at = name.len().checked_sub(36)?;
        let id = name.get(at..).filter(|id| valid_child(id))?;
        parent_name(tool, name, id).then(|| id.to_owned())
    };
    let mut found = Vec::new();
    if crate::wsl::unc(&start).is_some() {
        let (records, _) = crate::wsl::find_records(&start, depth + 1)?;
        for item in records {
            check(current)?;
            let Some(parent) = stem(&item.path).and_then(id) else {
                continue;
            };
            if item.modified < since {
                continue;
            }
            let source = Source {
                tool,
                root: root.to_owned(),
                cwd: cwd.to_owned(),
                parent,
                file: item.path,
            };
            if linked_parent(&source).is_ok() {
                found.push(source);
            }
        }
        return Ok(found);
    }
    let (paths, _) = candidates(&start, depth, |name| id(name).is_some(), current)?;
    for file in paths {
        check(current)?;
        if !metadata(&file).is_some_and(|m| m.modified().is_ok_and(|at| at >= since)) {
            // Windows 上文件仍被 CLI 打开时，目录里列出的时间可能是旧的，排序不可靠，逐个核对。
            continue;
        }
        let source = Source {
            tool,
            root: root.to_owned(),
            cwd: cwd.to_owned(),
            parent: stem(&file).and_then(id).ok_or(ErrorKind::InvalidData)?,
            file,
        };
        if linked_parent(&source).is_ok() {
            found.push(source);
        }
    }
    Ok(found)
}

fn locate_extra(
    tool: Tool,
    root: &Path,
    cwd: &Path,
    parent: &str,
    current: &impl Fn() -> bool,
) -> io::Result<Source> {
    require(valid_live_id(tool, parent) && project_path(cwd).is_some())?;
    let file = match tool {
        Tool::OpenCode => {
            require(metadata(root).is_some_and(|m| m.is_file()))?;
            root.to_owned()
        }
        Tool::Agy => {
            let direct = root
                .join("brain")
                .join(parent)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            let nested = root
                .join("antigravity-cli")
                .join("brain")
                .join(parent)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if open(root, &direct).is_ok() {
                direct
            } else if open(root, &nested).is_ok() {
                nested
            } else {
                return Err(ErrorKind::NotFound.into());
            }
        }
        Tool::Kimi => {
            let sessions = root.join("sessions");
            require(folder(&sessions))?;
            let mut found = Vec::new();
            for entry in fs::read_dir(&sessions)?.take(512) {
                check(current)?;
                let Ok(entry) = entry else { continue };
                let Ok(meta) = entry.metadata() else { continue };
                if is_link(&meta) || !meta.is_dir() {
                    continue;
                }
                let wire = entry
                    .path()
                    .join(parent)
                    .join("agents")
                    .join("main")
                    .join("wire.jsonl");
                if open(root, &wire).is_ok() {
                    found.push(wire);
                }
            }
            require(found.len() <= 1)?;
            found.pop().ok_or(ErrorKind::NotFound)?
        }
        Tool::Grok => {
            let start = if folder(&root.join("sessions")) {
                root.join("sessions")
            } else {
                root.to_owned()
            };
            let (paths, _) = candidates(&start, 3, |name| name == "updates", current)?;
            let mut matched = Vec::new();
            for path in paths {
                check(current)?;
                let dir_match = path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|s| s.to_str())
                    == Some(parent);
                let summary_match = !dir_match
                    && path.parent().is_some_and(|dir| {
                        let summary = dir.join("summary.json");
                        open(root, &summary).ok().is_some_and(|f| {
                            let mut buf = Vec::new();
                            f.take(256 * 1024).read_to_end(&mut buf).is_ok()
                                && serde_json::from_slice::<Value>(
                                    buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf),
                                )
                                .ok()
                                .is_some_and(|v| {
                                    v["info"]["id"].as_str() == Some(parent)
                                        || v["id"].as_str() == Some(parent)
                                        || v["session_id"].as_str() == Some(parent)
                                })
                        })
                    });
                if (dir_match || summary_match) && open(root, &path).is_ok() {
                    matched.push(path);
                }
            }
            require(matched.len() <= 1)?;
            matched.pop().ok_or(ErrorKind::NotFound)?
        }
        Tool::Pi => {
            let start = if folder(&root.join("sessions")) {
                root.join("sessions")
            } else {
                root.to_owned()
            };
            let (paths, _) = candidates(&start, 3, |_| true, current)?;
            let mut by_name = None;
            for path in &paths {
                if let Some(s) = stem(path)
                    && (s == parent
                        || s.strip_suffix(parent)
                            .is_some_and(|pre| pre.ends_with(['_', '-'])))
                    && open(root, path).is_ok()
                {
                    by_name = Some(path.clone());
                    break;
                }
            }
            if let Some(path) = by_name {
                path
            } else {
                let mut hit = None;
                for path in paths.into_iter().take(64) {
                    check(current)?;
                    let Ok(file) = open(root, &path) else {
                        continue;
                    };
                    let mut reader = BufReader::new(file.take(64 * 1024));
                    let mut line = Vec::new();
                    for _ in 0..4 {
                        line.clear();
                        if reader.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        let raw = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line);
                        if let Ok(v) = serde_json::from_slice::<Value>(raw)
                            && v["type"] == "session"
                            && [
                                v["id"].as_str(),
                                v["sessionId"].as_str(),
                                v["session_id"].as_str(),
                            ]
                            .into_iter()
                            .flatten()
                            .any(|id| id == parent)
                        {
                            hit = Some(path.clone());
                            break;
                        }
                    }
                    if hit.is_some() {
                        break;
                    }
                }
                hit.ok_or(ErrorKind::NotFound)?
            }
        }
        _ => return Err(ErrorKind::Unsupported.into()),
    };
    Ok(Source {
        tool,
        root: root.to_owned(),
        cwd: cwd.to_owned(),
        parent: parent.to_owned(),
        file,
    })
}

pub(super) fn open_extra_parent(source: &Source) -> io::Result<File> {
    require(extra_live(source.tool) && valid_live_id(source.tool, &source.parent))?;
    open(&source.root, &source.file)
}

/// 打开用于上下文构成分析的主会话日志。
/// Antigravity 在安全边界内优先读取同目录未截断的 `transcript_full.jsonl`，不存在时回退紧凑日志。
pub(super) fn open_composition_parent(source: &Source) -> io::Result<File> {
    if source.tool == Tool::Agy {
        require(valid_live_id(source.tool, &source.parent))?;
        let full = source.file.with_file_name("transcript_full.jsonl");
        if full != source.file
            && let Ok(file) = open(&source.root, &full)
        {
            return Ok(file);
        }
        return open(&source.root, &source.file);
    }
    linked_parent(source)
}

struct Identity {
    id: String,
    parent: String,
    name: String,
    // 大文件补头只保留归属与时间，不复制 cwd、指令、密钥或消息正文。
    head: String,
}

fn short(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| {
        !s.is_empty()
            && s.len() <= 512
            && !s.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
    })
}

// 主会话没有上级，返回空串。
fn codex_parent(payload: &Value) -> io::Result<&str> {
    let spawn = &payload["source"]["subagent"]["thread_spawn"];
    let mut parent = "";
    for field in [
        &payload["parent_thread_id"],
        &payload["parentThreadId"],
        &spawn["parent_thread_id"],
        &spawn["parentThreadId"],
    ] {
        if !field.is_null() {
            let value = field
                .as_str()
                .filter(|s| valid_child(s))
                .ok_or(ErrorKind::InvalidData)?;
            require(parent.is_empty() || value == parent)?;
            parent = value;
        }
    }
    Ok(parent)
}

fn codex(row: &Value, path: &Path, cwd: &Path, parent_file: bool) -> io::Result<Identity> {
    require(row["type"] == "session_meta")?;
    let p = &row["payload"];
    let id = p["id"]
        .as_str()
        .filter(|id| valid_child(id))
        .ok_or(ErrorKind::InvalidData)?;
    require(stem(path).is_some_and(|s| parent_name(Tool::Codex, s, id)))?;
    require(
        (!parent_file && p["cwd"].is_null())
            || p["cwd"].as_str().is_some_and(|s| same_cwd(s, path, cwd)),
    )?;
    let spawn = &p["source"]["subagent"]["thread_spawn"];
    let parent = codex_parent(p)?;
    require(parent != id && parent_file == parent.is_empty())?;
    require(!parent_file || p["source"]["subagent"].is_null())?;
    let label = |key: &str| short(&p[key]).or_else(|| short(&spawn[key]));
    let agent = match (short(&p["agent_path"]), short(&spawn["agent_path"])) {
        (Some(a), Some(b)) if a != b => None,
        (a, b) => a.or(b).filter(|s| s.starts_with("/root/")),
    };
    let name = label("agent_nickname")
        .or_else(|| agent?.rsplit('/').find(|v| !v.is_empty()))
        .or_else(|| label("agent_role"))
        .unwrap_or(id);
    let timestamp = short(&p["timestamp"]).or_else(|| short(&row["timestamp"]));
    let projected = json!({
        "type":"session_meta",
        "payload":{"id":id,"parent_thread_id":parent,"agent_path":agent,"timestamp":timestamp}
    });
    Ok(Identity {
        id: id.into(),
        parent: parent.into(),
        name: name.chars().take(80).collect(),
        head: format!("{projected}\n"),
    })
}

fn claude_scope(row: &Value, source: &Source, child: Option<&str>) -> bool {
    let matches =
        |key: &str, expected: &str| row[key].is_null() || row[key].as_str() == Some(expected);
    if !matches("sessionId", &source.parent)
        || (!row["cwd"].is_null()
            && !row["cwd"]
                .as_str()
                .is_some_and(|s| same_cwd(s, &source.file, &source.cwd)))
    {
        return false;
    }
    if let Some(id) = child {
        row["isSidechain"] != false
            && matches("agentId", id)
            && matches("parentSessionId", &source.parent)
    } else {
        row["isSidechain"] != true && row["sessionId"] == source.parent && row["cwd"].is_string()
    }
}

fn claude_directory(source: &Source) -> PathBuf {
    source.file.with_extension("").join("subagents")
}

fn identity(
    file: &mut File,
    path: &Path,
    source: &Source,
    parent_file: bool,
) -> io::Result<Identity> {
    let mut input = BufReader::new(file.take(HEADER));
    let mut buf = Vec::new();
    for _ in 0..256 {
        buf.clear();
        input.read_until(b'\n', &mut buf)?;
        if buf.last() != Some(&b'\n') && input.get_ref().limit() == 0 {
            return Err(ErrorKind::FileTooLarge.into());
        }
        require(buf.last() == Some(&b'\n'))?;
        let line = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
        let row: Value = serde_json::from_slice(line).map_err(|_| ErrorKind::InvalidData)?;
        if source.tool == Tool::Codex {
            return codex(&row, path, &source.cwd, parent_file);
        }
        if !matches!(row["type"].as_str(), Some("user" | "assistant")) {
            continue;
        }
        let id: &str = if parent_file {
            require(claude_scope(&row, source, None))?;
            &source.parent
        } else {
            let id = stem(path)
                .and_then(|s| s.strip_prefix("agent-"))
                .filter(|s| valid_child(s))
                .ok_or(ErrorKind::InvalidData)?;
            require(
                path.parent() == Some(claude_directory(source).as_path())
                    && claude_scope(&row, source, Some(id)),
            )?;
            id
        };
        let name = short(&row["agentName"])
            .or_else(|| short(&row["agentType"]))
            .unwrap_or(id);
        return Ok(Identity {
            id: id.into(),
            parent: source.parent.clone(),
            name: name.chars().take(80).collect(),
            head: String::new(),
        });
    }
    Err(ErrorKind::InvalidData.into())
}

pub(crate) fn verified_parent(source: &Source) -> io::Result<File> {
    require(
        folder(&source.root)
            && project_path(&source.cwd).is_some()
            && valid_child(&source.parent)
            && native_filename(source.tool, &source.file, &source.parent),
    )?;
    let mut file = open(&source.root, &source.file)?;
    require(identity(&mut file, &source.file, source, true)?.id == source.parent)?;
    Ok(file)
}

// 首条消息过大（如贴图）时，用它之前的附件记录核对会话 ID 和目录。
fn claude_attachments(file: &mut File, source: &Source) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    let mut input = BufReader::new(file.take(HEADER));
    let mut buf = Vec::new();
    let mut found = false;
    loop {
        buf.clear();
        input.read_until(b'\n', &mut buf)?;
        if buf.last() != Some(&b'\n') {
            return require(found);
        }
        let line = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
        let row: Value = serde_json::from_slice(line).map_err(|_| ErrorKind::InvalidData)?;
        if row["type"] == "attachment" {
            require(claude_scope(&row, source, None))?;
            found = true;
        }
    }
}

/// 只用于读取统计和子代理。续聊仍须通过 `verified_parent`。
pub(super) fn linked_parent(source: &Source) -> io::Result<File> {
    match verified_parent(source) {
        Err(error) if source.tool == Tool::Claude && error.kind() == ErrorKind::FileTooLarge => {
            let mut file = open(&source.root, &source.file)?;
            claude_attachments(&mut file, source)?;
            Ok(file)
        }
        result => result,
    }
}

/// 首条消息超出文件头的会话可以统计，但过不了续聊校验。
pub(crate) fn oversized_parent(source: &Source) -> bool {
    !extra_live(source.tool)
        && verified_parent(source).is_err_and(|error| error.kind() == ErrorKind::FileTooLarge)
}

// 取打开时长度的快照。追加留给下次；截断后不沿用旧偏移。额外读一字节识别恰好在行首的窗口。
fn tail(file: &mut File, size: u64, max: u64) -> io::Result<(String, bool)> {
    let offset = size.saturating_sub(max);
    let start = offset.saturating_sub(1);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; (size - start) as usize];
    file.read_exact(&mut bytes)?;
    let first = if offset > 0 {
        bytes
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| i + 1)
    } else {
        0
    };
    let last = bytes[first..]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(first, |i| first + i + 1);
    let complete = &bytes[first..last];
    let text = String::from_utf8_lossy(complete.strip_prefix(b"\xef\xbb\xbf").unwrap_or(complete));
    Ok((text.into_owned(), offset > 0))
}

pub(crate) struct AnswerTail {
    pub(crate) stamp: (u64, SystemTime),
    pub(crate) text: String,
    pub(crate) limited: bool,
}

impl Source {
    /// 重新核对目录、身份与父链后打开主会话记录，供增量续读。
    pub(crate) fn open_log(&self) -> io::Result<File> {
        // Antigravity 的归属只体现在目录名上，另有一份不截断的记录。
        if self.tool == Tool::Agy {
            return open_composition_parent(self);
        }
        linked_parent(self)
    }

    // 已确认的主会话文件。先校验目录、身份和父链，再从同一句柄读取完整行。
    pub(crate) fn answer_tail(
        &self,
        previous: Option<(u64, SystemTime)>,
    ) -> io::Result<Option<AnswerTail>> {
        let mut file = linked_parent(self)?;
        let meta = file.metadata()?;
        let stamp = (meta.len(), meta.modified()?);
        if previous == Some(stamp) {
            return Ok(None);
        }
        let (text, limited) = tail(&mut file, stamp.0, 4 * PREVIEW)?;
        Ok(Some(AnswerTail {
            stamp,
            text,
            limited,
        }))
    }
}

fn has_content(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty()) || v.as_array().is_some_and(|a| !a.is_empty())
}

// 探针只决定是否值得交给转录解析器，不将文件年龄、空文件或单独的启动/结束事件当作消息。
fn evidence(body: &str, source: &Source, id: &str) -> io::Result<Option<bool>> {
    let mut ended = None;
    let mut content = false;
    for line in body.lines().rev() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = row["type"].as_str().unwrap_or_default();
        let message = if source.tool == Tool::Codex {
            let p = &row["payload"];
            let event = p["type"].as_str().unwrap_or_default();
            match (kind, event) {
                ("event_msg", "task_complete" | "turn_aborted" | "shutdown_complete") => {
                    ended.get_or_insert(true);
                    false
                }
                ("event_msg", "task_started") => {
                    ended.get_or_insert(false);
                    false
                }
                ("response_item", "" | "message" | "agent_message") => {
                    let msg = if event != "agent_message" && p["message"].is_object() {
                        &p["message"]
                    } else {
                        p
                    };
                    has_content(&msg["content"])
                }
                ("response_item", "function_call" | "custom_tool_call") => has_content(&p["name"]),
                ("response_item", "function_call_output" | "custom_tool_call_output") => {
                    has_content(&p["output"])
                }
                ("response_item", "reasoning") => has_content(&p["summary"]),
                _ => false,
            }
        } else {
            if !matches!(kind, "user" | "assistant" | "result") {
                continue;
            }
            require(claude_scope(&row, source, Some(id)))?;
            let msg = &row["message"];
            if kind == "result"
                || matches!(
                    msg["stop_reason"].as_str(),
                    Some("end_turn" | "stop_sequence")
                )
            {
                ended.get_or_insert(true);
            }
            kind != "result" && row["isMeta"] != true && has_content(&msg["content"])
        };
        if message {
            content = true;
            ended.get_or_insert(false);
            if source.tool == Tool::Codex {
                break;
            }
        }
    }
    Ok(content.then_some(ended.unwrap_or(false)))
}

struct Candidate {
    path: PathBuf,
    file: File,
    identity: Identity,
}

impl Candidate {
    fn load(source: &Source, path: PathBuf) -> io::Result<Self> {
        require(path != source.file)?;
        let mut file = open(&source.root, &path)?;
        let identity = identity(&mut file, &path, source, false)?;
        require(identity.id != source.parent)?;
        Ok(Self {
            path,
            file,
            identity,
        })
    }

    fn probe(mut self, source: &Source, ancestors: Vec<PathBuf>) -> io::Result<Option<Child>> {
        let meta = self.file.metadata()?;
        let size = meta.len();
        let (body, clipped) = tail(&mut self.file, size, PROBE)?;
        let mut status = evidence(&body, source, &self.identity.id)?;
        // 末尾可能是一条较大的工具输出，普通轮询不直接付出预览窗口的读取成本。
        if status.is_none() && clipped {
            let (more, still_clipped) = tail(&mut self.file, size, PREVIEW)?;
            status = evidence(&more, source, &self.identity.id)?;
            if status.is_none() && still_clipped {
                return Err(ErrorKind::FileTooLarge.into());
            }
        }
        let Some(ended) = status else {
            return Ok(None);
        };
        Ok(Some(Child {
            id: self.identity.id,
            parent: self.identity.parent,
            name: self.identity.name,
            file: self.path,
            size,
            modified: meta.modified()?,
            ended,
            ancestors,
        }))
    }
}

fn claude_children(source: &Source) -> io::Result<Option<PathBuf>> {
    let dir = claude_directory(source);
    // 尚未出现子代理很正常。存在同名链接时不能将它误报成空目录，也不能穿过链接探测。
    for part in [dir.parent().ok_or(ErrorKind::InvalidData)?, &dir] {
        if !folder(part) {
            if fs::symlink_metadata(part).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                return Ok(None);
            }
            return Err(ErrorKind::PermissionDenied.into());
        }
    }
    Ok(Some(dir))
}

/// 统计花费用的候选记录，比转录标签页的范围更宽：不限最近 96 个，也包含工作流子目录。
pub(super) fn usage_files(
    source: &Source,
    current: &impl Fn() -> bool,
) -> io::Result<(Vec<PathBuf>, bool)> {
    match source.tool {
        Tool::Claude => match claude_children(source)? {
            Some(dir) => recent(
                &dir,
                2,
                MAX_USAGE,
                |name| name.starts_with("agent-"),
                current,
            ),
            None => Ok(Default::default()),
        },
        Tool::Codex => {
            // 文件名带创建时间，子代理不会早于主会话。
            let main = stem(&source.file).ok_or(ErrorKind::InvalidData)?;
            recent(
                &source.root,
                4,
                MAX_USAGE,
                |name| name.starts_with("rollout-") && name > main,
                current,
            )
        }
        _ => Err(ErrorKind::Unsupported.into()),
    }
}

/// 从文件头读出子代理的 `(ID, 上级 ID)`；不是子代理时返回 `None`。
/// 子代理可能在独立 worktree 中运行，因此不比较工作目录，只认会话 ID。
pub(super) fn usage_identity(source: &Source, path: &Path) -> io::Result<Option<(String, String)>> {
    let mut input = BufReader::new(open(&source.root, path)?.take(4 * PREVIEW));
    let mut buf = Vec::new();
    for _ in 0..256 {
        buf.clear();
        input.read_until(b'\n', &mut buf)?;
        if buf.last() != Some(&b'\n') {
            // 刚创建的记录还没写完首行。
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let line = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
        let row: Value = serde_json::from_slice(line).map_err(|_| ErrorKind::InvalidData)?;
        if source.tool == Tool::Codex {
            require(row["type"] == "session_meta")?;
            let id = row["payload"]["id"]
                .as_str()
                .filter(|id| valid_child(id) && native_filename(Tool::Codex, path, id))
                .ok_or(ErrorKind::InvalidData)?;
            let parent = codex_parent(&row["payload"])?;
            return Ok((!parent.is_empty() && parent != id).then(|| (id.into(), parent.into())));
        }
        let Some(session) = row["sessionId"].as_str() else {
            continue;
        };
        let id = stem(path)
            .and_then(|s| s.strip_prefix("agent-"))
            .filter(|s| valid_child(s))
            .ok_or(ErrorKind::InvalidData)?;
        require(
            session == source.parent
                && row["isSidechain"] != false
                && (row["agentId"].is_null() || row["agentId"] == id),
        )?;
        return Ok(Some((id.into(), source.parent.clone())));
    }
    Err(ErrorKind::InvalidData.into())
}

pub(super) fn open_record(source: &Source, path: &Path) -> io::Result<File> {
    open(&source.root, path)
}

pub(super) fn discover(source: &Source, current: impl Fn() -> bool) -> io::Result<Listing> {
    check(&current)?;
    if extra_live(source.tool) {
        return Ok(Listing::default());
    }
    linked_parent(source)?;
    let (paths, limited) = if source.tool == Tool::Claude {
        let Some(dir) = claude_children(source)? else {
            return Ok(Listing::default());
        };
        candidates(&dir, 0, |name| name.starts_with("agent-"), &current)?
    } else {
        candidates(
            &source.root,
            4,
            |name| name.starts_with("rollout-"),
            &current,
        )?
    };
    let mut listing = Listing {
        items: Vec::new(),
        limited,
    };
    let mut by_id = HashMap::new();
    for path in paths {
        check(&current)?;
        if path == source.file {
            continue;
        }
        let candidate = match Candidate::load(source, path) {
            Ok(candidate) => candidate,
            Err(e) => {
                listing.limited |= e.kind() != ErrorKind::InvalidData;
                continue;
            }
        };
        // 同一个 ID 对应多个文件时，不猜哪份是当前会话，也不把它当作可信的中间节点。
        by_id
            .entry(candidate.identity.id.clone())
            .and_modify(|value| *value = None)
            .or_insert(Some(candidate));
    }
    let mut chains = HashMap::new();
    'child: for child in by_id.values().flatten() {
        let mut ancestors = Vec::new();
        let mut parent = &child.identity.parent;
        while parent != &source.parent {
            let Some(Some(ancestor)) = by_id.get(parent) else {
                continue 'child;
            };
            if ancestors.len() >= MAX_GENERATIONS - 1 || ancestors.contains(&ancestor.path) {
                listing.limited = true;
                continue 'child;
            }
            ancestors.push(ancestor.path.clone());
            parent = &ancestor.identity.parent;
        }
        ancestors.reverse();
        chains.insert(child.identity.id.clone(), ancestors);
    }
    for (id, ancestors) in chains {
        check(&current)?;
        if let Some(Some(child)) = by_id.remove(&id) {
            match child.probe(source, ancestors) {
                Ok(Some(item)) => listing.items.push(item),
                Ok(None) => {}
                Err(_) => listing.limited = true,
            }
        }
    }
    listing.items.sort_by(|a, b| {
        a.ancestors
            .len()
            .cmp(&b.ancestors.len())
            .then_with(|| b.modified.cmp(&a.modified))
            .then_with(|| a.id.cmp(&b.id))
    });
    check(&current)?;
    Ok(listing)
}

// 活跃项追加时只重读这一项，而不是每次输出都遍历历史目录。read 仍复核整条父链。
pub(super) fn refresh(source: &Source, child: &mut Child) -> io::Result<()> {
    if metadata(&child.file).is_some_and(|m| {
        m.is_file() && m.len() == child.size && m.modified().ok() == Some(child.modified)
    }) {
        return Ok(());
    }
    let candidate = Candidate::load(source, child.file.clone())?;
    require(candidate.identity.id == child.id && candidate.identity.parent == child.parent)?;
    *child = candidate
        .probe(source, child.ancestors.clone())?
        .ok_or(ErrorKind::InvalidData)?;
    Ok(())
}

pub(super) fn read(source: &Source, child: &Child) -> io::Result<(String, String, bool)> {
    linked_parent(source)?;
    require(child.ancestors.len() < MAX_GENERATIONS)?;
    let mut parent = source.parent.clone();
    for path in &child.ancestors {
        let ancestor = Candidate::load(source, path.clone())?;
        require(ancestor.identity.parent == parent)?;
        parent = ancestor.identity.id;
    }
    require(parent == child.parent)?;
    let mut loaded = Candidate::load(source, child.file.clone())?;
    require(loaded.identity.id == child.id && loaded.identity.parent == child.parent)?;
    let size = loaded.file.metadata()?.len();
    let (body, clipped) = tail(&mut loaded.file, size, PREVIEW)?;
    if source.tool == Tool::Claude {
        evidence(&body, source, &child.id)?;
    }
    let head = if clipped {
        loaded.identity.head
    } else {
        String::new()
    };
    Ok((head, body, clipped))
}

#[cfg(test)]
mod tests;
