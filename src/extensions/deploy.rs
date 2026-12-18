//! 用户选择的项目级投放。预览只读，确认后新建或备份并补齐缺少的 MCP 项。
use super::local::{MAX_BYTES, Manifest, local_path};
use super::merge::Plan;
#[cfg(target_os = "macos")]
use crate::platform::extensions as mac;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

pub(super) const MAX_ENTRIES: usize = 128;
pub(super) const MAX_DEPTH: usize = 6;
pub(super) const MAX_SKILL: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Issue {
    Unsafe,
    Format,
    Limit,
    Changed,
    Busy,
    Permission,
    Io,
    Incomplete,
}

impl From<io::Error> for Issue {
    fn from(value: io::Error) -> Self {
        #[cfg(target_os = "macos")]
        if value.raw_os_error() == Some(libc::ELOOP) || value.kind() == io::ErrorKind::InvalidData {
            return Self::Unsafe;
        }
        #[cfg(windows)]
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        #[cfg(windows)]
        if matches!(
            value.raw_os_error().map(|n| n as u32),
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        ) {
            return Self::Busy;
        }
        match value.kind() {
            io::ErrorKind::WouldBlock => Self::Busy,
            io::ErrorKind::AlreadyExists => Self::Changed,
            io::ErrorKind::PermissionDenied => Self::Permission,
            _ => Self::Io,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    Missing,
    Matches,
    Differs,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Agent {
    Claude,
    Agents,
}

impl Agent {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Claude => ".claude",
            Self::Agents => ".agents",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Source {
    Mcp(String),
    Skill(PathBuf, Agent),
}

impl Source {
    pub fn manifest(mcp: &Manifest) -> Result<Self, Issue> {
        if mcp.servers.is_empty() {
            return Err(Issue::Unsafe);
        }
        mcp.preview().map(Self::Mcp).map_err(|_| Issue::Unsafe)
    }
}

#[derive(Clone)]
pub(super) struct Request {
    pub project: u64,
    pub root: PathBuf,
    pub source: Source,
}

// 相对目录记作 None。保留预览的确切字节，确认时不能换成磁盘上的新内容。
pub(super) type Tree = BTreeMap<PathBuf, Option<Vec<u8>>>;

pub(super) struct Review {
    pub request: Request,
    pub path: PathBuf,
    pub status: Status,
    pub files: Tree,
    pub mcp: Option<Plan>,
    // 从预览到写入期间固定目标祖先，避免目标项目被移动或换成重解析点。
    parents: Vec<File>,
}

pub(super) fn allowed(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '<', '>', '"', '*', '?', '|', '~'])
        && !name.chars().any(char::is_control)
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().count() == 1
            && stem.ends_with([
                '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
            ]))
}

fn normalized(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn safe_root(path: &Path, project: bool) -> bool {
    if !local_path(path) || path.file_name().is_none() || path.components().count() > 48 {
        return false;
    }
    if dirs::home_dir().is_none_or(|home| normalized(&home) == normalized(path)) {
        return false;
    }
    path.components().all(|component| match component {
        Component::Normal(name) => name.to_str().is_some_and(|s| {
            #[cfg(target_os = "macos")]
            let valid = crate::files::allowed_name(name)
                && !s.contains(['\u{feff}', '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}'])
                && !s
                    .chars()
                    .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}'));
            #[cfg(not(target_os = "macos"))]
            let valid = allowed(s);
            valid
                && !s.eq_ignore_ascii_case(".git")
                && !(project
                    && matches!(
                        s.to_ascii_lowercase().as_str(),
                        ".claude" | ".agents" | ".codex" | ".config" | ".ssh" | ".local"
                    ))
        }),
        _ => true,
    })
}

#[cfg(windows)]
fn local_drive(path: &Path) -> bool {
    use std::path::Prefix;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: 以 NUL 结尾的卷根。先排除映射的网络驱动器，再打开路径。
    matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6)
}

enum Access {
    Read,
    Exclusive,
    #[cfg(not(target_os = "macos"))]
    PublishParent,
}

fn guarded(path: &Path, directory: bool) -> Result<File, Issue> {
    open_checked(path, directory, Access::Read)
}

pub(super) fn exclusive(path: &Path) -> Result<File, Issue> {
    open_checked(path, false, Access::Exclusive)
}

// Windows 在重命名子目录时需要写入目标父目录。只在发布瞬间共享写，不共享删除。
#[cfg(not(target_os = "macos"))]
pub(super) fn publish_parent(path: &Path) -> Result<File, Issue> {
    open_checked(path, true, Access::PublishParent)
}

#[cfg(windows)]
fn open_checked(path: &Path, directory: bool, access: Access) -> Result<File, Issue> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
    };
    let file = File::options()
        .read(true)
        .write(matches!(access, Access::Exclusive))
        .share_mode(match access {
            Access::Read => FILE_SHARE_READ,
            Access::Exclusive => 0,
            Access::PublishParent => FILE_SHARE_READ | FILE_SHARE_WRITE,
        })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    let expected_type = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if crate::files::is_link(&meta) || !expected_type {
        return Err(Issue::Unsafe);
    }
    if !directory {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: 文件句柄在调用期间保持有效，输出指针指向本地结构。
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            return Err(Issue::Unsafe);
        }
    }
    Ok(file)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn local_drive(_: &Path) -> bool {
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_checked(_: &Path, _: bool, _: Access) -> Result<File, Issue> {
    Err(Issue::Unsafe)
}

#[cfg(target_os = "macos")]
fn open_checked(path: &Path, directory: bool, access: Access) -> Result<File, Issue> {
    Ok(mac::open(
        path,
        directory,
        matches!(access, Access::Exclusive),
    )?)
}

#[cfg(target_os = "macos")]
pub(super) fn lock_root(path: &Path, project: bool) -> Result<Vec<File>, Issue> {
    use std::os::unix::fs::MetadataExt;
    if !safe_root(path, project) {
        return Err(Issue::Unsafe);
    }
    let mut held = Vec::new();
    for part in path.components() {
        if let Component::Normal(name) = part {
            let file = match held.last() {
                Some(parent) => mac::directory_at(parent, name)?,
                None => guarded(&Path::new("/").join(name), true)?,
            };
            held.push(file);
        }
    }
    let target = held.last().ok_or(Issue::Unsafe)?.metadata()?;
    let home = dirs::home_dir().ok_or(Issue::Unsafe)?.metadata()?;
    if (target.dev(), target.ino()) == (home.dev(), home.ino()) {
        return Err(Issue::Unsafe);
    }
    Ok(held)
}

#[cfg(target_os = "macos")]
pub(super) fn verify_parents(before: &[File], after: &[File]) -> Result<(), Issue> {
    if before.is_empty() || before.len() != after.len() {
        return Err(Issue::Changed);
    }
    for (left, right) in before.iter().zip(after) {
        if !mac::same(left, right)? {
            return Err(Issue::Changed);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn lock_root(path: &Path, project: bool) -> Result<Vec<File>, Issue> {
    if !safe_root(path, project) || !local_drive(path) {
        return Err(Issue::Unsafe);
    }
    let mut parent = PathBuf::new();
    let mut held = Vec::new();
    for component in path.components() {
        parent.push(component);
        if matches!(component, Component::Normal(_)) {
            held.push(guarded(&parent, true)?);
        }
    }
    #[cfg(windows)]
    {
        // 已固定各级目录。拒绝替代盘符或短名指向另一实际目录（尤其是用户主目录）。
        let resolved = path.canonicalize()?;
        let actual = resolved.to_str().ok_or(Issue::Unsafe)?;
        if normalized(Path::new(actual.strip_prefix(r"\\?\").unwrap_or(actual))) != normalized(path)
        {
            return Err(Issue::Unsafe);
        }
    }
    Ok(held)
}

pub(super) fn exists(path: &Path) -> Result<bool, Issue> {
    match fs::symlink_metadata(path) {
        Ok(meta) if crate::files::is_link(&meta) => Err(Issue::Unsafe),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn read_file(path: &Path, remaining: usize) -> Result<Vec<u8>, Issue> {
    let file = guarded(path, false)?;
    if file.metadata()?.len() > remaining as u64 {
        return Err(Issue::Limit);
    }
    let mut data = Vec::new();
    file.take(remaining as u64 + 1).read_to_end(&mut data)?;
    if data.len() > remaining {
        return Err(Issue::Limit);
    }
    Ok(data)
}

pub(super) fn tree(root: &Path) -> Result<Tree, Issue> {
    let mut files = Tree::new();
    let mut remaining = MAX_SKILL;
    let mut pending = vec![PathBuf::new()];
    let mut held = vec![guarded(root, true)?];
    while let Some(relative) = pending.pop() {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(root.join(&relative))? {
            let entry = entry?;
            if files.len() == MAX_ENTRIES || relative.components().count() >= MAX_DEPTH {
                return Err(Issue::Limit);
            }
            let name = entry.file_name().into_string().map_err(|_| Issue::Unsafe)?;
            if !allowed(&name) || name.starts_with('.') || !names.insert(name.to_lowercase()) {
                return Err(Issue::Unsafe);
            }
            let key = relative.join(name);
            let path = root.join(&key);
            let data = if entry.file_type()?.is_dir() {
                held.push(guarded(&path, true)?);
                pending.push(key.clone());
                None
            } else {
                let bytes = read_file(&path, remaining)?;
                remaining -= bytes.len();
                Some(bytes)
            };
            files.insert(key, data);
        }
    }
    Ok(files)
}

impl Request {
    pub fn inspect(self) -> Result<Review, Issue> {
        let mut parents = lock_root(&self.root, true)?;
        let mut plan = None;
        let (path, files, present) = match &self.source {
            Source::Mcp(json) => {
                let mcp: Manifest = serde_json::from_str(json).map_err(|_| Issue::Unsafe)?;
                if Source::manifest(&mcp)? != self.source {
                    return Err(Issue::Unsafe);
                }
                let path = self.root.join(".mcp.json");
                let present = exists(&path)?;
                let before = present.then(|| read_file(&path, MAX_BYTES)).transpose()?;
                plan = Some(Plan::inspect(&self.root, &mcp, before)?);
                (path, Tree::new(), present)
            }
            Source::Skill(source, agent) => {
                let _source_locks = lock_root(source, false)?;
                let name = source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or(Issue::Unsafe)?;
                if name.starts_with('.') {
                    return Err(Issue::Unsafe);
                }
                let directory = self.root.join(agent.folder()).join("skills");
                let path = directory.join(name);
                if normalized(&path).starts_with(normalized(source))
                    || normalized(source).starts_with(normalized(&path))
                {
                    return Err(Issue::Unsafe);
                }
                let files = tree(source)?;
                let marker = files
                    .get(Path::new("SKILL.md"))
                    .and_then(Option::as_ref)
                    .ok_or(Issue::Unsafe)?;
                if !std::str::from_utf8(marker)
                    .is_ok_and(|s| !s.trim().is_empty() && !s.contains('\0'))
                {
                    return Err(Issue::Unsafe);
                }
                let mut parent = self.root.clone();
                let mut present = true;
                for item in [agent.folder(), "skills"] {
                    parent.push(item);
                    if !exists(&parent)? {
                        present = false;
                        break;
                    }
                    parents.push(guarded(&parent, true)?);
                }
                (path.clone(), files, present && exists(&path)?)
            }
        };
        let status = if let Some(plan) = &plan {
            plan.status()
        } else if !present {
            Status::Missing
        } else if tree(&path)? == files {
            Status::Matches
        } else {
            Status::Differs
        };
        Ok(Review {
            request: self,
            path,
            status,
            files,
            mcp: plan,
            parents,
        })
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), Issue> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut file = options.write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn new_dir(path: &Path) -> Result<File, Issue> {
    fs::create_dir(path)?;
    let held = guarded(path, true)?;
    if fs::read_dir(path)?.next().is_some() {
        return Err(Issue::Changed);
    }
    Ok(held)
}

impl Review {
    #[cfg(target_os = "macos")]
    fn create(&mut self) -> Result<(), Issue> {
        let parent = self.parents.last().ok_or(Issue::Unsafe)?;
        let name = self.path.file_name().ok_or(Issue::Unsafe)?;
        match &self.request.source {
            Source::Mcp(json) => write_new_at(parent, name, json.as_bytes()),
            Source::Skill(_, agent) => {
                let existing = self.parents.len() - self.request.root.components().skip(1).count();
                let mut parent = parent.try_clone()?;
                for part in [agent.folder(), "skills"].into_iter().skip(existing) {
                    parent = mac::create_directory_at(&parent, part.as_ref())?;
                }
                publish_tree_at(&parent, &self.path, &self.files)
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn create(&mut self) -> Result<(), Issue> {
        match &self.request.source {
            Source::Mcp(json) => write_new(&self.path, json.as_bytes()),
            Source::Skill(_, agent) => {
                let mut parent = self.request.root.clone();
                let depth = parent
                    .components()
                    .filter(|c| matches!(c, Component::Normal(_)))
                    .count();
                let existing = self.parents.len() - depth;
                for (index, name) in [agent.folder(), "skills"].into_iter().enumerate() {
                    parent.push(name);
                    if index >= existing {
                        self.parents.push(new_dir(&parent)?);
                    }
                }
                self.parents.push(new_dir(&self.path)?);
                // 目录先于子项创建。最后才写入口，复制失败不尝试删除可能已被其他程序修改的目录。
                for (name, data) in &self.files {
                    let path = self.path.join(name);
                    if let Some(bytes) = data {
                        if name != Path::new("SKILL.md") {
                            write_new(&path, bytes)?;
                        }
                    } else {
                        self.parents.push(new_dir(&path)?);
                    }
                }
                let marker = self
                    .files
                    .get(Path::new("SKILL.md"))
                    .and_then(Option::as_ref)
                    .ok_or(Issue::Unsafe)?;
                write_new(&self.path.join("SKILL.md"), marker)
            }
        }
    }

    pub fn install(mut self) -> Result<Self, Issue> {
        if self.status != Status::Missing {
            return Err(Issue::Changed);
        }
        let now = self.request.clone().inspect()?;
        #[cfg(target_os = "macos")]
        verify_parents(&self.parents, &now.parents)?;
        if now.status != Status::Missing
            || self.path != now.path
            || self.files != now.files
            || self.parents.len() != now.parents.len()
            || matches!((&self.mcp, &now.mcp), (Some(plan), Some(fresh)) if !plan.same_input(fresh))
        {
            return Err(Issue::Changed);
        }
        if let Some(plan) = &self.mcp
            && plan.backup.is_some()
        {
            plan.append(
                &self.path,
                #[cfg(target_os = "macos")]
                self.parents.last().ok_or(Issue::Unsafe)?,
            )?;
        } else {
            self.create().map_err(|_| Issue::Incomplete)?;
        }
        let mut checked = self
            .request
            .clone()
            .inspect()
            .map_err(|_| Issue::Incomplete)?;
        if checked.status != Status::Matches || checked.files != self.files {
            return Err(Issue::Incomplete);
        }
        if let (Some(plan), Some(actual)) = (self.mcp, &mut checked.mcp) {
            if !plan.verified(actual) {
                return Err(Issue::Incomplete);
            }
            actual.backup = plan.backup;
        }
        Ok(checked)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn publish_tree_at(
    parent: &File,
    destination: &Path,
    reviewed: &Tree,
) -> Result<(), Issue> {
    let folder = destination.parent().ok_or(Issue::Unsafe)?;
    let name = destination.file_name().ok_or(Issue::Unsafe)?;
    mac::publish_tree(parent, name, reviewed, |temp| {
        tree(&folder.join(temp)).is_ok_and(|staged| staged == *reviewed)
            && guarded(folder, true)
                .is_ok_and(|current| mac::same(parent, &current).unwrap_or(false))
    })?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn write_new_at(
    parent: &File,
    name: &std::ffi::OsStr,
    bytes: &[u8],
) -> Result<(), Issue> {
    let mut file = mac::create_file_at(parent, name)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    fn fixture() -> anyhow::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("项目 A");
        let source = temp.path().join("demo");
        fs::create_dir(&root)?;
        fs::create_dir(&source)?;
        fs::write(source.join("SKILL.md"), "# Demo")?;
        Ok((temp, root, source))
    }

    fn mcp(root: &Path) -> Request {
        let manifest: Manifest =
            serde_json::from_str(r#"{"mcpServers":{"demo":{"command":"fixture","args":["a b"]}}}"#)
                .unwrap();
        Request {
            project: 1,
            root: root.to_owned(),
            source: Source::manifest(&manifest).unwrap(),
        }
    }

    fn skill(root: &Path, dir: &Path, agent: Agent) -> Request {
        Request {
            project: 1,
            root: root.to_owned(),
            source: Source::Skill(dir.to_owned(), agent),
        }
    }

    #[test]
    fn project_mcp_cancel_create_verify_and_never_replace() -> anyhow::Result<()> {
        let (_temp, root, _) = fixture()?;
        let request = mcp(&root);
        let path = root.join(".mcp.json");
        let canceled = request.clone().inspect().unwrap();
        assert_eq!(canceled.status, Status::Missing);
        drop(canceled);
        assert!(!path.exists());
        let review = request.clone().inspect().unwrap();
        #[cfg(windows)]
        assert!(fs::rename(&root, root.with_file_name("replacement")).is_err());
        let result = review.install().unwrap();
        assert_eq!(result.status, Status::Matches);
        assert!(matches!(result.install(), Err(Issue::Changed)));
        assert_eq!(Manifest::read(&path).unwrap().servers["demo"].args, ["a b"]);
        let existing = r#"{"mcpServers":{"demo":{"command":"existing"}}}"#;
        fs::write(&path, existing)?;
        let conflict = request.inspect().unwrap();
        assert_eq!(conflict.status, Status::Differs);
        assert!(matches!(conflict.install(), Err(Issue::Changed)));
        assert_eq!(fs::read_to_string(&path)?, existing);
        Ok(())
    }

    #[test]
    fn skills_verify_nested_copies_for_both_targets() -> anyhow::Result<()> {
        let (_temp, root, source) = fixture()?;
        fs::create_dir(source.join("docs"))?;
        fs::write(source.join("docs").join("中文.md"), "content")?;
        for agent in [Agent::Claude, Agent::Agents] {
            let request = skill(&root, &source, agent);
            let preview = request.clone().inspect().unwrap();
            assert!(!root.join(agent.folder()).exists());
            let installed = preview.install().unwrap();
            assert_eq!(installed.status, Status::Matches);
            let path = root.join(agent.folder()).join("skills").join("demo");
            assert_eq!(installed.path, path);
            assert_eq!(fs::read(path.join("docs").join("中文.md"))?, b"content");
            fs::write(path.join("SKILL.md"), "changed")?;
            assert_eq!(request.inspect().unwrap().status, Status::Differs);
            assert_eq!(fs::read(source.join("SKILL.md"))?, b"# Demo");
        }
        Ok(())
    }

    #[test]
    fn changed_source_or_new_destination_invalidates_approval() -> anyhow::Result<()> {
        let (_temp, root, source) = fixture()?;
        let preview = skill(&root, &source, Agent::Claude).inspect().unwrap();
        fs::write(source.join("SKILL.md"), "not reviewed")?;
        assert!(matches!(preview.install(), Err(Issue::Changed)));
        assert!(!root.join(".claude").exists());
        let preview = mcp(&root).inspect().unwrap();
        fs::write(root.join(".mcp.json"), "raced")?;
        assert!(matches!(
            preview.install(),
            Err(Issue::Format | Issue::Changed)
        ));
        assert_eq!(fs::read(root.join(".mcp.json"))?, b"raced");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_moved_project_or_new_symlink_invalidates_the_review() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let (temp, root, source) = fixture()?;
        let preview = mcp(&root).inspect().unwrap();
        let moved = temp.path().join("old");
        fs::rename(&root, &moved)?;
        fs::create_dir(&root)?;
        assert!(matches!(preview.install(), Err(Issue::Changed)));
        assert!(!root.join(".mcp.json").exists() && !moved.join(".mcp.json").exists());
        let preview = skill(&root, &source, Agent::Claude).inspect().unwrap();
        symlink(&moved, root.join(".claude"))?;
        assert!(preview.install().is_err());
        assert!(!moved.join("skills").exists());
        Ok(())
    }

    #[test]
    fn refuses_unsafe_roots_hard_links_and_large_skills() -> anyhow::Result<()> {
        let (_temp, root, source) = fixture()?;
        for name in ["..", ".git", ".codex", ".ssh", ".agents"] {
            assert!(!safe_root(&root.join(name), true), "{name}");
        }
        for name in ["NUL.txt", "com1", "aux", "x:y", "name.", "a~1"] {
            assert_eq!(
                safe_root(&root.join(name), true),
                cfg!(target_os = "macos"),
                "{name}"
            );
        }
        assert!(!safe_root(
            Path::new(r"\\example.invalid\share\project"),
            true
        ));
        let request = skill(&root, &source, Agent::Agents);
        let bad = source.join("unsafe");
        fs::hard_link(source.join("SKILL.md"), &bad)?;
        assert!(matches!(request.clone().inspect(), Err(Issue::Unsafe)));
        fs::remove_file(&bad)?;
        File::create(&bad)?.set_len(MAX_SKILL as u64 + 1)?;
        assert!(matches!(request.clone().inspect(), Err(Issue::Limit)));
        fs::remove_file(&bad)?;
        for i in 0..MAX_ENTRIES {
            fs::write(source.join(i.to_string()), "")?;
        }
        assert!(matches!(request.inspect(), Err(Issue::Limit)));
        assert!(!root.join(".agents").exists());
        Ok(())
    }
}
