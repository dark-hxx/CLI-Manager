//! 对端设备经远程插件修改本机项目树。
//!
//! 插件用事件 `workspace.project_write` 提出请求，宿主核对授权后执行，再把结果和已共享部分的
//! 最新样子回给插件。改动先落在副本上，全部成功才替换，失败不会留下改了一半的项目树。
use crate::{
    model::{self, Folder, Project, Settings, Tool},
    plugins::{
        PROJECTS_WRITE,
        exchange::{folder_path, shared_tree},
        label,
        remote_bridge::{ErrorCode, RpcError},
    },
    terminal::{parse_env, startup, validate_launch},
    workspace::Workspace,
};
use gpui::{AppContext as _, Context};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    hash::{BuildHasher, RandomState},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

pub(super) const EVENT: &str = "workspace.project_write";
const RESULT: &str = "workspace.project_write_result";
const MAX_DEPTH: usize = 32;

/// 带随机密钥，对端无法由修订号反推环境变量的值。
static REVISION_KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);

#[derive(Default)]
struct Applied {
    project: Option<u64>,
    folder: Option<u64>,
    reply: Option<Value>,
}

/// `Internal` 的说明会原样显示在对端，必须可读且不带用户填写的值。
fn refused(zh: &str, en: &str) -> RpcError {
    RpcError::new(ErrorCode::Internal, format!("{zh} / {en}"))
}

fn missing() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "project or folder not found")
}

fn read<T: DeserializeOwned + Default>(value: &Value) -> Result<T, RpcError> {
    // 不转发 serde 的错误，里面可能带有提交的值。
    Option::<T>::deserialize(value)
        .map(Option::unwrap_or_default)
        .map_err(|_| refused("提交的内容格式不对", "The submitted data is malformed"))
}

fn tool_key(tool: Tool) -> Option<&'static str> {
    // 插件在 Windows 上把 Git Bash 叫 `bash`。
    match tool {
        Tool::GitBash => Some("bash"),
        tool => super::remote_tool_key(tool),
    }
}

fn parse_tool(raw: Option<String>, cli: bool) -> Result<Option<Tool>, RpcError> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let tool = match raw.as_str() {
        "bash" if cfg!(windows) => Tool::GitBash,
        raw => super::parse_remote_tool(raw),
    };
    if tool_key(tool) != Some(raw.as_str()) || tool.is_shell() == cli {
        return Err(refused(
            "对方不支持所选的工具或 Shell",
            "The remote computer does not support this tool or shell",
        ));
    }
    Ok(Some(tool))
}

fn icon(value: &Value) -> Result<Option<String>, RpcError> {
    let icon = read::<Option<String>>(value)?.filter(|s| !s.is_empty());
    if icon
        .as_deref()
        .is_some_and(|key| crate::artwork::node_asset(key).is_none())
    {
        return Err(refused("图标无效", "Invalid icon"));
    }
    Ok(icon)
}

fn color(value: &Value) -> Result<Option<u32>, RpcError> {
    let color: Option<u32> = read(value)?;
    if color.is_some_and(|rgb| rgb > 0xff_ffff) {
        return Err(refused("颜色无效", "Invalid color"));
    }
    Ok(color)
}

/// 由各级名称找到目录，空路径是顶层。
fn folder_at(prefs: &Settings, path: &[String]) -> Result<Option<u64>, RpcError> {
    path.iter().try_fold(None, |parent, name| {
        prefs
            .folders
            .iter()
            .find(|f| f.parent == parent && f.name == *name)
            .map(|f| Some(f.id))
            .ok_or_else(missing)
    })
}

fn check_folder_name(
    prefs: &Settings,
    id: Option<u64>,
    parent: Option<u64>,
    name: &str,
) -> Result<(), RpcError> {
    if !label(name, 80) || name.contains('/') {
        return Err(refused(
            "请输入有效的目录名，不能过长，也不能包含 / 或控制字符",
            "Enter a shorter folder name without / or control characters",
        ));
    }
    let taken = |f: &Folder| Some(f.id) != id && f.parent == parent && f.name == name;
    if prefs.folders.iter().any(taken) {
        return Err(RpcError::new(
            ErrorCode::AlreadyExists,
            "a folder with this name already exists here",
        ));
    }
    Ok(())
}

fn check_depth(prefs: &Settings) -> Result<(), RpcError> {
    if prefs
        .folders
        .iter()
        .any(|f| folder_path(prefs, Some(f.id)).len() > MAX_DEPTH)
    {
        return Err(RpcError::new(
            ErrorCode::LimitExceeded,
            "too many folder levels",
        ));
    }
    Ok(())
}

fn find(prefs: &Settings, id: &Value) -> Result<Project, RpcError> {
    id.as_u64()
        .and_then(|id| prefs.project(id))
        .filter(|p| p.ssh.is_none())
        .cloned()
        .ok_or_else(missing)
}

fn revision(project: &Project) -> String {
    let bytes = serde_json::to_vec(project).unwrap_or_default();
    format!("{:016x}", REVISION_KEY.hash_one(bytes))
}

fn env_of(prefs: &Settings, project: &Project) -> BTreeMap<String, String> {
    parse_env(&project.env, prefs.lang)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// 编辑表单读取的内容；环境变量只给名称。
fn view(prefs: &Settings, p: &Project) -> Value {
    let shell = p.shell.or_else(|| p.tool.filter(|t| t.is_shell()));
    json!({
        "revision": revision(p),
        "name": p.name,
        "path": p.path,
        "group": folder_path(prefs, p.parent),
        "icon": p.icon,
        "color": p.color,
        "pinned": p.pinned,
        "tool": p.default_app().and_then(tool_key),
        "shell": shell.and_then(tool_key),
        "args": p.args,
        "startupCmd": p.startup_cmd,
        "env": env_of(prefs, p).into_keys().collect::<Vec<_>>(),
    })
}

fn patch_env(prefs: &Settings, project: &Project, patch: &Value) -> Result<String, RpcError> {
    let mut vars: BTreeMap<String, String> = read(&patch["set"])?;
    let old = env_of(prefs, project);
    for name in read::<Vec<String>>(&patch["keep"])? {
        if vars.contains_key(&name) {
            continue;
        }
        let value = old.get(&name).cloned().ok_or_else(|| {
            refused(
                "要保留的环境变量已不存在，请重新读取",
                "An environment variable to keep no longer exists; reload the project",
            )
        })?;
        vars.insert(name, value);
    }
    if vars.is_empty() {
        return Ok(String::new());
    }
    serde_json::to_string(&vars)
        .map_err(|_| refused("提交的内容格式不对", "The submitted data is malformed"))
}

/// 只改提交了的字段；`path` 是已核对存在的目录。
fn patch_project(
    prefs: &Settings,
    item: &mut Project,
    patch: &Value,
    path: Option<PathBuf>,
) -> Result<(), RpcError> {
    let fields = patch
        .as_object()
        .ok_or_else(|| refused("提交的内容格式不对", "The submitted data is malformed"))?;
    if let Some(path) = path {
        item.path = path;
    }
    // 旧记录把纯终端的 Shell 也存在 `tool` 里，编辑时归位。
    if item.shell.is_none() && item.tool.is_some_and(Tool::is_shell) {
        item.shell = item.tool.take();
    }
    for (key, value) in fields {
        match key.as_str() {
            "name" => item.name = read::<String>(value)?.trim().to_owned(),
            "group" => item.parent = folder_at(prefs, &read::<Vec<String>>(value)?)?,
            "icon" => item.icon = icon(value)?,
            "color" => item.color = color(value)?,
            "pinned" => item.pinned = read(value)?,
            "tool" => item.tool = parse_tool(read(value)?, true)?,
            "shell" => item.shell = parse_tool(read(value)?, false)?,
            "args" => item.args = read::<String>(value)?.trim().to_owned(),
            "startupCmd" => item.startup_cmd = read(value)?,
            "env" => item.env = patch_env(prefs, item, value)?,
            "path" | "id" | "revision" => {}
            _ => {
                return Err(RpcError::new(
                    ErrorCode::Unsupported,
                    "unsupported project field",
                ));
            }
        }
    }
    // 与本机表单一致：参数只属于 CLI，启动命令只属于纯终端。
    if item.tool.is_some() {
        item.startup_cmd.clear();
    } else {
        item.args.clear();
    }
    if item.name.is_empty() {
        item.name = model::folder_name(&item.path);
    }
    if !label(&item.name, 120) {
        return Err(refused(
            "项目名称过长或含控制字符",
            "Project name is too long or contains control characters",
        ));
    }
    validate_launch(&item.args, &item.env, prefs.lang)
        .and_then(|()| startup::validate(&item.startup_cmd, prefs.lang).map_err(Into::into))
        .map_err(|msg| RpcError::new(ErrorCode::Internal, msg))
}

fn blank(path: PathBuf) -> Project {
    Project {
        id: 0,
        name: String::new(),
        path,
        parent: None,
        icon: None,
        color: None,
        pinned: false,
        tool: None,
        shell: None,
        ssh: None,
        proxy: Default::default(),
        args: String::new(),
        startup_cmd: String::new(),
        env: String::new(),
        codex: None,
        claude: None,
    }
}

fn apply(
    prefs: &mut Settings,
    op: &str,
    params: &Value,
    path: Option<PathBuf>,
) -> Result<Applied, RpcError> {
    let failed = |e: anyhow::Error| RpcError::new(ErrorCode::Internal, e.to_string());
    let mut done = Applied::default();
    match op {
        "check" => {}
        "project.get" => {
            done.reply = Some(view(prefs, &find(prefs, &params["projectId"])?));
        }
        // 只给本机的插件启动程序用，插件不会把这些值发给对端。
        "project.launch" => {
            let item = find(prefs, &params["projectId"])?;
            let mut reply = view(prefs, &item);
            reply["env"] = json!(env_of(prefs, &item));
            done.reply = Some(reply);
        }
        "project.create" => {
            let source = &params["cloneOf"];
            let mut item = if source.is_null() {
                let path = path
                    .clone()
                    .ok_or_else(|| refused("请选择项目目录", "Choose a project folder"))?;
                blank(path)
            } else {
                find(prefs, source)?
            };
            item.pinned = false;
            patch_project(prefs, &mut item, &params["project"], path)?;
            item.id = prefs.allocate();
            done.project = Some(item.id);
            prefs.order.push(item.id);
            prefs.projects.push(item);
        }
        "project.update" => {
            let mut item = find(prefs, &params["projectId"])?;
            if params["revision"] != revision(&item) {
                return Err(RpcError::new(
                    ErrorCode::Conflict,
                    "the project was changed on the remote computer",
                ));
            }
            let (id, parent) = (item.id, item.parent);
            patch_project(prefs, &mut item, &params["patch"], path)?;
            if item.parent != parent {
                prefs.move_node(id, item.parent, None).map_err(failed)?;
            }
            *prefs.project_mut(id).ok_or_else(missing)? = item;
            done.project = Some(id);
        }
        "project.remove" => {
            find(prefs, &params["projectId"])?;
        }
        "project.folder.create" => {
            let path: Vec<String> = read(&params["path"])?;
            let (name, parent) = path.split_last().ok_or_else(missing)?;
            let parent = folder_at(prefs, parent)?;
            check_folder_name(prefs, None, parent, name.trim())?;
            let (icon, color) = (icon(&params["icon"])?, color(&params["color"])?);
            let id = prefs.create_folder(name.clone(), parent).map_err(failed)?;
            let folder = prefs.folder_mut(id).ok_or_else(missing)?;
            (folder.icon, folder.color) = (icon, color);
            check_depth(prefs)?;
            done.folder = Some(id);
        }
        "project.folder.update" => {
            let id =
                folder_at(prefs, &read::<Vec<String>>(&params["path"])?)?.ok_or_else(missing)?;
            let mut folder = prefs.folder(id).cloned().ok_or_else(missing)?;
            let patch = &params["patch"];
            if let Some(name) = patch.get("name") {
                folder.name = read::<String>(name)?.trim().to_owned();
            }
            if let Some(look) = patch.get("icon") {
                folder.icon = icon(look)?;
            }
            if let Some(rgb) = patch.get("color") {
                folder.color = color(rgb)?;
            }
            if let Some(parent) = patch.get("parent") {
                let parent = folder_at(prefs, &read::<Vec<String>>(parent)?)?;
                let mut cur = parent;
                for _ in 0..=prefs.folders.len() {
                    if cur == Some(id) {
                        return Err(RpcError::new(
                            ErrorCode::Conflict,
                            "cannot move a folder into itself",
                        ));
                    }
                    cur = cur.and_then(|id| prefs.folder(id)).and_then(|f| f.parent);
                }
                folder.parent = parent;
            }
            // 只改图标、颜色时不重新检查名称，本机可以有更长的目录名。
            let old = prefs.folder(id).ok_or_else(missing)?;
            let moved = old.parent != folder.parent;
            if moved || old.name != folder.name {
                check_folder_name(prefs, Some(id), folder.parent, &folder.name)?;
            }
            prefs
                .edit_folder(id, folder.name, folder.parent, folder.color)
                .map_err(failed)?;
            prefs.folder_mut(id).ok_or_else(missing)?.icon = folder.icon;
            if moved {
                check_depth(prefs)?;
            }
        }
        "project.folder.remove" => {
            let id =
                folder_at(prefs, &read::<Vec<String>>(&params["path"])?)?.ok_or_else(missing)?;
            prefs.remove_folder(id);
        }
        _ => {
            return Err(RpcError::new(
                ErrorCode::Unsupported,
                "unsupported project operation",
            ));
        }
    }
    Ok(done)
}

/// 提交的目录。读磁盘，在后台调用。
fn submitted_dir(params: &Value) -> Result<Option<PathBuf>, RpcError> {
    let raw = [&params["project"], &params["patch"]]
        .into_iter()
        .find_map(|v| v.get("path"));
    let Some(raw) = raw else {
        return Ok(None);
    };
    let raw: String = read(raw)?;
    let path = Path::new(raw.trim());
    if !path.is_absolute() {
        return Err(refused(
            "请填写对方电脑上的绝对路径",
            "Enter an absolute path on the remote computer",
        ));
    }
    model::project_input(path)
        .map(Some)
        .map_err(|_| refused("目录不存在或无法访问", "Folder not found or inaccessible"))
}

impl Workspace {
    pub(super) fn on_project_write(
        &mut self,
        plugin_id: &str,
        params: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(bridge) = super::link::bridge(plugin_id) else {
            return;
        };
        let plugin_id = plugin_id.to_owned();
        let request = params["requestId"].clone();
        let checked = cx.background_spawn(async move { (submitted_dir(&params), params) });
        cx.spawn(async move |view, cx| {
            let (path, params) = checked.await;
            let Ok(result) = view.update(cx, |ui, cx| {
                let result = ui.write_project(&plugin_id, &params, path, cx);
                cx.notify();
                result
            }) else {
                return;
            };
            let reply = match result {
                Ok(result) => json!({ "requestId": request, "result": result }),
                Err(error) => json!({ "requestId": request, "error": error }),
            };
            cx.background_spawn(async move {
                let _ = bridge.call(RESULT, reply, Duration::from_secs(10));
            })
            .await;
        })
        .detach();
    }

    fn may_write_projects(&self, plugin_id: &str) -> bool {
        self.plugins.items.iter().any(|it| {
            it.manifest.id == plugin_id
                && it.manifest.writes_projects()
                && it.values.get(PROJECTS_WRITE).and_then(Value::as_bool) == Some(true)
        })
    }

    fn write_project(
        &mut self,
        plugin_id: &str,
        params: &Value,
        path: Result<Option<PathBuf>, RpcError>,
        cx: &mut Context<Self>,
    ) -> Result<Value, RpcError> {
        if !self.may_write_projects(plugin_id) {
            return Err(RpcError::new(
                ErrorCode::Unauthorized,
                "project editing is not authorized",
            ));
        }
        let op = params["op"].as_str().unwrap_or_default();
        let reads = matches!(op, "check" | "project.get" | "project.launch");
        if !reads && !self.workspace_writable() {
            return Err(refused(
                "对方的工作区当前只读",
                "The remote workspace is read-only right now",
            ));
        }
        let target = params["projectId"].as_u64().unwrap_or_default();
        let mut next = self.prefs.clone();
        let done = apply(&mut next, op, params, path?)?;
        let old = self.prefs.project(target).map(|p| &p.path);
        let moved = op == "project.update" && old != next.project(target).map(|p| &p.path);
        if moved || op == "project.remove" {
            self.check_project_idle(target)?;
        }
        if op == "project.remove" {
            self.remove_project(target, cx);
        } else if !reads {
            next.validate()
                .map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))?;
            self.prefs = next;
            if moved {
                self.files.discard_project(target);
                if self.project_id() == Some(target) {
                    self.reload_project(cx);
                }
            }
            self.save();
        }
        let mut projects: Vec<u64> = read(&params["shared"]["projects"])?;
        let mut folders: Vec<u64> = read(&params["shared"]["folders"])?;
        projects.extend(done.project);
        folders.extend(done.folder);
        Ok(json!({
            "projectId": done.project,
            "folderId": done.folder,
            "project": done.reply,
            "path": done.project.and_then(|id| self.prefs.project(id)).map(|p| &p.path),
            "tree": shared_tree(&self.prefs, &projects, &folders),
        }))
    }

    /// 本机正在用的项目不能被对端换目录或移除。
    fn check_project_idle(&self, id: u64) -> Result<(), RpcError> {
        if self.files.has_unsaved(Some(id)) {
            return Err(refused(
                "对方电脑上这个项目有未保存的文件",
                "This project has unsaved files on the remote computer",
            ));
        }
        if self.tabs.iter().any(|t| t.project == id && t.live()) {
            return Err(refused(
                "对方电脑上这个项目还有运行中的会话，结束后再试",
                "Close this project's running sessions on the remote computer first",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(prefs: &mut Settings, op: &str, params: Value) -> Result<Applied, RpcError> {
        // 与正式流程一样只在成功时替换。
        let mut next = prefs.clone();
        let done = apply(&mut next, op, &params, submitted_dir(&params)?)?;
        next.validate().unwrap();
        *prefs = next;
        Ok(done)
    }

    fn code(prefs: &mut Settings, op: &str, params: Value) -> i32 {
        match run(prefs, op, params) {
            Ok(_) => 0,
            Err(e) => e.code,
        }
    }

    #[test]
    fn projects_are_created_edited_and_cloned_without_revealing_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Settings::default();
        run(
            &mut prefs,
            "project.folder.create",
            json!({ "path": ["Work"] }),
        )
        .unwrap();
        let made = run(
            &mut prefs,
            "project.create",
            json!({ "project": {
                "path": dir.path(), "name": "api", "group": ["Work"], "tool": "claude",
                "args": "--model opus", "env": { "set": { "DEMO": "value-one", "OLD": "value-two" } },
            }}),
        )
        .unwrap()
        .project
        .unwrap();
        let get = |prefs: &mut Settings| {
            run(prefs, "project.get", json!({ "projectId": made }))
                .unwrap()
                .reply
                .unwrap()
        };
        let shown = get(&mut prefs);
        assert_eq!(shown["group"], json!(["Work"]));
        assert_eq!(shown["env"], json!(["DEMO", "OLD"]));
        assert!(!shown.to_string().contains("value-"));

        let patch = json!({ "env": { "set": {}, "keep": ["DEMO"] }, "group": [], "pinned": true });
        let edit = json!({ "projectId": made, "revision": shown["revision"], "patch": patch });
        run(&mut prefs, "project.update", edit.clone()).unwrap();
        let item = prefs.project(made).unwrap();
        assert_eq!(item.env, r#"{"DEMO":"value-one"}"#);
        assert!(item.pinned && item.parent.is_none() && item.args == "--model opus");
        // 旧修订号不能覆盖后来的改动。
        assert_eq!(
            code(&mut prefs, "project.update", edit),
            ErrorCode::Conflict as i32
        );

        let copy = json!({ "cloneOf": made, "project": { "name": "copy" } });
        let copy = run(&mut prefs, "project.create", copy).unwrap().project;
        let copy = prefs.project(copy.unwrap()).unwrap();
        assert_eq!(copy.env, r#"{"DEMO":"value-one"}"#);
        assert!(!copy.pinned && copy.path == prefs.project(made).unwrap().path);
        let launch = json!({ "projectId": made });
        let launch = run(&mut prefs, "project.launch", launch).unwrap().reply;
        assert_eq!(launch.unwrap()["env"]["DEMO"], "value-one");
    }

    #[test]
    fn refused_changes_leave_the_tree_alone() {
        let mut prefs = Settings::default();
        for path in [json!(["a"]), json!(["a", "b"]), json!(["c"])] {
            run(&mut prefs, "project.folder.create", json!({ "path": path })).unwrap();
        }
        let before = serde_json::to_value(&prefs).unwrap();
        let edit = |patch: Value| json!({ "path": ["a"], "patch": patch });
        for (op, params, want) in [
            (
                "project.folder.create",
                json!({ "path": ["c"] }),
                ErrorCode::AlreadyExists,
            ),
            (
                "project.folder.update",
                edit(json!({ "name": "c" })),
                ErrorCode::AlreadyExists,
            ),
            (
                "project.folder.update",
                edit(json!({ "parent": ["a", "b"] })),
                ErrorCode::Conflict,
            ),
            (
                "project.folder.update",
                edit(json!({ "icon": "no-such" })),
                ErrorCode::Internal,
            ),
            (
                "project.folder.remove",
                json!({ "path": ["gone"] }),
                ErrorCode::NotFound,
            ),
            (
                "project.remove",
                json!({ "projectId": 999 }),
                ErrorCode::NotFound,
            ),
            (
                "project.create",
                json!({ "project": { "path": "relative" } }),
                ErrorCode::Internal,
            ),
            ("project.erase", json!({}), ErrorCode::Unsupported),
        ] {
            assert_eq!(code(&mut prefs, op, params), want as i32, "{op}");
        }
        assert_eq!(serde_json::to_value(&prefs).unwrap(), before);
        run(
            &mut prefs,
            "project.folder.update",
            edit(json!({ "name": "z", "parent": ["c"] })),
        )
        .unwrap();
        let moved = folder_at(&prefs, &["c", "z", "b"].map(String::from)).unwrap();
        assert!(moved.is_some());
    }
}
