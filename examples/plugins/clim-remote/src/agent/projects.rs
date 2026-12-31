//! Whitelist project registry (`projects.json`), strict path containment,
//! and local Shell/CLI tool probing.
#![allow(dead_code)]
pub mod edit;
pub mod rules;

use crate::tls::write_secret_file;
use anyhow::{Result, bail, ensure};
use clim_plugin_sdk::{
    ProjectRef,
    bridge::{
        ErrorCode, RpcError,
        workspace::{RemoteProject, RemoteTool},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt, fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProject {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub host_project_id: Option<u64>,
    #[serde(default)]
    pub group: Vec<String>,
    #[serde(default)]
    pub default_tool: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub shell: Option<String>,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub startup_cmd: String,
    #[serde(default)]
    pub env: EnvVars,
}

/// 环境变量的值只写进本机的 `projects.json`，与宿主保存项目环境变量的方式相同：
/// 明文、限当前用户读取，并拒绝疑似凭据的变量名。调试输出只显示变量名。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvVars(pub BTreeMap<String, String>);

impl fmt::Debug for EnvVars {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredFolder {
    /// 从顶层开始的逐级名称。
    pub path: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ProjectFile {
    projects: Vec<StoredProject>,
    /// 旧文件没有这一项，目录由项目的 `group` 推出。
    #[serde(default)]
    folders: Vec<StoredFolder>,
}

pub struct ProjectStore {
    file: PathBuf,
    projects: Vec<StoredProject>,
    folders: Vec<StoredFolder>,
    /// 修订号里掺入的随机数，主控端无法据此猜出环境变量的值。
    salt: [u8; 16],
}

impl ProjectStore {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let file = data_dir.join("projects.json");
        let parsed: ProjectFile = if file.exists() {
            serde_json::from_slice(&fs::read(&file)?)?
        } else {
            ProjectFile::default()
        };
        Ok(Self {
            file,
            projects: parsed.projects,
            folders: parsed.folders,
            salt: *uuid::Uuid::new_v4().as_bytes(),
        })
    }

    fn save(&self) -> Result<()> {
        write_file(
            &self.file,
            &ProjectFile {
                projects: self.projects.clone(),
                folders: self.folders.clone(),
            },
        )
    }

    pub fn list(&self) -> &[StoredProject] {
        &self.projects
    }

    pub fn find(&self, id: &str) -> Option<&StoredProject> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn add(
        &mut self,
        raw_dir: &Path,
        name: Option<String>,
        allow_root: bool,
    ) -> Result<StoredProject> {
        self.add_with_host_id(raw_dir, name, None, allow_root)
    }

    pub fn add_with_host_id(
        &mut self,
        raw_dir: &Path,
        name: Option<String>,
        host_project_id: Option<u64>,
        allow_root: bool,
    ) -> Result<StoredProject> {
        self.add_with_meta(
            raw_dir,
            name,
            host_project_id,
            Vec::new(),
            None,
            None,
            None,
            allow_root,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_with_meta(
        &mut self,
        raw_dir: &Path,
        name: Option<String>,
        host_project_id: Option<u64>,
        group: Vec<String>,
        default_tool: Option<String>,
        icon: Option<String>,
        color: Option<u32>,
        allow_root: bool,
    ) -> Result<StoredProject> {
        let canonical = validate_project_dir(raw_dir, allow_root)?;
        let clean_group = clean_group(&group);
        let clean_tool = default_tool.and_then(|t| clean_label(&t, 32));
        let clean_icon = icon.and_then(|i| clean_label(&i, 64));
        // 本机可以有多个项目共用一个目录，它们各自的名称和文件夹都要保留。
        // 只有没带本机项目号的旧记录才按目录认领，命令行添加也仍按目录去重。
        let same_dir = |owner: Option<Option<u64>>| {
            self.projects
                .iter()
                .position(|p| p.path == canonical && owner.is_none_or(|o| p.host_project_id == o))
        };
        let known = match host_project_id {
            Some(_) => same_dir(Some(host_project_id)).or_else(|| same_dir(Some(None))),
            None => same_dir(None),
        };
        if let Some(index) = known {
            let existing = &mut self.projects[index];
            let mut changed = false;
            if let Some(hid) = host_project_id {
                existing.host_project_id = Some(hid);
                changed = true;
            }
            if !clean_group.is_empty() || existing.group != clean_group {
                existing.group = clean_group;
                changed = true;
            }
            if clean_tool.is_some() {
                existing.default_tool = clean_tool;
                changed = true;
            }
            if clean_icon.is_some() {
                existing.icon = clean_icon;
                changed = true;
            }
            if color.is_some() {
                existing.color = color;
                changed = true;
            }
            if let Some(n) = name.filter(|s| !s.trim().is_empty()) {
                existing.name = sanitize_label(&n, 80);
                changed = true;
            }
            let out = existing.clone();
            if changed {
                self.save()?;
            }
            return Ok(out);
        }
        ensure!(
            self.projects.len() < MAX_PROJECTS,
            "project limit ({MAX_PROJECTS}) reached"
        );
        let display_name = name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| dir_name(&canonical));
        let entry = StoredProject {
            id: new_id(),
            name: sanitize_label(&display_name, 80),
            path: canonical,
            host_project_id,
            group: clean_group,
            default_tool: clean_tool,
            icon: clean_icon,
            color,
            ..StoredProject::default()
        };
        self.projects.push(entry.clone());
        self.save()?;
        Ok(entry)
    }

    /// 让已共享的本机项目跟上本机项目树：名称、所在文件夹、默认工具、图标、颜色和顺序。
    ///
    /// 只改本机项目号相同的记录，不新增、不改目录；以本机为准，取消了的图标等也一并清除。
    /// 这批记录按给定顺序占用它们原有的位置，其余记录不动。返回是否有变化。
    pub fn follow_host(&mut self, rows: &[ProjectRef]) -> Result<bool, RpcError> {
        let rank = |p: &StoredProject| {
            let id = p.host_project_id?;
            rows.iter().position(|r| r.id == id)
        };
        let mut projects = self.projects.clone();
        let slots: Vec<usize> = (0..projects.len())
            .filter(|&i| rank(&projects[i]).is_some())
            .collect();
        let mut batch: Vec<_> = slots.iter().map(|&i| projects[i].clone()).collect();
        let mut changed = !batch.is_sorted_by_key(rank);
        batch.sort_by_key(rank);
        for project in &mut batch {
            let Some(row) = rank(project).map(|i| &rows[i]) else {
                continue;
            };
            let clean = |s: &Option<String>, max| s.as_deref().and_then(|s| clean_label(s, max));
            let name = clean_label(&row.name, 80).unwrap_or_else(|| project.name.clone());
            changed |= replace(&mut project.name, name);
            changed |= replace(&mut project.group, clean_group(&row.group));
            changed |= replace(&mut project.default_tool, clean(&row.tool, 32));
            changed |= replace(&mut project.icon, clean(&row.icon, 64));
            changed |= replace(&mut project.color, row.color);
        }
        if changed {
            for (slot, project) in slots.into_iter().zip(batch) {
                projects[slot] = project;
            }
            self.commit(projects, self.folders.clone())?;
        }
        Ok(changed)
    }

    pub fn clear(&mut self) -> Result<usize> {
        let removed = self.projects.len();
        if removed > 0 || !self.folders.is_empty() {
            self.projects.clear();
            self.folders.clear();
            self.save()?;
        }
        Ok(removed)
    }

    pub fn remove(&mut self, id: &str) -> Result<bool> {
        let before = self.projects.len();
        self.projects.retain(|p| p.id != id);
        if self.projects.len() != before {
            self.save()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn to_remote_projects(&self, host_id: &str) -> Vec<RemoteProject> {
        let tools = detect_available_tools();
        self.projects
            .iter()
            .map(|p| RemoteProject {
                host_id: host_id.to_owned(),
                remote_project_id: p.id.clone(),
                name: p.name.clone(),
                display_path: strip_win_verbatim(&p.path),
                available_tools: tools.clone(),
                active_sessions: Vec::new(),
                group: p.group.clone(),
                default_tool: p.default_tool.clone().or_else(|| p.shell.clone()),
                icon: p.icon.clone(),
                color: p.color,
                pinned: p.pinned,
            })
            .collect()
    }
}

const MAX_PROJECTS: usize = 512;

fn new_id() -> String {
    format!("p-{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

fn write_file(file: &Path, data: &ProjectFile) -> Result<()> {
    write_secret_file(file, &serde_json::to_vec_pretty(data)?)
}

/// 命令行和管理通道显示的记录：环境变量只列名称。
pub fn redacted(project: &StoredProject) -> serde_json::Value {
    let mut row = serde_json::to_value(project).unwrap_or_default();
    row["env"] = project.env.0.keys().cloned().collect();
    row
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| strip_win_verbatim(path))
}

fn clean_group(group: &[String]) -> Vec<String> {
    group
        .iter()
        .filter_map(|g| clean_label(g, rules::MAX_FOLDER_NAME))
        .take(rules::MAX_FOLDER_DEPTH)
        .collect()
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

fn clean_label(s: &str, max_bytes: usize) -> Option<String> {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    let mut out = String::new();
    for ch in clean.trim().chars() {
        if out.len() + ch.len_utf8() > max_bytes {
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
}

fn sanitize_label(s: &str, max_bytes: usize) -> String {
    clean_label(s, max_bytes).unwrap_or_else(|| "project".into())
}

pub fn strip_win_verbatim(path: &Path) -> String {
    let s = path.display().to_string();
    #[cfg(windows)]
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return rest.to_owned();
    }
    s
}

fn is_filesystem_root(path: &Path) -> bool {
    path.parent().is_none()
}

pub fn validate_project_dir(raw_dir: &Path, allow_root: bool) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(raw_dir)
        .map_err(|_| RpcError::new(ErrorCode::PathForbidden, "project path does not exist"))
        .map_err(anyhow::Error::msg)?;
    if meta.file_type().is_symlink() {
        bail!(RpcError::new(ErrorCode::PathForbidden, "project root cannot be a symlink").message);
    }
    ensure!(meta.is_dir(), "project path must be a directory");
    let canonical = fs::canonicalize(raw_dir)?;
    if !allow_root && is_filesystem_root(&canonical) {
        bail!("refusing to share filesystem root without explicit confirmation");
    }
    Ok(canonical)
}

/// Strictly resolve `rel` inside `root`, rejecting absolute paths, `..`,
/// control chars, and symlink/junction escapes outside `root`.
pub fn resolve_inside_project(root: &Path, rel: &str) -> Result<PathBuf, RpcError> {
    if rel.chars().any(char::is_control) {
        return Err(RpcError::new(
            ErrorCode::PathForbidden,
            "control characters in path",
        ));
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(RpcError::new(
            ErrorCode::PathForbidden,
            "absolute path forbidden",
        ));
    }
    let mut cleaned = PathBuf::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(name) => cleaned.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(RpcError::new(
                    ErrorCode::PathForbidden,
                    "path traversal forbidden",
                ));
            }
        }
    }
    let canon_root = fs::canonicalize(root)
        .map_err(|_| RpcError::new(ErrorCode::PathForbidden, "project root unavailable"))?;
    let candidate = canon_root.join(&cleaned);
    let canon_target = fs::canonicalize(&candidate)
        .map_err(|_| RpcError::new(ErrorCode::PathForbidden, "path not found or unreadable"))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(RpcError::new(
            ErrorCode::PathForbidden,
            "path escapes project root",
        ));
    }
    Ok(canon_target)
}

fn find_in_path(path: &OsStr, bin: &str) -> bool {
    #[cfg(windows)]
    let exts = ["exe", "cmd", "bat"];
    #[cfg(not(windows))]
    let exts = [""];
    locate(path, bin, &exts).is_some()
}

/// 能直接交给系统启动的 Shell。`.cmd`、`.bat` 要经过 cmd，不算在内。
///
/// 插件自己的 PATH 只有系统目录，`CreateProcessW` 又只按它查找，所以探测和启动都要用
/// 登录环境里的完整路径，否则列得出来的 Shell 会启动失败。
#[cfg(windows)]
pub fn find_shell(path: &OsStr, bin: &str) -> Option<PathBuf> {
    locate(path, bin, &["exe"]).or_else(|| {
        // Windows PowerShell 是系统组件，位置固定，用户的 PATH 里没有也能用。
        let root = std::env::var_os("SystemRoot").filter(|_| bin == "powershell")?;
        let exe = Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        exe.is_file().then_some(exe)
    })
}

fn locate(path: &OsStr, bin: &str, exts: &[&str]) -> Option<PathBuf> {
    for dir in std::env::split_paths(path).filter(|dir| dir.is_absolute()) {
        for ext in exts {
            let candidate = if ext.is_empty() {
                dir.join(bin)
            } else {
                dir.join(format!("{bin}.{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn detect_available_tools() -> Vec<RemoteTool> {
    // 每次取登录环境都要问系统，整次探测共用一份。
    let path = crate::user_env::path().unwrap_or_default();
    let found = |bin: &str| find_in_path(&path, bin);
    let mut tools = Vec::new();
    #[cfg(windows)]
    {
        let shell = |bin: &str| find_shell(&path, bin).is_some();
        if shell("pwsh") {
            tools.push(RemoteTool {
                id: "pwsh".into(),
                label: "PowerShell 7".into(),
                is_cli: false,
            });
        }
        if shell("powershell") {
            tools.push(RemoteTool {
                id: "powershell".into(),
                label: "PowerShell".into(),
                is_cli: false,
            });
        }
        tools.push(RemoteTool {
            id: "cmd".into(),
            label: "CMD".into(),
            is_cli: false,
        });
        if shell("bash") {
            tools.push(RemoteTool {
                id: "bash".into(),
                label: "Bash".into(),
                is_cli: false,
            });
        }
    }
    #[cfg(not(windows))]
    {
        for (id, label) in [("bash", "Bash"), ("zsh", "Zsh"), ("sh", "Sh")] {
            if found(id) {
                tools.push(RemoteTool {
                    id: id.into(),
                    label: label.into(),
                    is_cli: false,
                });
            }
        }
    }
    for (id, label) in [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("agy", "Antigravity CLI"),
    ] {
        if found(id) {
            tools.push(RemoteTool {
                id: id.into(),
                label: label.into(),
                is_cli: true,
            });
        }
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_blocks_traversal_absolute_and_control_chars() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("src");
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("main.rs");
        fs::write(&file, "fn main() {}").unwrap();

        assert!(resolve_inside_project(root.path(), "src/main.rs").is_ok());
        assert_eq!(
            resolve_inside_project(root.path(), "../outside")
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
        assert_eq!(
            resolve_inside_project(root.path(), "src/../../outside")
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
        assert_eq!(
            resolve_inside_project(root.path(), &file.display().to_string())
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
        assert_eq!(
            resolve_inside_project(root.path(), "src/bad\0name")
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
    }

    #[test]
    fn add_rejects_filesystem_root_by_default() {
        let data = tempfile::tempdir().unwrap();
        let mut store = ProjectStore::load(data.path()).unwrap();
        #[cfg(windows)]
        let fs_root = Path::new(r"C:\");
        #[cfg(not(windows))]
        let fs_root = Path::new("/");
        assert!(store.add(fs_root, None, false).is_err());

        let proj = tempfile::tempdir().unwrap();
        let added = store.add(proj.path(), Some("demo".into()), false).unwrap();
        assert_eq!(added.name, "demo");
        assert!(store.remove(&added.id).unwrap());
        assert!(store.list().is_empty());
    }

    #[test]
    fn add_with_host_id_updates_existing_and_clear_empties_store() {
        let data = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        let mut store = ProjectStore::load(data.path()).unwrap();
        let first = store
            .add_with_host_id(proj.path(), Some("alpha".into()), None, false)
            .unwrap();
        assert_eq!(first.host_project_id, None);
        let updated = store
            .add_with_host_id(proj.path(), Some("alpha".into()), Some(42), false)
            .unwrap();
        assert_eq!(updated.id, first.id);
        assert_eq!(updated.host_project_id, Some(42));
        let reloaded = ProjectStore::load(data.path()).unwrap();
        assert_eq!(reloaded.list()[0].host_project_id, Some(42));
        let meta = store
            .add_with_meta(
                proj.path(),
                Some("alpha".into()),
                Some(42),
                vec!["Work".into(), "Rust".into()],
                Some("codex".into()),
                Some("code".into()),
                Some(0x3b82f6),
                false,
            )
            .unwrap();
        assert_eq!(meta.group, vec!["Work", "Rust"]);
        assert_eq!(meta.default_tool.as_deref(), Some("codex"));
        assert_eq!(meta.icon.as_deref(), Some("code"));
        assert_eq!(meta.color, Some(0x3b82f6));
        let remote = store.to_remote_projects("h-1");
        assert_eq!(remote[0].group, vec!["Work", "Rust"]);
        assert_eq!(remote[0].default_tool.as_deref(), Some("codex"));
        assert_eq!(store.clear().unwrap(), 1);
        assert!(store.list().is_empty());
    }

    #[test]
    fn projects_sharing_a_directory_keep_their_own_names_and_folders() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProjectStore::load(data.path()).unwrap();
        let mut share = |id: u64, name: &str, group: &str| {
            store
                .add_with_meta(
                    dir.path(),
                    Some(name.into()),
                    Some(id),
                    vec![group.into()],
                    None,
                    None,
                    None,
                    false,
                )
                .unwrap()
        };
        let api = share(1, "api", "Work");
        let review = share(2, "review", "Review");
        assert_ne!(api.id, review.id);
        // 再次共享只更新各自的记录，对端持有的项目 ID 不变。
        assert_eq!(share(1, "api", "Moved").id, api.id);
        assert_eq!(share(2, "review", "Review").id, review.id);
        let saved = ProjectStore::load(data.path()).unwrap();
        let rows: Vec<_> = saved
            .list()
            .iter()
            .map(|p| (p.host_project_id, p.name.as_str(), p.group.join("/")))
            .collect();
        assert_eq!(
            rows,
            [
                (Some(1), "api", "Moved".to_owned()),
                (Some(2), "review", "Review".to_owned()),
            ]
        );
        // 命令行按目录添加时不再新增第三条。
        store.add(dir.path(), None, false).unwrap();
        assert_eq!(store.list().len(), 2);
    }

    #[test]
    fn following_the_host_updates_only_bound_records() {
        let data = tempfile::tempdir().unwrap();
        let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
        let mut store = ProjectStore::load(data.path()).unwrap();
        // 第二条没有本机项目号，是命令行添加或很早以前共享的。
        for (i, dir) in dirs.iter().enumerate() {
            let host = (i != 1).then_some(i as u64);
            let icon = Some("code".into());
            store
                .add_with_meta(
                    dir.path(),
                    Some(format!("p{i}")),
                    host,
                    vec![],
                    None,
                    icon,
                    Some(7),
                    false,
                )
                .unwrap();
        }
        let before: Vec<_> = store.list().to_vec();
        let row = |id: u64, name: &str, group: &[&str]| ProjectRef {
            id,
            name: name.into(),
            path: "ignored".into(),
            group: group.iter().map(|g| g.to_string()).collect(),
            tool: Some("codex".into()),
            icon: None,
            color: None,
        };
        let rows = [
            row(3, "moved", &["Work", "Rust"]),
            row(9, "private", &["Secret"]),
            row(2, "p2", &[]),
            row(0, "p0", &["Work"]),
        ];
        assert!(store.follow_host(&rows).unwrap());
        let reloaded = ProjectStore::load(data.path()).unwrap();
        let names: Vec<_> = reloaded.list().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["moved", "p1", "p2", "p0"]);
        let moved = &reloaded.list()[0];
        assert_eq!((&moved.id, &moved.path), (&before[3].id, &before[3].path));
        assert_eq!(moved.group, ["Work", "Rust"]);
        assert_eq!(moved.default_tool.as_deref(), Some("codex"));
        // 本机取消了图标和颜色，对端也要清掉；没有对应项目的记录不动。
        assert_eq!((&moved.icon, moved.color), (&None, None));
        assert_eq!(reloaded.list()[1].icon.as_deref(), Some("code"));
        assert!(!store.follow_host(&rows).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_blocks_symlink_escape_on_unix() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "topsecret").unwrap();
        symlink(&secret, root.path().join("escape")).unwrap();
        assert_eq!(
            resolve_inside_project(root.path(), "escape")
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
    }
}
