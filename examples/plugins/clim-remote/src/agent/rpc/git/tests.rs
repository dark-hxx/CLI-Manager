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

impl Fixture {
    fn identity(&self) {
        self.git(&["config", "user.name", "Tester"]);
        self.git(&["config", "user.email", "fixture@example.invalid"]);
        self.git(&["config", "core.autocrlf", "false"]);
    }

    /// 按当前状态组出对某个文件的操作，相当于主控端刚刷新过面板。
    fn edit(&self, file: &str) -> Value {
        let (result, parts) = self.view("git.status", json!({}));
        let field = |name: &str| {
            let line = parts[0].split('\0').find_map(|r| r.strip_prefix(name));
            line.unwrap().to_owned()
        };
        let full = format!("{}{file}", result["prefix"].as_str().unwrap());
        let record: String = parts[0]
            .split_inclusive('\0')
            .filter(|r| !r.starts_with('#') && r.trim_end_matches('\0').ends_with(&full))
            .collect();
        json!({
            "file": file,
            "head": field("# branch.oid "),
            "branch": field("# branch.head "),
            "record": record,
            "checkedAt": result["checkedAt"],
        })
    }

    fn plan(&self, message: &str) -> Value {
        let mut plan = self.edit("");
        plan["files"] = plan["record"]
            .as_str()
            .unwrap()
            .split_terminator('\0')
            .filter(|r| r.starts_with("1 ") && !r.starts_with("1 ."))
            .map(|r| {
                let f: Vec<_> = r.splitn(9, ' ').collect();
                let entry = format!(":{} {} {} {} {}", f[3], f[4], f[6], f[7], &f[1][..1]);
                json!({ "path": f[8], "entry": entry })
            })
            .collect();
        plan["message"] = json!(message);
        plan
    }

    /// 切换或新建分支的参数，带上当前位置。
    fn at(&self, key: &str, value: &str) -> Value {
        let mut ask = self.edit("");
        ask[key] = json!(value);
        ask
    }

    fn head(&self) -> String {
        self.git(&["symbolic-ref", "--quiet", "HEAD"])
            .trim()
            .to_owned()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }

    fn cached(&self) -> String {
        self.git(&["diff", "--cached", "--name-status", "-z"])
    }
}

#[test]
fn staging_and_unstaging_touch_exactly_one_file() {
    for project in ["", "子 项目"] {
        let f = Fixture::new(project);
        f.identity();
        f.write("-样例[1].txt", "selected\n");
        f.write("-样例1.txt", "untouched\n");
        let prefix = match project {
            "" => String::new(),
            name => format!("{name}/"),
        };
        let name = "-样例[1].txt";
        assert_eq!(f.fault("git.stage", f.edit(name)), "none");
        assert_eq!(f.cached(), format!("A\0{prefix}{name}\0"));
        // 尚无提交时没有 HEAD 可恢复，走另一条命令。
        assert_eq!(f.fault("git.unstage", f.edit(name)), "none");
        assert_eq!(f.cached(), "");
        f.commit_all("seed");

        f.write(name, "edited\n");
        f.write("-样例1.txt", "edited too\n");
        assert_eq!(f.fault("git.stage", f.edit(name)), "none");
        assert_eq!(f.cached(), format!("M\0{prefix}{name}\0"));
        assert_eq!(f.fault("git.unstage", f.edit(name)), "none");
        assert_eq!(f.cached(), "");
        assert_eq!(fs::read_to_string(f.root.join(name)).unwrap(), "edited\n");

        fs::remove_file(f.root.join(name)).unwrap();
        assert_eq!(f.fault("git.stage", f.edit(name)), "none");
        assert_eq!(f.cached(), format!("D\0{prefix}{name}\0"));
    }
}

#[test]
fn anything_that_changed_since_the_last_look_is_refused() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    f.write("a.txt", "two\n");
    let old = f.edit("a.txt");
    std::thread::sleep(std::time::Duration::from_millis(30));
    f.write("a.txt", "three\n");
    assert_eq!(f.fault("git.stage", old), "changed");

    let mut moved = f.edit("a.txt");
    moved["branch"] = json!("other");
    assert_eq!(f.fault("git.stage", moved), "changed");
    let mut forged = f.edit("a.txt");
    forged["checkedAt"] = json!("soon");
    assert_eq!(f.fault("git.stage", forged), "changed");
    // 本来就没有暂存的内容。
    assert_eq!(f.fault("git.unstage", f.edit("a.txt")), "changed");

    // 文件变成目录后，不能把目录里的东西一起暂存。
    let edit = f.edit("a.txt");
    fs::remove_file(f.root.join("a.txt")).unwrap();
    f.write("a.txt/inner", "x\n");
    assert_eq!(f.fault("git.stage", edit), "invalid_path");
    fs::remove_dir_all(f.root.join("a.txt")).unwrap();

    // 暂存后又从磁盘删除的新文件只剩暂存区这一份。
    f.write("only.txt", "precious\n");
    f.git(&["add", "only.txt"]);
    fs::remove_file(f.root.join("only.txt")).unwrap();
    assert_eq!(f.fault("git.unstage", f.edit("only.txt")), "changed");
    assert!(f.cached().contains("only.txt"));

    f.write("b.txt", "b\n");
    let edit = f.edit("b.txt");
    fs::write(f.root.join(".git/index.lock"), "").unwrap();
    assert_eq!(f.fault("git.stage", edit), "index_update");
}

#[test]
fn a_commit_contains_exactly_what_was_reviewed() {
    let f = Fixture::new("");
    f.write("a.txt", "one\n");
    f.git(&["add", "a.txt"]);
    let plan = f.plan("初次提交");
    assert_eq!(f.fault("git.commit", plan.clone()), "identity");
    f.identity();
    f.write("later.txt", "not staged\n");
    let reply = f.call_as(false, "git.commit", plan.clone()).unwrap();
    let hash = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(reply.result["hash"], hash);
    let shown = f.git(&["show", "--format=%s", "--name-only", "HEAD"]);
    assert_eq!(shown, "初次提交\n\na.txt\n");
    assert_eq!(f.fault("git.commit", plan), "changed");

    f.write("a.txt", "two\n");
    f.git(&["add", "a.txt"]);
    let plan = f.plan("second");
    f.git(&["add", "later.txt"]);
    assert_eq!(f.fault("git.commit", plan), "changed");
    assert_eq!(
        f.fault("git.commit", f.plan("line\nbreak")),
        "commit_failed"
    );
    assert_eq!(f.fault("git.commit", f.plan("  ")), "commit_failed");
    f.git(&["config", "commit.gpgsign", "true"]);
    assert_eq!(f.fault("git.commit", f.plan("signed")), "commit_state");
    f.git(&["config", "--unset", "commit.gpgsign"]);
    fs::write(f.root.join(".git/MERGE_HEAD"), "").unwrap();
    assert_eq!(f.fault("git.commit", f.plan("merging")), "commit_state");
    fs::remove_file(f.root.join(".git/MERGE_HEAD")).unwrap();
    assert_eq!(f.git(&["rev-parse", "HEAD"]).trim(), hash);
    assert_eq!(f.fault("git.commit", f.plan("second")), "none");
    assert_eq!(f.git(&["rev-parse", "HEAD~1"]).trim(), hash);
    f.git(&["checkout", "-q", "--detach"]);
    f.write("a.txt", "three\n");
    f.git(&["add", "a.txt"]);
    assert_eq!(f.fault("git.commit", f.plan("detached")), "commit_state");

    // 项目只是仓库的一部分时，看不全要提交什么。
    let f = Fixture::new("sub");
    f.identity();
    f.write("a.txt", "one\n");
    f.git(&["add", "a.txt"]);
    assert_eq!(f.fault("git.commit", f.plan("partial")), "commit_scope");
}

#[test]
fn view_only_devices_cannot_change_the_repository() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "one\n");
    f.git(&["add", "a.txt"]);
    let edit = f.edit("a.txt");
    for (method, params) in [
        ("git.stage", edit.clone()),
        ("git.unstage", edit.clone()),
        ("git.discard", edit),
        ("git.commit", f.plan("nope")),
        ("git.switch", f.at("target", "refs/heads/main")),
        ("git.create_branch", f.at("name", "nope")),
    ] {
        let err = f.call_as(true, method, params).unwrap_err();
        assert_eq!(err.code, ErrorCode::ReadOnly as i32, "{method}");
    }
    assert_eq!(f.cached(), "A\0a.txt\0");
}

#[test]
fn discarding_restores_the_staged_version_of_one_file_only() {
    for project in ["", "子 项目"] {
        let f = Fixture::new(project);
        f.identity();
        for name in ["-样例[1].txt", "-样例1.txt"] {
            f.write(name, "one\n");
        }
        f.commit_all("seed");
        f.write("-样例[1].txt", "staged\n");
        f.git(&["add", "-A"]);
        for name in ["-样例[1].txt", "-样例1.txt"] {
            f.write(name, "working\n");
        }
        assert_eq!(f.fault("git.discard", f.edit("-样例[1].txt")), "none");
        assert_eq!(f.read("-样例[1].txt"), "staged\n");
        assert_eq!(f.read("-样例1.txt"), "working\n");
        assert!(f.cached().contains("-样例[1].txt"));
        // 只剩已暂存的改动，没有可放弃的内容。
        let edit = f.edit("-样例[1].txt");
        assert_eq!(f.fault("git.discard", edit), "changed");

        fs::remove_file(f.root.join("-样例1.txt")).unwrap();
        assert_eq!(f.fault("git.discard", f.edit("-样例1.txt")), "none");
        assert_eq!(f.read("-样例1.txt"), "one\n");
    }
}

#[test]
fn discarding_never_destroys_what_the_user_has_not_seen() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    f.write("a.txt", "two\n");
    let old = f.edit("a.txt");
    std::thread::sleep(std::time::Duration::from_millis(30));
    f.write("a.txt", "newer\n");
    assert_eq!(f.fault("git.discard", old), "changed");
    // 未跟踪的文件没有别的副本。
    f.write("new.txt", "only copy\n");
    assert_eq!(f.fault("git.discard", f.edit("new.txt")), "changed");
    // 只登记了路径的新文件，暂存区里是空内容。
    f.git(&["add", "--intent-to-add", "new.txt"]);
    assert_eq!(f.fault("git.discard", f.edit("new.txt")), "invalid_path");
    assert_eq!(f.read("new.txt"), "only copy\n");

    let edit = f.edit("a.txt");
    fs::write(f.root.join(".git/index.lock"), "").unwrap();
    assert_eq!(f.fault("git.discard", edit), "discard");
    fs::remove_file(f.root.join(".git/index.lock")).unwrap();
    // 过滤器写在没有加载的全局配置里时，恢复出来的不是真正的内容。
    f.write(".git/info/attributes", "*.txt filter=lfs\n");
    assert_eq!(f.fault("git.discard", f.edit("a.txt")), "filters");
    assert_eq!(f.read("a.txt"), "newer\n");
}

#[test]
fn switching_keeps_every_uncommitted_change_or_refuses() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "main\n");
    f.write("b.txt", "same\n");
    f.write(".gitignore", "*.log\n");
    f.commit_all("seed");
    f.git(&["switch", "-qc", "功能/a"]);
    f.write("a.txt", "feature\n");
    f.write("fresh.txt", "from the branch\n");
    f.git(&["add", "-Af"]);
    f.write("run.log", "tracked here\n");
    f.git(&["add", "-f", "run.log"]);
    f.commit_all("feature");
    f.git(&["switch", "-q", "main"]);
    let hook = f.root.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho x >executed\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let go = |name: &str| f.fault("git.switch", f.at("target", name));
    // 不冲突的改动随着切换带过去。
    f.write("b.txt", "edited\n");
    assert_eq!(go("refs/heads/功能/a"), "none");
    assert_eq!(f.head(), "refs/heads/功能/a");
    assert_eq!(f.read("a.txt"), "feature\n");
    assert_eq!(f.read("b.txt"), "edited\n");
    assert!(!f.root.join("executed").exists());
    assert_eq!(go("refs/heads/main"), "none");

    for (name, text) in [
        ("a.txt", "mine\n"),
        ("fresh.txt", "untracked\n"),
        ("run.log", "ignored\n"),
    ] {
        f.write(name, text);
        assert_eq!(go("refs/heads/功能/a"), "switch_failed", "{name}");
        assert_eq!(f.read(name), text);
        assert_eq!(f.head(), "refs/heads/main");
        if name == "a.txt" {
            f.write(name, "main\n");
        } else {
            fs::remove_file(f.root.join(name)).unwrap();
        }
    }

    f.git(&["tag", "v1"]);
    for name in [
        "main",
        "refs/tags/v1",
        "refs/heads/none",
        "HEAD~1",
        "--force",
    ] {
        assert_eq!(go(name), "invalid_path", "{name}");
    }
    let mut stale = f.at("target", "refs/heads/功能/a");
    stale["head"] = json!("0".repeat(40));
    assert_eq!(f.fault("git.switch", stale), "changed");
    fs::write(f.root.join(".git/MERGE_HEAD"), "").unwrap();
    assert_eq!(go("refs/heads/功能/a"), "commit_state");
    fs::remove_file(f.root.join(".git/MERGE_HEAD")).unwrap();

    // 分离状态下的提交还没有分支指向，离开就找不回来了。
    f.git(&["checkout", "-q", "--detach"]);
    f.commit_all("only here");
    assert_eq!(go("refs/heads/main"), "commit_state");
    f.git(&["branch", "kept"]);
    assert_eq!(go("refs/heads/main"), "none");
}

#[test]
fn switching_refuses_filtered_branches_and_partial_projects() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    f.git(&["switch", "-qc", "lfs"]);
    f.write("素材/.gitattributes", "*.psd filter=lfs diff=lfs\n");
    f.commit_all("lfs");
    f.git(&["switch", "-q", "main"]);
    let ask = f.at("target", "refs/heads/lfs");
    assert_eq!(f.fault("git.switch", ask), "filters");

    let f = Fixture::new("sub");
    f.identity();
    f.write("a.txt", "one\n");
    f.commit_all("seed");
    f.git(&["branch", "other"]);
    let ask = f.at("target", "refs/heads/other");
    assert_eq!(f.fault("git.switch", ask), "branch_scope");
    assert_eq!(
        f.fault("git.create_branch", f.at("name", "new")),
        "branch_scope"
    );
    assert_eq!(f.head(), "refs/heads/main");
}

#[test]
fn new_branches_start_here_and_leave_files_alone() {
    let f = Fixture::new("");
    f.identity();
    f.write("a.txt", "one\n");
    let make = |name: &str| f.fault("git.create_branch", f.at("name", name));
    // 尚无提交时也能换名字，现有文件不动。
    assert_eq!(make("start"), "none");
    assert_eq!(f.head(), "refs/heads/start");
    assert_eq!(
        f.fault("git.switch", f.at("target", "refs/heads/start")),
        "invalid_path"
    );
    let hash = f.commit_all("seed");
    f.write("a.txt", "staged\n");
    f.git(&["add", "a.txt"]);
    f.write("a.txt", "working\n");
    assert_eq!(make("功能/新 分支"), "branch_name");
    assert_eq!(make("功能/新分支"), "none");
    assert_eq!(f.head(), "refs/heads/功能/新分支");
    assert_eq!(f.git(&["rev-parse", "HEAD"]).trim(), hash);
    assert_eq!(f.read("a.txt"), "working\n");
    assert_eq!(f.git(&["show", ":a.txt"]), "staged\n");

    for name in [
        "", "-f", "--force", "@{-1}", "a..b", "a\nb", "x.lock", "HEAD",
    ] {
        assert_eq!(make(name), "branch_name", "{name:?}");
    }
    assert_eq!(make("START"), "branch_exists");
    let mut stale = f.at("name", "late");
    stale["branch"] = json!("main");
    assert_eq!(f.fault("git.create_branch", stale), "changed");
}

#[test]
fn live_stats_show_the_branch_without_reading_files() {
    let f = Fixture::new("sub");
    let branch = || {
        let reply = f.call_as(true, "telemetry.git_branch", json!({})).unwrap();
        reply.result["branch"].as_str().map(str::to_owned)
    };
    assert_eq!(branch().as_deref(), Some("main"), "no commits yet");
    // 过滤器只影响读取文件的命令，分支名照常显示。
    f.git(&["config", "filter.x.clean", "false"]);
    f.git(&["switch", "-qc", "功能/远程"]);
    assert_eq!(branch().as_deref(), Some("功能/远程"));
    f.write("a.txt", "one\n");
    f.git(&["config", "--unset", "filter.x.clean"]);
    let hash = f.commit_all("seed");
    f.git(&["checkout", "-q", "--detach"]);
    let shown = branch().unwrap();
    assert!(hash.starts_with(shown.strip_prefix("HEAD@").unwrap()));

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plain");
    fs::create_dir_all(&root).unwrap();
    let plain = Fixture::share(dir, root);
    let reply = plain.call_as(true, "telemetry.git_branch", json!({}));
    assert_eq!(reply.unwrap().result["branch"], Value::Null);
}
