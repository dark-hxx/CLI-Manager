//! 用真实的 git 和临时仓库验证 `git.*`。
use super::*;
use crate::agent::rpc::dispatch;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
};

/// 共享了 `root` 的被控端。
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: Arc<AgentState>,
    project: String,
}

impl Fixture {
    /// `project` 是共享项目相对仓库根的目录，空串表示仓库根。
    fn new(project: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("仓库 目录");
        fs::create_dir_all(repo.join(project)).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        Self::share(dir, repo.join(project))
    }

    fn share(dir: tempfile::TempDir, root: PathBuf) -> Self {
        let state =
            AgentState::load(&dir.path().join("agent"), "127.0.0.1:0".parse().unwrap()).unwrap();
        let project = share(&state, &root);
        Self {
            _dir: dir,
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

    fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    fn call_as(&self, read_only: bool, method: &str, params: Value) -> Result<Reply, RpcError> {
        let mut params = params;
        params["remoteProjectId"] = json!(self.project);
        params["path"] = json!("");
        let caller = self.state.caller(None, read_only);
        dispatch(&self.state, &caller, method, params, Vec::new())
    }

    /// 查询一律以「仅观看」设备的身份执行。
    fn view(&self, method: &str, params: Value) -> (Value, Vec<String>) {
        let reply = self.call_as(true, method, params).unwrap();
        assert_eq!(reply.result["fault"], Value::Null, "{method}");
        let mut rest = &reply.body[..];
        let parts = reply.result["parts"].as_array().unwrap().iter();
        let texts = parts
            .map(|part| {
                let (head, tail) = rest.split_at(part["len"].as_u64().unwrap() as usize);
                rest = tail;
                String::from_utf8_lossy(head).into_owned()
            })
            .collect();
        assert!(rest.is_empty());
        (reply.result, texts)
    }

    fn fault(&self, method: &str, params: Value) -> String {
        let reply = self.call_as(false, method, params).unwrap();
        assert!(reply.body.is_empty());
        reply.result["fault"].as_str().unwrap_or("none").to_owned()
    }

    fn status(&self) -> String {
        self.view("git.status", json!({})).1[0].clone()
    }

    fn diff(&self, file: &str, staged: bool) -> String {
        self.view("git.diff", json!({ "file": file, "staged": staged }))
            .1
            .remove(0)
    }
}

fn share(state: &AgentState, root: &Path) -> String {
    let mut projects = state.projects.lock().unwrap();
    projects.add(root, None, false).unwrap().id
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=FarDock test"])
        .args(["-c", "user.email=fixture@example.invalid"])
        .args(["-c", "core.autocrlf=false", "-c", "core.fsmonitor=false"])
        .args(["-c", "protocol.file.allow=always"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_new_repository_and_every_kind_of_change_are_reported() {
    let f = Fixture::new("");
    f.write("新 文件.txt", "第一行\n");
    let (result, parts) = f.view("git.status", json!({}));
    assert_eq!(result["prefix"], "");
    assert!(
        result["checkedAt"]
            .as_str()
            .unwrap()
            .parse::<u128>()
            .unwrap()
            > 0
    );
    assert!(parts[0].contains("# branch.oid (initial)\0# branch.head main\0"));
    assert!(parts[0].ends_with("? 新 文件.txt\0"));
    let (_, log) = f.view("git.log", json!({}));
    assert_eq!(log.len(), 2, "an unborn branch has no log section");

    f.write("旧名.txt", "same content\nsecond\n");
    f.write("二进制.bin", [0, 1, 2, 0, 255]);
    let first = f.commit_all("初次提交");
    fs::rename(f.root.join("旧名.txt"), f.root.join("新名.txt")).unwrap();
    f.write("二进制.bin", [0, 9, 9, 0]);
    f.write("新 文件.txt", "第一行\n第二行\n");
    f.git(&["add", "二进制.bin"]);
    let (_, parts) = f.view("git.status", json!({}));
    assert!(parts[0].contains(&format!("# branch.oid {first}\0")));
    // 不识别重命名：显示为一删一增，与本机面板相同。
    assert!(parts[0].contains(" 旧名.txt\0") && parts[0].contains("? 新名.txt\0"));
    assert_eq!(parts[1], "-\t-\t二进制.bin\0");
    assert!(parts[2].contains("1\t0\t新 文件.txt\0"));
    assert!(f.diff("二进制.bin", true).contains("Binary files "));
    assert!(f.diff("旧名.txt", false).contains("-same content"));

    let (_, log) = f.view("git.log", json!({ "branch": "refs/heads/main" }));
    assert!(log[2].contains("初次提交"));
    let (_, files) = f.view("git.commit_files", json!({ "hash": first }));
    assert!(files[0].contains("A\0新 文件.txt\0"));
    assert!(files[1].contains("1\t0\t新 文件.txt\0"));

    f.git(&["checkout", "-q", "--detach"]);
    assert!(f.status().contains("# branch.head (detached)\0"));
    assert!(f.view("git.log", json!({})).1[2].contains(&first));
}

#[test]
fn conflicts_and_large_differences_stay_readable() {
    let f = Fixture::new("");
    f.write("a.txt", "base\n");
    f.commit_all("base");
    f.git(&["checkout", "-qb", "other"]);
    f.write("a.txt", "theirs\n");
    f.commit_all("theirs");
    f.git(&["checkout", "-q", "main"]);
    f.write("a.txt", "ours\n");
    f.write("big.txt", "x\n");
    f.commit_all("ours");
    let merge = Command::new("git")
        .arg("-C")
        .arg(&f.root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["merge", "-q", "other"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    assert!(f.status().contains("u UU "));

    let line = "0123456789abcdef".repeat(8) + "\n";
    f.write("big.txt", line.repeat(8000));
    let (result, parts) = f.view("git.diff", json!({ "file": "big.txt", "staged": false }));
    assert_eq!(result["parts"][0]["clipped"], true);
    assert_eq!(parts[0].len(), process::OUTPUT_LIMIT);
}

#[test]
fn unusual_file_names_are_taken_literally() {
    let f = Fixture::new("");
    let mut names = vec!["-n", "--output=x", "[ab]", "中 文/带 空格", ":(top)a"];
    if cfg!(windows) {
        names.pop();
    } else {
        names[4] = "换\n行";
    }
    for name in &names {
        f.write(name, "old\n");
    }
    f.write("a", "old\n");
    f.commit_all("seed");
    for name in &names {
        f.write(name, "new\n");
    }
    f.write("a", "secret\n");
    for name in names {
        let text = f.diff(name, false);
        assert_eq!(text.matches("@@ ").count(), 1, "{name}");
        assert!(text.contains("+new") && !text.contains("secret"), "{name}");
    }
    assert!(!f.root.join("x").exists());
}

/// 「仅观看」设备触发的查询不能执行仓库自己配置的任何程序。
#[test]
fn queries_never_run_programs_configured_in_the_repository() {
    let f = Fixture::new("");
    f.write("a.txt", "one\n");
    f.write(".gitattributes", "*.txt diff=evil\n");
    let hash = f.commit_all("seed");
    f.write("a.txt", "two\n");
    let mark = f._dir.path().join("executed");
    let shown = mark.to_str().unwrap().replace('\\', "/");
    let run = format!("sh -c 'echo x >>\"{shown}\"; cat' --");
    for key in [
        "diff.external",
        "diff.evil.command",
        "diff.evil.textconv",
        "core.fsmonitor",
        "core.pager",
        "pager.log",
        "pager.status",
        "pager.diff",
        "core.sshCommand",
        "core.askPass",
        "credential.helper",
        "gpg.program",
        "core.editor",
    ] {
        f.git(&["config", key, &run]);
    }
    f.git(&["config", "alias.status", &format!("!{run}")]);
    f.git(&["config", "log.showSignature", "true"]);
    let hooks = f.root.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    for hook in ["post-index-change", "reference-transaction", "pre-commit"] {
        let script = format!("#!/bin/sh\necho x >>\"{shown}\"\n");
        fs::write(hooks.join(hook), script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(hooks.join(hook), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    // 先确认这些配置真的会执行，否则下面的断言没有意义。
    let _ = Command::new("git")
        .arg("-C")
        .arg(&f.root)
        .args(["diff", "--", "a.txt"])
        .output()
        .unwrap();
    assert!(mark.exists(), "the malicious configuration is inert");
    fs::remove_file(&mark).unwrap();

    assert!(f.status().contains(" a.txt\0"));
    assert!(f.diff("a.txt", false).contains("+two"));
    f.view("git.log", json!({}));
    f.view("git.commit_files", json!({ "hash": hash }));
    assert!(!mark.exists());

    // 过滤器在读取状态时就会执行且无法关闭，整个仓库都不处理。
    f.git(&["config", "filter.evil.clean", &run]);
    assert_eq!(f.fault("git.status", json!({})), "filters");
    assert_eq!(
        f.fault("git.diff", json!({ "file": "a.txt", "staged": false })),
        "filters"
    );
    assert!(!mark.exists());
}

#[test]
fn only_structured_queries_are_accepted() {
    let f = Fixture::new("");
    f.write("a.txt", "one\n");
    let hash = f.commit_all("seed");
    for file in [
        "",
        "/etc/passwd",
        "../x",
        "a/../../x",
        ".git/config",
        "C:/x",
    ] {
        assert_eq!(
            f.fault("git.diff", json!({ "file": file, "staged": false })),
            "invalid_path",
            "{file}"
        );
    }
    for branch in ["--output=x", "HEAD", "main", "refs/heads/main~1", &hash] {
        assert_eq!(
            f.fault("git.log", json!({ "branch": branch })),
            "invalid_path",
            "{branch}"
        );
    }
    for hash in ["HEAD", "--stdin", &hash[..12]] {
        assert_eq!(
            f.fault("git.commit_files", json!({ "hash": hash })),
            "invalid_path"
        );
    }
    let err = f
        .call_as(true, "git.run", json!({ "args": ["status"] }))
        .unwrap_err();
    assert!(err.code == ErrorCode::Unsupported as i32);
}

#[test]
fn a_project_inside_a_larger_repository_only_shows_itself() {
    let f = Fixture::new("子 项目");
    let top = f.root.parent().unwrap().to_owned();
    f.write("mine.txt", "mine\n");
    fs::write(top.join("secret.txt"), "secret\n").unwrap();
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-qm", "both"]);
    fs::write(top.join("secret.txt"), "changed\n").unwrap();
    git(&top, &["commit", "-qam", "outside only"]);
    let hash = git(&top, &["rev-parse", "HEAD~1"]).trim().to_owned();
    fs::write(top.join("secret.txt"), "again\n").unwrap();
    f.write("mine.txt", "edited\n");
    let (result, parts) = f.view("git.status", json!({}));
    assert_eq!(result["prefix"], "子 项目/");
    assert!(parts[0].contains(" 子 项目/mine.txt\0"));
    assert!(parts.iter().all(|text| !text.contains("secret")));
    let (_, log) = f.view("git.log", json!({}));
    assert!(log[2].contains("both") && !log[2].contains("outside only"));
    let (_, files) = f.view("git.commit_files", json!({ "hash": hash }));
    assert_eq!(files[0], "A\0mine.txt\0");
}

/// `core.worktree` 可以把工作树指到共享目录以外。
#[test]
fn a_work_tree_pointing_elsewhere_is_refused() {
    let f = Fixture::new("");
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    let outside = f._dir.path().join("private");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret\n").unwrap();
    f.git(&["config", "core.worktree", outside.to_str().unwrap()]);
    assert_eq!(f.fault("git.status", json!({})), "no_repository");
    assert_eq!(f.fault("git.log", json!({})), "no_repository");
}

#[test]
fn linked_worktrees_work_and_hide_where_the_others_live() {
    let mut f = Fixture::new("");
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    let linked = f._dir.path().join("私有位置").join("分支 目录");
    f.git(&["worktree", "add", "-qb", "topic", linked.to_str().unwrap()]);
    let (_, log) = f.view("git.log", json!({}));
    let shown: Vec<_> = log[1].split_terminator('\0').collect();
    assert_eq!(shown.len(), 2);
    assert!(shown[0].ends_with("/仓库 目录") && shown[0].contains(':') == cfg!(windows));
    assert_eq!(shown[1], "worktree 分支 目录");

    // `.git` 是文件的一侧同样可用。
    f.project = share(&f.state, &linked);
    assert!(f.status().contains("# branch.head topic\0"));
    let (_, log) = f.view("git.log", json!({}));
    assert!(log[1].starts_with("worktree 仓库 目录\0"));
}

#[test]
fn linked_paths_are_never_followed() {
    let f = Fixture::new("");
    f.write("dir/a.txt", "one\n");
    f.commit_all("seed");
    let outside = f._dir.path().join("private");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("a.txt"), "secret\n").unwrap();
    fs::remove_dir_all(f.root.join("dir")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, f.root.join("dir")).unwrap();
    #[cfg(windows)]
    {
        // 目录联接不需要管理员权限。
        let made = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(f.root.join("dir"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
    }
    assert_eq!(
        f.fault("git.diff", json!({ "file": "dir/a.txt", "staged": false })),
        "invalid_path"
    );
}

#[test]
fn a_folder_without_a_repository_is_explained_and_cancelling_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plain");
    fs::create_dir(&root).unwrap();
    // 临时目录万一在某个仓库里，用一个空的 `.git` 文件挡住向上查找。
    fs::write(root.join(".git"), "").unwrap();
    let f = Fixture::share(dir, root);
    assert_eq!(f.fault("git.status", json!({})), "no_repository");
    let caller = Caller {
        cancel: Arc::new(AtomicBool::new(true)),
        ..f.state.caller(None, true)
    };
    let params = json!({ "remoteProjectId": f.project });
    let err = dispatch(&f.state, &caller, "git.status", params, Vec::new()).unwrap_err();
    assert!(err.code == ErrorCode::Cancelled as i32);
}
