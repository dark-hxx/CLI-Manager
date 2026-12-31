//! 主控端对共享清单的改动：项目的新建、修改、克隆，目录的新建、改名、移动、解散。
//!
//! 这些改动只用于没有界面的被控端；桌面版的项目树归宿主管，改动见 `rpc/project/desktop.rs`。
//! 每次改动先写文件，成功后才替换内存里的清单。
use super::{
    EnvVars, MAX_PROJECTS, ProjectFile, ProjectStore, StoredFolder, StoredProject, dir_name,
    new_id, rules, strip_win_verbatim, write_file,
};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError, workspace::RemoteFolder};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};

/// 本插件会启动的 CLI；其余编号都当作 Shell。
pub const CLIS: [(&str, &str); 3] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("agy", "Antigravity CLI"),
];

#[cfg(windows)]
const SHELLS: &[&str] = &["pwsh", "powershell", "cmd", "bash"];
#[cfg(not(windows))]
const SHELLS: &[&str] = &["bash", "zsh", "sh"];

pub fn is_cli(id: &str) -> bool {
    CLIS.iter().any(|(cli, _)| *cli == id)
}

#[derive(Default)]
struct EnvPatch {
    set: BTreeMap<String, String>,
    keep: Vec<String>,
}

/// 主控端提交的字段。没有提交的是 `None`，明确清空的是 `Some(None)` 或空值。
#[derive(Default)]
pub struct Patch {
    name: Option<String>,
    path: Option<PathBuf>,
    group: Option<Vec<String>>,
    icon: Option<Option<String>>,
    color: Option<Option<u32>>,
    pinned: Option<bool>,
    tool: Option<Option<String>>,
    shell: Option<Option<String>>,
    args: Option<String>,
    startup_cmd: Option<String>,
    env: Option<EnvPatch>,
}

fn not_found() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "project or folder not found")
}

fn known(id: Option<String>, list: &[&str]) -> Result<Option<String>, RpcError> {
    match id.filter(|s| !s.is_empty()) {
        Some(id) if !list.contains(&id.as_str()) => Err(rules::refused(
            "对方不支持所选的工具或 Shell",
            "The remote computer does not support this tool or shell",
        )),
        other => Ok(other),
    }
}

fn read<T: DeserializeOwned>(value: Value) -> Result<Option<T>, RpcError> {
    // 不转发 serde 的错误，里面可能带有提交的值。
    serde_json::from_value(value).map_err(|_| {
        rules::refused(
            "提交的项目内容格式不对",
            "The submitted project data is malformed",
        )
    })
}

impl Patch {
    /// 会检查目录是否存在，调用时不要持锁。
    pub fn parse(value: Value) -> Result<Self, RpcError> {
        let Value::Object(fields) = value else {
            return Err(rules::refused(
                "提交的项目内容格式不对",
                "The submitted project data is malformed",
            ));
        };
        let mut patch = Self::default();
        for (key, value) in fields {
            match key.as_str() {
                "name" => patch.name = Some(read(value)?.unwrap_or_default()),
                "path" => {
                    let raw: String = read(value)?.unwrap_or_default();
                    patch.path = Some(rules::directory(&raw)?);
                }
                "group" => patch.group = Some(read(value)?.unwrap_or_default()),
                "icon" => {
                    let icon: Option<String> = read(value)?;
                    let icon = icon.filter(|i| !i.trim().is_empty());
                    patch.icon = Some(icon.map(|i| rules::icon(&i)).transpose()?);
                }
                "color" => patch.color = Some(read(value)?.map(rules::color).transpose()?),
                "pinned" => patch.pinned = Some(read(value)?.unwrap_or_default()),
                "tool" => {
                    patch.tool = Some(known(read(value)?, &CLIS.map(|(id, _)| id))?);
                }
                "shell" => patch.shell = Some(known(read(value)?, SHELLS)?),
                "args" => {
                    let args: String = read(value)?.unwrap_or_default();
                    rules::parse_args(&args)?;
                    patch.args = Some(args.trim().into());
                }
                "startupCmd" => {
                    let raw: String = read(value)?.unwrap_or_default();
                    rules::check_startup(&raw)?;
                    patch.startup_cmd = Some(raw);
                }
                "env" => patch.env = Some(env_patch(value)?),
                // 命令行运行的被控端没有这两项设置，只接受「跟随默认」。
                "proxy" if value.is_null() || value["mode"] == "follow" => {}
                "providers"
                    if value.is_null()
                        || value
                            .as_object()
                            .is_some_and(|m| m.values().all(Value::is_null)) => {}
                // 读取结果里的标识，克隆时可能原样带回。
                "id" | "revision" => {}
                _ => {
                    return Err(RpcError::new(
                        ErrorCode::Unsupported,
                        format!("unsupported project field: {key}"),
                    ));
                }
            }
        }
        Ok(patch)
    }

    pub fn moves(&self, project: &StoredProject) -> bool {
        self.path.as_ref().is_some_and(|p| *p != project.path)
    }

    fn apply(self, target: &mut StoredProject) -> Result<(), RpcError> {
        if let Some(path) = self.path {
            target.path = path;
        }
        if let Some(name) = self.name {
            target.name = if name.trim().is_empty() {
                dir_name(&target.path)
            } else {
                rules::project_name(&name)?
            };
        }
        if let Some(group) = self.group {
            target.group = group;
        }
        if let Some(icon) = self.icon {
            target.icon = icon;
        }
        if let Some(color) = self.color {
            target.color = color;
        }
        if let Some(pinned) = self.pinned {
            target.pinned = pinned;
        }
        // 旧记录把纯终端的 Shell 也存在 `default_tool` 里，编辑时归位。
        if target.shell.is_none() && target.default_tool.as_deref().is_some_and(|t| !is_cli(t)) {
            target.shell = target.default_tool.take();
        }
        if let Some(tool) = self.tool {
            target.default_tool = tool;
        }
        if let Some(shell) = self.shell {
            target.shell = shell;
        }
        if let Some(args) = self.args {
            target.args = args;
        }
        if let Some(raw) = self.startup_cmd {
            target.startup_cmd = raw;
        }
        // 与本机表单一致：参数只属于 CLI，启动命令只属于纯终端。
        if target.default_tool.is_some() {
            target.startup_cmd.clear();
        } else {
            target.args.clear();
        }
        if let Some(env) = self.env {
            let mut vars = env.set;
            for name in env.keep {
                if vars.contains_key(&name) {
                    continue;
                }
                let value = target.env.0.get(&name).cloned().ok_or_else(|| {
                    rules::refused(
                        "要保留的环境变量已不存在，请重新读取",
                        "An environment variable to keep no longer exists; reload the project",
                    )
                })?;
                vars.insert(name, value);
            }
            let vars = EnvVars(vars);
            rules::check_env(&vars)?;
            target.env = vars;
        }
        Ok(())
    }
}

fn env_patch(value: Value) -> Result<EnvPatch, RpcError> {
    let Value::Object(mut fields) = value else {
        // `null` 清空全部变量。
        return read::<()>(value).map(|_| EnvPatch::default());
    };
    Ok(EnvPatch {
        set: read(fields.remove("set").unwrap_or_default())?.unwrap_or_default(),
        keep: read(fields.remove("keep").unwrap_or_default())?.unwrap_or_default(),
    })
}

/// 目录的改动，没有提交的是 `None`。
#[derive(Default)]
pub struct FolderPatch {
    name: Option<String>,
    parent: Option<Vec<String>>,
    icon: Option<Option<String>>,
    color: Option<Option<u32>>,
}

impl FolderPatch {
    pub fn parse(value: &Value) -> Result<Self, RpcError> {
        let mut patch = Self::default();
        let Some(fields) = value.as_object() else {
            return Ok(patch);
        };
        for (key, value) in fields {
            let value = value.clone();
            match key.as_str() {
                "name" => {
                    let raw: String = read(value)?.unwrap_or_default();
                    patch.name = Some(rules::folder_name(&raw)?);
                }
                "parent" => patch.parent = Some(read(value)?.unwrap_or_default()),
                "icon" => {
                    let icon: Option<String> = read(value)?;
                    let icon = icon.filter(|i| !i.trim().is_empty());
                    patch.icon = Some(icon.map(|i| rules::icon(&i)).transpose()?);
                }
                "color" => patch.color = Some(read(value)?.map(rules::color).transpose()?),
                _ => {
                    return Err(RpcError::new(
                        ErrorCode::Unsupported,
                        format!("unsupported folder field: {key}"),
                    ));
                }
            }
        }
        Ok(patch)
    }
}

/// 与兄弟目录重名时加序号，并保证加上序号后仍不超过名称上限。
fn free_name(name: &str, taken: &HashSet<String>) -> String {
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let mut end = name.len().min(rules::MAX_FOLDER_NAME - suffix.len());
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{suffix}", name[..end].trim_end())
        })
        .find(|name| !taken.contains(name))
        .unwrap_or_default()
}

fn replace_prefix(path: &mut Vec<String>, from: &[String], to: &[String]) {
    if path.starts_with(from) {
        path.splice(..from.len(), to.iter().cloned());
    }
}

impl ProjectStore {
    /// 对端能看到的目录，父目录排在前面：单独保存的，加上项目所在的各级目录。
    fn visible(&self) -> Vec<StoredFolder> {
        let mut out: Vec<StoredFolder> = Vec::new();
        let mut seen = HashSet::new();
        let saved = self.folders.iter().map(|f| &f.path);
        for path in saved.chain(self.projects.iter().map(|p| &p.group)) {
            for depth in 1..=path.len() {
                let part = &path[..depth];
                if seen.insert(part.to_vec()) {
                    let known = self.folders.iter().find(|f| f.path == part);
                    out.push(known.cloned().unwrap_or(StoredFolder {
                        path: part.to_vec(),
                        icon: None,
                        color: None,
                        host_folder_id: None,
                    }));
                }
            }
        }
        out
    }

    pub fn remote_folders(&self) -> Vec<RemoteFolder> {
        self.visible()
            .into_iter()
            .map(|f| RemoteFolder {
                path: f.path,
                icon: f.icon,
                color: f.color,
            })
            .collect()
    }

    pub fn revision(&self, project: &StoredProject) -> String {
        let mut hash = Sha256::new();
        hash.update(self.salt);
        hash.update(serde_json::to_vec(project).unwrap_or_default());
        hash.finalize()[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// 编辑表单读取的内容；环境变量只给名称。
    pub fn view(&self, project: &StoredProject) -> Value {
        let (tool, shell) = match project.default_tool.as_deref() {
            Some(id) if !is_cli(id) => (None, project.shell.as_deref().or(Some(id))),
            tool => (tool, project.shell.as_deref()),
        };
        json!({
            "id": project.id,
            "revision": self.revision(project),
            "name": project.name,
            "path": strip_win_verbatim(&project.path),
            "group": project.group,
            "icon": project.icon,
            "color": project.color,
            "pinned": project.pinned,
            "tool": tool,
            "shell": shell,
            "args": project.args,
            "startupCmd": project.startup_cmd,
            "env": project.env.0.keys().collect::<Vec<_>>(),
            "proxy": { "mode": "follow", "url": "", "bypass": "", "hasAuth": false },
            "providers": { "codex": null, "claude": null },
        })
    }

    pub(super) fn commit(
        &mut self,
        projects: Vec<StoredProject>,
        folders: Vec<StoredFolder>,
    ) -> Result<(), RpcError> {
        let data = ProjectFile { projects, folders };
        write_file(&self.file, &data).map_err(|_| {
            rules::refused(
                "对方电脑保存项目清单失败",
                "The remote computer could not save its project list",
            )
        })?;
        self.projects = data.projects;
        self.folders = data.folders;
        Ok(())
    }

    fn check_group(&self, group: &[String]) -> Result<(), RpcError> {
        if group.is_empty() || self.visible().iter().any(|f| f.path == group) {
            return Ok(());
        }
        Err(RpcError::new(ErrorCode::NotFound, "folder not found"))
    }

    pub fn create(
        &mut self,
        patch: Patch,
        clone_of: Option<&str>,
    ) -> Result<StoredProject, RpcError> {
        if self.projects.len() >= MAX_PROJECTS {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                format!("project limit ({MAX_PROJECTS}) reached"),
            ));
        }
        let source = match clone_of {
            Some(id) => Some(self.find(id).cloned().ok_or_else(not_found)?),
            None => None,
        };
        let mut project = source.unwrap_or_default();
        project.id = new_id();
        project.host_project_id = None;
        project.pinned = false;
        patch.apply(&mut project)?;
        if project.path.as_os_str().is_empty() {
            return Err(rules::refused("请选择项目目录", "Choose a project folder"));
        }
        if project.name.is_empty() {
            project.name = dir_name(&project.path);
        }
        self.check_group(&project.group)?;
        let mut projects = self.projects.clone();
        projects.push(project.clone());
        self.commit(projects, self.visible())?;
        Ok(project)
    }

    pub fn update(
        &mut self,
        id: &str,
        revision: &str,
        patch: Patch,
    ) -> Result<StoredProject, RpcError> {
        let index = self
            .projects
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(not_found)?;
        let mut project = self.projects[index].clone();
        if self.revision(&project) != revision {
            return Err(RpcError::new(
                ErrorCode::Conflict,
                "the project was changed on the remote computer",
            ));
        }
        let regrouped = patch.group.is_some();
        patch.apply(&mut project)?;
        if regrouped {
            self.check_group(&project.group)?;
        }
        let mut projects = self.projects.clone();
        projects[index] = project.clone();
        // 目录原先可能只由这个项目推出，移走之后仍要留着。
        self.commit(projects, self.visible())?;
        Ok(project)
    }

    pub fn remove_entry(&mut self, id: &str) -> Result<(), RpcError> {
        let mut projects = self.projects.clone();
        projects.retain(|p| p.id != id);
        if projects.len() == self.projects.len() {
            return Err(not_found());
        }
        self.commit(projects, self.visible())
    }

    pub fn create_folder(&mut self, path: Vec<String>, patch: FolderPatch) -> Result<(), RpcError> {
        let Some((name, parent)) = path.split_last() else {
            return Err(not_found());
        };
        let mut path = parent.to_vec();
        self.check_group(&path)?;
        path.push(rules::folder_name(name)?);
        let mut folders = self.visible();
        if path.len() > rules::MAX_FOLDER_DEPTH || folders.len() >= MAX_PROJECTS {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "too many folders or folder levels",
            ));
        }
        if folders.iter().any(|f| f.path == path) {
            return Err(already_exists());
        }
        folders.push(StoredFolder {
            path,
            icon: patch.icon.flatten(),
            color: patch.color.flatten(),
            host_folder_id: None,
        });
        self.commit(self.projects.clone(), folders)
    }

    pub fn update_folder(&mut self, path: &[String], patch: FolderPatch) -> Result<(), RpcError> {
        let mut folders = self.visible();
        let folder = folders
            .iter_mut()
            .find(|f| f.path == path)
            .ok_or_else(not_found)?;
        let Some((name, parent)) = path.split_last() else {
            return Err(not_found());
        };
        if let Some(icon) = patch.icon {
            folder.icon = icon;
        }
        if let Some(color) = patch.color {
            folder.color = color;
        }
        let mut target = patch.parent.unwrap_or_else(|| parent.to_vec());
        if target.starts_with(path) {
            return Err(RpcError::new(
                ErrorCode::Conflict,
                "cannot move a folder into itself",
            ));
        }
        self.check_group(&target)?;
        target.push(patch.name.unwrap_or_else(|| name.clone()));
        let mut projects = self.projects.clone();
        if target != path {
            if folders.iter().any(|f| f.path == target) {
                return Err(already_exists());
            }
            let inner = folders.iter().filter(|f| f.path.starts_with(path));
            let depth = inner.map(|f| f.path.len()).max().unwrap_or(path.len());
            if depth - path.len() + target.len() > rules::MAX_FOLDER_DEPTH {
                return Err(RpcError::new(
                    ErrorCode::LimitExceeded,
                    "too many folder levels",
                ));
            }
            for folder in &mut folders {
                replace_prefix(&mut folder.path, path, &target);
            }
            for project in &mut projects {
                replace_prefix(&mut project.group, path, &target);
            }
        }
        self.commit(projects, folders)
    }

    /// 解散目录：里面的项目和子目录移到上一级，重名的子目录加序号。
    pub fn remove_folder(&mut self, path: &[String]) -> Result<(), RpcError> {
        let mut folders = self.visible();
        let index = folders
            .iter()
            .position(|f| f.path == path)
            .ok_or_else(not_found)?;
        folders.remove(index);
        let depth = path.len();
        let parent = &path[..depth - 1];
        let mut taken: HashSet<String> = folders
            .iter()
            .filter(|f| f.path.len() == depth && f.path.starts_with(parent))
            .map(|f| f.path[depth - 1].clone())
            .collect();
        let children: Vec<String> = folders
            .iter()
            .filter(|f| f.path.len() == depth + 1 && f.path.starts_with(path))
            .map(|f| f.path[depth].clone())
            .collect();
        // 先占用没有冲突的原名，再给冲突的分配序号。
        let clash: Vec<bool> = children.iter().map(|n| !taken.insert(n.clone())).collect();
        let mut names = BTreeMap::new();
        for (name, clash) in children.into_iter().zip(clash) {
            let kept = if clash {
                free_name(&name, &taken)
            } else {
                name.clone()
            };
            taken.insert(kept.clone());
            names.insert(name, kept);
        }
        // 每条路径只按原名换一次：目录里可能还有同名的下级目录。
        let lift = |old: &mut Vec<String>| {
            if !old.starts_with(path) {
                return;
            }
            let mut rest = old.split_off(depth);
            old.pop();
            if let Some(name) = rest.first_mut().and_then(|n| Some((names.get(n)?, n))) {
                *name.1 = name.0.clone();
            }
            old.append(&mut rest);
        };
        for folder in &mut folders {
            lift(&mut folder.path);
        }
        let mut projects = self.projects.clone();
        for project in &mut projects {
            lift(&mut project.group);
        }
        self.commit(projects, folders)
    }
}

fn already_exists() -> RpcError {
    RpcError::new(
        ErrorCode::AlreadyExists,
        "a folder with this name already exists here",
    )
}
