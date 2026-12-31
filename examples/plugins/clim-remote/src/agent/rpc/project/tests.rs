use super::*;
use crate::agent::rpc::dispatch;
use std::{fs, path::Path, sync::atomic::AtomicBool};

struct Host {
    state: Arc<AgentState>,
    data: tempfile::TempDir,
    work: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let state = AgentState::load(data.path(), "127.0.0.1:0".parse().unwrap()).unwrap();
        Self {
            state,
            data,
            work: tempfile::tempdir().unwrap(),
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let caller = self.state.caller(None, false);
        dispatch(&self.state, &caller, method, params, Vec::new()).map(|r| r.result)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    fn code(&self, method: &str, params: Value) -> i32 {
        self.call(method, params).unwrap_err().code
    }

    fn create(&self, mut project: Value) -> Value {
        project["path"] = json!(self.work.path());
        self.ok("project.create", json!({ "project": project }))["project"].clone()
    }

    fn get(&self, id: &Value) -> Value {
        self.ok("project.get", json!({ "remoteProjectId": id }))["project"].clone()
    }

    fn folders(&self) -> Vec<String> {
        let tree = self.ok("workspace.list_projects", json!({}));
        let rows = tree["folders"].as_array().unwrap();
        rows.iter().map(|f| join(&f["path"])).collect()
    }

    fn saved(&self) -> String {
        fs::read_to_string(self.data.path().join("projects.json")).unwrap()
    }
}

fn join(path: &Value) -> String {
    let parts: Vec<_> = path
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    parts.join("/")
}

const METHODS: [&str; 10] = [
    "project.options",
    "project.get",
    "project.create",
    "project.update",
    "project.remove",
    "project.folder.create",
    "project.folder.update",
    "project.folder.remove",
    "project.browse",
    "project.mkdir",
];

#[test]
fn view_only_devices_cannot_use_any_project_method() {
    let host = Host::new();
    let viewer = Caller {
        device_id: None,
        read_only: true,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    for method in METHODS {
        let err = dispatch(&host.state, &viewer, method, json!({}), Vec::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::ReadOnly as i32, "{method}");
    }
}

/// 桌面版的项目树归宿主管，直接改清单会与它脱节。
#[test]
fn a_desktop_host_without_project_support_reports_why_and_changes_nothing() {
    let host = Host::new();
    host.state.desktop.store(true, Ordering::Release);
    let options = host.ok("project.options", json!({}))["options"].clone();
    assert_eq!(options["writable"], false);
    assert_eq!(options["reason"], "host_outdated");
    for method in &METHODS[1..] {
        let code = host.code(method, json!({ "path": ["a"] }));
        assert_eq!(code, ErrorCode::Unsupported as i32, "{method}");
    }
    assert!(!host.data.path().join("projects.json").exists());
}

#[test]
fn environment_values_are_kept_replaced_and_dropped_without_being_returned() {
    let host = Host::new();
    let made = host.create(json!({
        "name": "api", "tool": "claude", "args": "--model opus",
        "env": { "set": { "DEMO": "value-one", "MODE": "value-two", "OLD": "value-three" } },
    }));
    assert_eq!(made["env"], json!(["DEMO", "MODE", "OLD"]));
    let updated = host.ok(
        "project.update",
        json!({
            "remoteProjectId": made["id"], "revision": made["revision"],
            "patch": { "env": { "set": { "MODE": "value-new" }, "keep": ["DEMO"] } },
        }),
    );
    assert_eq!(updated["project"]["env"], json!(["DEMO", "MODE"]));
    assert_eq!(updated["project"]["args"], "--model opus");
    for reply in [&made, &updated, &host.get(&made["id"])] {
        assert!(!reply.to_string().contains("value-"), "{reply}");
    }
    let admin = host.state.handle_admin(crate::agent::admin_ipc::AdminReq {
        method: "projects.list".into(),
        params: json!({}),
    });
    assert!(!admin.result.unwrap().to_string().contains("value-"));
    assert!(!format!("{:?}", host.state.projects.lock().unwrap().list()).contains("value-"));
    let saved = host.saved();
    assert!(saved.contains("value-one") && saved.contains("value-new"));
    assert!(!saved.contains("value-two") && !saved.contains("value-three"));

    // 保留一个不存在的变量说明表单已经过时，不能悄悄丢掉。
    let err = host
        .call(
            "project.update",
            json!({
                "remoteProjectId": made["id"], "revision": updated["project"]["revision"],
                "patch": { "env": { "keep": ["OLD"] } },
            }),
        )
        .unwrap_err();
    assert!(!err.message.contains("OLD"));
    let cleared = host.ok(
        "project.update",
        json!({
            "remoteProjectId": made["id"], "revision": updated["project"]["revision"],
            "patch": { "env": null },
        }),
    );
    assert_eq!(cleared["project"]["env"], json!([]));
}

#[test]
fn cloning_copies_environment_values_on_the_controlled_side() {
    let host = Host::new();
    let source = host.create(json!({
        "name": "api", "tool": "codex", "args": "--search", "color": 255, "pinned": true,
        "env": { "set": { "DEMO": "value-one", "MODE": "value-two" } },
    }));
    let copy = host.ok(
        "project.create",
        json!({
            "cloneOf": source["id"],
            "project": { "name": "copy", "env": { "keep": ["DEMO"], "set": { "NEW": "value-new" } } },
        }),
    )["project"]
        .clone();
    assert_ne!(copy["id"], source["id"]);
    assert_eq!(copy["path"], source["path"]);
    assert_eq!(copy["args"], "--search");
    assert_eq!(copy["color"], 255);
    assert_eq!(copy["pinned"], false);
    assert_eq!(copy["env"], json!(["DEMO", "NEW"]));
    let store = host.state.projects.lock().unwrap();
    let env = &store.find(copy["id"].as_str().unwrap()).unwrap().env.0;
    assert_eq!(env["DEMO"], "value-one");
    assert_eq!(env["NEW"], "value-new");
    drop(store);
    // 没有源项目时无从保留。
    let bad = json!({ "project": { "path": host.work.path(), "env": { "keep": ["DEMO"] } } });
    assert!(host.call("project.create", bad).is_err());
    let missing = json!({ "cloneOf": "p-none", "project": {} });
    assert_eq!(
        host.code("project.create", missing),
        ErrorCode::NotFound as i32
    );
}

#[test]
fn a_stale_revision_is_a_conflict_and_changes_nothing() {
    let host = Host::new();
    let made = host.create(json!({ "name": "api" }));
    let rename = |revision: &Value, name: &str| {
        host.call(
            "project.update",
            json!({
                "remoteProjectId": made["id"], "revision": revision, "patch": { "name": name },
            }),
        )
    };
    let next = rename(&made["revision"], "api-2").unwrap();
    assert_ne!(next["project"]["revision"], made["revision"]);
    assert_eq!(
        rename(&made["revision"], "late").unwrap_err().code,
        ErrorCode::Conflict as i32
    );
    assert_eq!(host.get(&made["id"])["name"], "api-2");
    assert_eq!(
        host.code(
            "project.update",
            json!({ "remoteProjectId": "p-none", "revision": "", "patch": {} })
        ),
        ErrorCode::NotFound as i32
    );
}

#[test]
fn launch_fields_follow_the_same_rules_as_the_local_form() {
    let host = Host::new();
    let shell = json!({ "name": "", "startupCmd": "npm run dev", "args": "--ignored" });
    let made = host.create(shell);
    let dir = host.work.path().file_name().unwrap().to_str().unwrap();
    assert_eq!(made["name"], dir);
    assert_eq!(made["startupCmd"], "npm run dev");
    assert_eq!(made["args"], "");
    let with_cli = host.ok(
        "project.update",
        json!({
            "remoteProjectId": made["id"], "revision": made["revision"],
            "patch": { "tool": "claude", "args": "--continue" },
        }),
    );
    assert_eq!(with_cli["project"]["startupCmd"], "");
    assert_eq!(with_cli["project"]["args"], "--continue");

    for bad in [
        json!({ "path": "relative" }),
        json!({ "path": host.work.path().join("missing") }),
        json!({ "tool": "rm" }),
        json!({ "shell": "claude" }),
        json!({ "args": "--api-key=hidden" }),
        json!({ "env": { "set": { "API_TOKEN": "hidden" } } }),
        json!({ "env": { "set": { "PATHEXT": "hidden" } } }),
        json!({ "env": { "set": { "A": 1 } } }),
        json!({ "proxy": { "mode": "custom", "url": "http://hidden" } }),
        json!({ "providers": { "claude": "12" } }),
        json!({ "color": 0x1000000 }),
        json!({ "group": ["missing"] }),
    ] {
        let params = json!({
            "remoteProjectId": made["id"], "revision": with_cli["project"]["revision"],
            "patch": bad,
        });
        let err = host.call("project.update", params).unwrap_err();
        assert!(!err.message.contains("hidden"), "{}", err.message);
    }
    assert_eq!(host.get(&made["id"]), with_cli["project"]);
}

#[test]
fn folders_can_be_nested_renamed_moved_and_dissolved() {
    let host = Host::new();
    let add = |path: Value| host.call("project.folder.create", json!({ "path": path }));
    for path in [
        json!(["Work"]),
        json!(["Work", "Api"]),
        json!(["Work", "Api", "Work"]),
        json!(["Api"]),
    ] {
        add(path).unwrap();
    }
    let code = |r: Result<Value, RpcError>| r.unwrap_err().code;
    assert_eq!(code(add(json!(["Api"]))), ErrorCode::AlreadyExists as i32);
    assert_eq!(code(add(json!(["None", "x"]))), ErrorCode::NotFound as i32);
    assert!(add(json!(["a/b"])).is_err());

    let made = host.create(json!({ "name": "api", "group": ["Work", "Api"] }));
    let edit = |path: Value, patch: Value| {
        host.call(
            "project.folder.update",
            json!({ "path": path, "patch": patch }),
        )
    };
    // 移进自身或子目录。
    for parent in [json!(["Work"]), json!(["Work", "Api"])] {
        let moved = edit(json!(["Work"]), json!({ "parent": parent }));
        assert_eq!(code(moved), ErrorCode::Conflict as i32);
    }
    assert_eq!(
        code(edit(json!(["Work", "Api"]), json!({ "parent": [] }))),
        ErrorCode::AlreadyExists as i32
    );
    edit(json!(["Work"]), json!({ "name": "Job", "color": 255 })).unwrap();
    assert_eq!(
        code(edit(json!(["Work"]), json!({ "name": "x" }))),
        ErrorCode::NotFound as i32
    );
    assert_eq!(host.get(&made["id"])["group"], json!(["Job", "Api"]));

    // 解散时下级目录上移，与已有目录重名的加序号；更深一级的同名目录不受影响。
    host.ok("project.folder.remove", json!({ "path": ["Job"] }));
    assert_eq!(host.folders(), ["Api (2)", "Api (2)/Work", "Api"]);
    assert_eq!(host.get(&made["id"])["group"], json!(["Api (2)"]));
    host.ok("project.folder.remove", json!({ "path": ["Api (2)"] }));
    assert_eq!(host.folders(), ["Work", "Api"]);
    assert_eq!(host.get(&made["id"])["group"], json!([]));
    assert!(host.work.path().is_dir());
}

#[test]
fn a_folder_stays_after_its_last_project_leaves_and_removal_keeps_files() {
    let host = Host::new();
    let file = host.work.path().join("keep.txt");
    fs::write(&file, "x").unwrap();
    // 桌面版旧清单只有项目的 `group`，没有目录记录。
    host.state
        .projects
        .lock()
        .unwrap()
        .add_with_meta(
            host.work.path(),
            Some("api".into()),
            None,
            vec!["Work".into()],
            None,
            None,
            None,
            false,
        )
        .unwrap();
    assert_eq!(host.folders(), ["Work"]);
    let tree = host.ok("workspace.list_projects", json!({}));
    let id = tree["projects"][0]["remoteProjectId"].clone();
    host.ok("project.remove", json!({ "remoteProjectId": id }));
    assert_eq!(host.folders(), ["Work"]);
    assert!(file.exists());
    assert_eq!(
        host.code("project.remove", json!({ "remoteProjectId": id })),
        ErrorCode::NotFound as i32
    );
}

#[test]
fn older_project_files_still_load() {
    let data = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let old = json!({ "projects": [
        { "id": "p-1", "name": "api", "path": work.path(), "group": ["Work"], "defaultTool": "pwsh" },
        { "id": "p-2", "name": "web", "path": work.path(), "defaultTool": "codex" },
    ] });
    fs::write(data.path().join("projects.json"), old.to_string()).unwrap();
    let store = ProjectStore::load(data.path()).unwrap();
    let shell = store.view(store.find("p-1").unwrap());
    // 旧记录把纯终端的 Shell 存在默认工具里。
    assert_eq!(
        (&shell["tool"], &shell["shell"]),
        (&Value::Null, &json!("pwsh"))
    );
    assert_eq!(shell["env"], json!([]));
    assert_eq!(store.view(store.find("p-2").unwrap())["tool"], "codex");
    assert_eq!(store.remote_folders()[0].path, ["Work"]);
    assert_eq!(
        store.to_remote_projects("h")[0].default_tool.as_deref(),
        Some("pwsh")
    );
}

#[test]
fn changes_are_announced_with_folders_and_pins() {
    let host = Host::new();
    let mut events = host.state.hooks_tx.subscribe();
    host.ok(
        "project.folder.create",
        json!({ "path": ["Empty"], "color": 7 }),
    );
    let sent = events.try_recv().unwrap();
    assert_eq!(sent.event, crate::wire::PROJECTS_CHANGED);
    assert_eq!(sent.data["hostId"], host.state.host_id);
    assert_eq!(
        sent.data["folders"],
        json!([{ "path": ["Empty"], "color": 7 }])
    );
    host.create(json!({ "name": "api", "group": ["Empty"], "pinned": true }));
    let sent = events.try_recv().unwrap();
    assert_eq!(sent.data["projects"][0]["pinned"], true);
    assert!(events.try_recv().is_err());
}

#[test]
fn browsing_lists_folders_only_and_can_create_one() {
    let host = Host::new();
    let root = host.work.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join("file.txt"), "x").unwrap();
    let list = |path: &Path| host.call("project.browse", json!({ "path": path }));
    let page = list(root).unwrap();
    let rows: Vec<_> = page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap(), e["hidden"].as_bool().unwrap()))
        .collect();
    assert_eq!(rows, [(".git", true), ("src", false)]);
    assert_eq!(page["truncated"], false);
    assert!(!page["roots"].as_array().unwrap().is_empty());
    assert!(!page["path"].as_str().unwrap().starts_with(r"\\?\"));

    let made = host.ok("project.mkdir", json!({ "path": root, "name": "新目录" }));
    assert!(Path::new(made["path"].as_str().unwrap()).is_dir());
    let up = list(Path::new(made["path"].as_str().unwrap())).unwrap();
    assert_eq!(up["parent"], page["path"]);
    let mkdir = |name: &str| host.code("project.mkdir", json!({ "path": root, "name": name }));
    assert_eq!(mkdir("src"), ErrorCode::AlreadyExists as i32);
    assert_eq!(mkdir("../out"), ErrorCode::Internal as i32);
    for missing in [root.join("none"), root.join("file.txt")] {
        assert_eq!(list(&missing).unwrap_err().code, ErrorCode::NotFound as i32);
    }
    let cancelled = host.state.caller(None, false);
    cancelled.cancel.store(true, Ordering::Release);
    let err = browse::list(&cancelled, &json!({ "path": root })).unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled as i32);
}

/// 桌面版的改动由宿主执行，清单只跟着更新；主控端只能碰已共享的部分。
#[test]
fn a_desktop_host_applies_changes_and_the_shared_copy_follows() {
    let host = Host::new();
    host.state.desktop.store(true, Ordering::Release);
    host.state.host.set_supported();
    let (state, dir) = (
        Arc::downgrade(&host.state),
        host.work.path().display().to_string(),
    );
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    host.state.host.attach_with(move |ask| {
        let op = ask["op"].as_str().unwrap().to_owned();
        let row = json!({ "id": 7, "name": "api", "group": ["Work"], "tool": "claude" });
        let folder = json!({ "id": 3, "path": ["Work"], "color": 255 });
        let result = match op.as_str() {
            "check" => json!({}),
            "project.get" => json!({ "project": { "name": "api", "revision": "r1" } }),
            "project.folder.create" => {
                json!({ "folderId": 3, "tree": { "projects": [], "folders": [folder] } })
            }
            "project.create" | "project.update" => json!({
                "projectId": 7, "path": dir,
                "tree": { "projects": [row], "pinned": [7], "folders": [folder] },
            }),
            _ => json!({ "tree": { "projects": [], "folders": [folder] } }),
        };
        log.lock().unwrap().push(ask.clone());
        let id = &ask["requestId"];
        let state = state.upgrade().unwrap();
        state
            .host
            .complete(json!({ "requestId": id, "result": result }));
        true
    });
    host.ok("project.folder.create", json!({ "path": ["Work"] }));
    assert_eq!(host.folders(), ["Work"]);
    let made = host.create(json!({ "name": "api", "group": ["Work"] }));
    assert_eq!(made["revision"], "r1");
    let tree = host.ok("workspace.list_projects", json!({}));
    assert_eq!(tree["projects"][0]["remoteProjectId"], made["id"]);
    assert_eq!(tree["projects"][0]["pinned"], true);
    assert_eq!(tree["folders"][0]["color"], 255);

    // 没有共享的项目和目录在到达宿主之前就被挡下。
    let sent = seen.lock().unwrap().len();
    let code = host.code("project.remove", json!({ "remoteProjectId": "7" }));
    assert_eq!(code, ErrorCode::NotFound as i32);
    let code = host.code("project.folder.remove", json!({ "path": ["Private"] }));
    assert_eq!(code, ErrorCode::NotFound as i32);
    let patch = json!({ "group": ["Private"] });
    let edit = json!({ "remoteProjectId": made["id"], "revision": "r1", "patch": patch });
    assert_eq!(
        host.code("project.update", edit),
        ErrorCode::NotFound as i32
    );
    let edit = json!({ "path": ["Work"], "patch": { "parent": ["Private"] } });
    let code = host.code("project.folder.update", edit);
    assert_eq!(code, ErrorCode::NotFound as i32);
    let rest = seen.lock().unwrap()[sent..].to_vec();
    assert!(rest.iter().all(|ask| ask["op"] == "check"));

    host.ok("project.remove", json!({ "remoteProjectId": made["id"] }));
    assert_eq!(seen.lock().unwrap().last().unwrap()["projectId"], 7);
    assert!(!host.saved().contains("\"api\""));
}

#[test]
fn a_desktop_host_without_permission_says_so() {
    let host = Host::new();
    host.state.desktop.store(true, Ordering::Release);
    host.state.host.set_supported();
    let state = Arc::downgrade(&host.state);
    host.state.host.attach_with(move |ask| {
        let error = RpcError::new(ErrorCode::Unauthorized, "no");
        let reply = json!({ "requestId": ask["requestId"], "error": error });
        state.upgrade().unwrap().host.complete(reply);
        true
    });
    let options = host.ok("project.options", json!({}))["options"].clone();
    assert_eq!(options["reason"], "not_authorized");
    for method in &METHODS[1..] {
        let code = host.code(method, json!({ "path": ["a"] }));
        assert_eq!(code, ErrorCode::Internal as i32, "{method}");
    }
}
