//! 用临时目录验证 `files.*`。
use super::*;
use crate::agent::rpc::dispatch;

struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    state: Arc<AgentState>,
    project: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("项目 目录");
        fs::create_dir_all(&root).unwrap();
        let state =
            AgentState::load(&dir.path().join("agent"), "127.0.0.1:0".parse().unwrap()).unwrap();
        let project = state
            .projects
            .lock()
            .unwrap()
            .add(&root, None, false)
            .unwrap()
            .id;
        Self {
            dir,
            root,
            state,
            project,
        }
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn call_as(
        &self,
        read_only: bool,
        method: &str,
        mut params: Value,
        body: &[u8],
    ) -> Result<Reply, RpcError> {
        params["remoteProjectId"] = json!(self.project);
        let caller = self.state.caller(None, read_only);
        dispatch(&self.state, &caller, method, params, body.to_vec())
    }

    /// 查询一律以「仅观看」设备的身份执行。
    fn view(&self, method: &str, params: Value) -> Reply {
        self.call_as(true, method, params, &[]).unwrap()
    }

    fn change(&self, method: &str, params: Value, body: &[u8]) -> Value {
        self.call_as(false, method, params, body).unwrap().result
    }

    fn names(&self, path: &str) -> Vec<String> {
        self.view("files.list", json!({ "path": path })).result["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                let slash = if e["folder"] == true { "/" } else { "" };
                format!("{}{slash}", e["name"].as_str().unwrap())
            })
            .collect()
    }

    fn fault(&self, method: &str, params: Value) -> String {
        let result = self.change(method, params, b"x");
        result["fault"].as_str().unwrap_or("none").to_owned()
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }
}

#[test]
fn folders_come_first_and_repository_data_stays_hidden() {
    let f = Fixture::new();
    f.write("b.txt", "");
    f.write("说明 (1).md", "");
    f.write("src/main.rs", "");
    f.write(".git/config", "secret");
    assert_eq!(f.names(""), ["src/", "b.txt", "说明 (1).md"]);
    assert_eq!(f.names("src"), ["main.rs"]);
    let index = f.view("files.index", json!({ "path": "" })).result;
    let paths: Vec<_> = index["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["src", "b.txt", "说明 (1).md", "src/main.rs"]);
    assert_eq!(index["limited"], false);
}

#[test]
fn paths_outside_the_project_are_refused_by_every_method() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    f.write(".git/config", "secret");
    fs::write(f.dir.path().join("outside.txt"), "outside").unwrap();
    for path in [
        "../outside.txt",
        "..",
        ".git/config",
        ".GIT/config",
        "GIT~1/config",
        "./a.txt",
        "a.txt:stream",
        "C:/Windows/win.ini",
        "/etc/passwd",
        "..\\outside.txt",
        "a.txt/",
    ] {
        for (method, params) in [
            ("files.list", json!({ "path": path })),
            ("files.read", json!({ "path": path })),
            ("files.write", json!({ "path": path, "revision": "" })),
            (
                "files.create",
                json!({ "path": path, "name": "n", "folder": false }),
            ),
            ("files.rename", json!({ "path": path, "name": "n" })),
            #[cfg(windows)]
            ("files.trash", json!({ "paths": [path] })),
        ] {
            assert_eq!(f.fault(method, params), "outside", "{method} {path}");
        }
        let stat = f.view("files.stat", json!({ "paths": [path] }));
        assert_eq!(stat.result["revisions"], json!([""]), "{path}");
    }
    assert_eq!(f.text(".git/config"), "secret");
}

/// 根目录本身不能改名或删除。
#[test]
fn the_project_folder_itself_cannot_be_changed() {
    let f = Fixture::new();
    let rename = json!({ "path": "", "name": "n" });
    assert_eq!(f.fault("files.rename", rename), "outside");
    #[cfg(windows)]
    assert_eq!(f.fault("files.trash", json!({ "paths": [""] })), "outside");
    assert!(f.root.is_dir());
}

#[test]
fn links_leading_out_of_the_project_are_neither_listed_nor_followed() {
    let f = Fixture::new();
    let outside = f.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    let link = f.root.join("link");
    #[cfg(windows)]
    {
        // 目录联接不需要管理员权限。
        let done = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(done.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert!(f.names("").is_empty());
    let read = json!({ "path": "link/secret.txt" });
    assert_eq!(f.fault("files.read", read), "outside");
    let create = json!({ "path": "link", "name": "n", "folder": false });
    assert_eq!(f.fault("files.create", create), "outside");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
}

#[test]
fn saving_needs_the_version_that_was_read() {
    let f = Fixture::new();
    f.write("中文.txt", b"\xb2\xe2\xca\xd4\r\n");
    let read = f.view("files.read", json!({ "path": "中文.txt" }));
    assert_eq!(read.body, b"\xb2\xe2\xca\xd4\r\n");
    let first = read.result["revision"].clone();
    let save = |revision: &Value, body: &[u8]| {
        f.change(
            "files.write",
            json!({ "path": "中文.txt", "revision": revision }),
            body,
        )
    };
    let second = save(&first, b"two")["revision"].clone();
    assert_eq!(f.text("中文.txt"), "two");
    let stat = f.view("files.stat", json!({ "paths": ["中文.txt", "没有.txt"] }));
    assert_eq!(stat.result["revisions"], json!([second, null]));
    // 对方在这之后改过。
    f.write("中文.txt", "theirs");
    assert_eq!(save(&second, b"three")["fault"], "changed");
    assert_eq!(f.text("中文.txt"), "theirs");
    assert_eq!(f.names(""), ["中文.txt"], "临时文件没有清掉");
}

#[test]
fn hard_linked_and_read_only_files_are_not_replaced() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    fs::hard_link(f.root.join("a.txt"), f.root.join("b.txt")).unwrap();
    let save = |path: &str| {
        let revision = f.view("files.read", json!({ "path": path })).result["revision"].clone();
        f.fault("files.write", json!({ "path": path, "revision": revision }))
    };
    assert_eq!(save("a.txt"), "outside");
    f.write("c.txt", "c");
    let path = f.root.join("c.txt");
    let mut locked = fs::metadata(&path).unwrap().permissions();
    let open = locked.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked).unwrap();
    assert_eq!(save("c.txt"), "write_failed");
    fs::set_permissions(&path, open).unwrap();
}

#[test]
fn oversized_files_and_folders_cannot_be_read_as_files() {
    let f = Fixture::new();
    f.write("src/a.txt", "12345");
    let read = |path: &str, limit: u64| {
        let ask = json!({ "path": path, "limit": limit });
        f.view("files.read", ask).result["fault"].clone()
    };
    assert_eq!(read("src/a.txt", 5), Value::Null);
    assert_eq!(read("src/a.txt", 4), "large");
    assert_eq!(read("src", 100), "unsupported");
    assert_eq!(read("none.txt", 100), "missing");
}

#[test]
fn new_and_renamed_items_never_replace_existing_ones() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    f.write("src/keep.txt", "keep");
    let create = |path: &str, name: &str, folder: bool| {
        let ask = json!({ "path": path, "name": name, "folder": folder });
        f.change("files.create", ask, &[])
    };
    assert_eq!(create("src", "新.txt", false)["path"], "src/新.txt");
    assert_eq!(create("", "docs", true)["path"], "docs");
    assert_eq!(create("", "a.txt", false)["fault"], "conflict");
    for name in [
        "", "..", "x/y", "x\\y", ".git", "NUL", "com1.txt", "a:b", "尾点.",
    ] {
        assert_eq!(create("", name, false)["fault"], "invalid_name", "{name}");
    }
    let rename = |path: &str, name: &str| {
        f.change("files.rename", json!({ "path": path, "name": name }), &[])
    };
    assert_eq!(rename("a.txt", "src")["fault"], "conflict");
    assert_eq!(rename("src/新.txt", "keep.txt")["fault"], "conflict");
    assert_eq!(rename("src", "lib")["path"], "lib");
    assert_eq!(f.text("lib/keep.txt"), "keep");
    assert_eq!(f.text("a.txt"), "a");
}

#[test]
fn view_only_devices_cannot_change_files() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    for (method, params) in [
        ("files.write", json!({ "path": "a.txt", "revision": "" })),
        (
            "files.create",
            json!({ "path": "", "name": "n", "folder": false }),
        ),
        ("files.rename", json!({ "path": "a.txt", "name": "n" })),
        ("files.trash", json!({ "paths": ["a.txt"] })),
    ] {
        let err = f.call_as(true, method, params, b"x").unwrap_err();
        assert_eq!(err.code, ErrorCode::ReadOnly as i32, "{method}");
    }
    assert_eq!(f.names(""), ["a.txt"]);
}

/// 真的放进回收站会留在测试机上，这里只验证拒绝的情形。
#[cfg(windows)]
#[test]
fn a_folder_with_a_nested_repository_is_not_deleted() {
    let f = Fixture::new();
    f.write("lib/.git/config", "x");
    let ask = json!({ "paths": ["lib"] });
    assert_eq!(f.fault("files.trash", ask), "outside");
    assert_eq!(f.fault("files.trash", json!({ "paths": [] })), "too_many");
    assert_eq!(f.text("lib/.git/config"), "x");
}
