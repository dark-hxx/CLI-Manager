//! `git.*`：在共享项目里用本机的 git 查看与改动仓库。
//!
//! 主控端只能指定文件、分支和提交编号，子命令与参数全部由这里拼出。查询结果是 git 的原始
//! 输出，由主控端用与本机相同的代码解析；多段输出依次放进正文，长度见 `parts`。
mod branch;
mod process;
#[cfg(test)]
mod tests;
mod write;

use super::{Access, Caller, Reply};
use crate::agent::AgentState;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use process::{Output, Repo};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path},
    sync::{Arc, atomic::AtomicBool},
    time::{SystemTime, UNIX_EPOCH},
};

const COMMIT_LIMIT: usize = 200;

/// git 本身的失败。它们各有对应的界面说明，随结果返回；权限、断线等仍用 `RpcError`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    MissingGit,
    NoRepository,
    InvalidPath,
    Filters,
    Changed,
    IndexUpdate,
    CommitScope,
    CommitState,
    Identity,
    CommitFailed,
    BranchScope,
    BranchName,
    BranchExists,
    SwitchFailed,
    Discard,
    Timeout,
    Failed,
    Cancelled,
}

impl Fault {
    fn code(self) -> &'static str {
        match self {
            Self::MissingGit => "missing_git",
            Self::NoRepository => "no_repository",
            Self::InvalidPath => "invalid_path",
            Self::Filters => "filters",
            Self::Changed => "changed",
            Self::IndexUpdate => "index_update",
            Self::CommitScope => "commit_scope",
            Self::CommitState => "commit_state",
            Self::Identity => "identity",
            Self::CommitFailed => "commit_failed",
            Self::BranchScope => "branch_scope",
            Self::BranchName => "branch_name",
            Self::BranchExists => "branch_exists",
            Self::SwitchFailed => "switch_failed",
            Self::Discard => "discard",
            Self::Timeout => "timeout",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Deserialize)]
struct DiffArgs {
    file: String,
    staged: bool,
}

#[derive(Deserialize)]
struct LogArgs {
    branch: Option<String>,
}

#[derive(Deserialize)]
struct CommitFilesArgs {
    hash: String,
}

pub(super) fn access(method: &str) -> Option<Access> {
    match method {
        "git.status" | "git.diff" | "git.log" | "git.commit_files" => Some(Access::View),
        "git.stage" | "git.unstage" | "git.discard" | "git.commit" | "git.switch"
        | "git.create_branch" => Some(Access::Control),
        _ => None,
    }
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    method: &str,
    params: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    let root = state.project_root(&params)?;
    let open = || Repo::open(&root, &caller.cancel);
    let outcome = match method {
        "git.status" => open().and_then(|repo| status(&repo)),
        "git.diff" => {
            let ask = args(params)?;
            open().and_then(|repo| diff(&repo, &ask))
        }
        "git.log" => {
            let ask = args(params)?;
            open().and_then(|repo| log(&repo, &ask))
        }
        "git.commit_files" => {
            let ask = args(params)?;
            open().and_then(|repo| commit_files(&repo, &ask))
        }
        "git.stage" | "git.unstage" | "git.discard" => {
            let ask = args(params)?;
            let action = match method {
                "git.stage" => write::Action::Stage,
                "git.unstage" => write::Action::Unstage,
                _ => write::Action::Discard,
            };
            open().and_then(|repo| write::file(&repo, &ask, action))
        }
        "git.switch" => {
            let ask = args(params)?;
            open().and_then(|repo| branch::switch(&repo, &ask))
        }
        "git.create_branch" => {
            let ask = args(params)?;
            open().and_then(|repo| branch::create(&repo, &ask))
        }
        "git.commit" => {
            let ask = args(params)?;
            open().and_then(|repo| write::commit(&repo, &ask))
        }
        _ => unreachable!("{method} has no access rule"),
    };
    match outcome {
        Ok(reply) => Ok(reply),
        Err(Fault::Cancelled) => Err(RpcError::new(ErrorCode::Cancelled, "cancelled")),
        Err(fault) => Ok(json!({ "fault": fault.code() }).into()),
    }
}

fn args<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params)
        .map_err(|err| RpcError::new(ErrorCode::Internal, format!("invalid parameters: {err}")))
}

/// 把几段输出合成一次回复。
fn parts(extra: Value, outputs: Vec<Output>) -> Reply {
    let mut result = extra;
    let mut body = Vec::new();
    result["parts"] = outputs
        .into_iter()
        .map(|out| {
            body.extend_from_slice(&out.bytes);
            json!({ "len": out.bytes.len(), "clipped": out.clipped, "code": out.code })
        })
        .collect();
    Reply { result, body }
}

fn status(repo: &Repo) -> Result<Reply, Fault> {
    let checked_at = nanos(SystemTime::now()).to_string();
    let status = read_status(repo, ".")?;
    if !status.clipped && status.code != Some(0) {
        return Err(Fault::Failed);
    }
    // 行数统计失败不影响文件列表，主控端会显示为「无法统计」。
    let counts = |staged: bool| {
        let mut args = vec!["diff", "--relative", "--numstat", "-z", "--no-renames"];
        args.extend(["--no-ext-diff", "--no-textconv", "--ignore-submodules=all"]);
        args.extend(staged.then_some("--cached"));
        args.extend(["--", "."]);
        match repo.run(args) {
            Err(Fault::Cancelled) => Err(Fault::Cancelled),
            Err(_) => Ok(Output {
                bytes: Vec::new(),
                clipped: false,
                code: None,
            }),
            out => out,
        }
    };
    let staged = counts(true)?;
    let working = counts(false)?;
    Ok(parts(
        json!({ "prefix": repo.prefix, "checkedAt": checked_at }),
        vec![status, staged, working],
    ))
}

fn read_status(repo: &Repo, file: &str) -> Result<Output, Fault> {
    repo.run([
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--no-ahead-behind",
        "--no-renames",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--",
        file,
    ])
}

fn diff(repo: &Repo, ask: &DiffArgs) -> Result<Reply, Fault> {
    check_file(repo, &ask.file)?;
    let mut args = vec!["diff", "--relative", "--no-ext-diff", "--no-textconv"];
    args.extend(["--no-color", "--no-renames", "--ignore-submodules=all"]);
    args.push("--unified=3");
    args.extend(ask.staged.then_some("--cached"));
    args.extend(["--", &ask.file]);
    let out = repo.run(args)?;
    if !out.clipped && out.code != Some(0) {
        return Err(Fault::Failed);
    }
    Ok(parts(json!({}), vec![out]))
}

fn log(repo: &Repo, ask: &LogArgs) -> Result<Reply, Fault> {
    let branch = ask.branch.as_deref();
    let refs = repo.run([
        "for-each-ref",
        "--sort=refname",
        "--format=%(objectname)%00%(*objectname)%00%(refname)",
        "refs/heads/",
        "refs/remotes/",
        "refs/tags/",
    ])?;
    if !refs.clipped && refs.code != Some(0) {
        return Err(Fault::Failed);
    }
    let known = |name: &str| {
        refs.bytes
            .split_inclusive(|&b| b == b'\n')
            .filter_map(|line| line.strip_suffix(b"\n"))
            .filter_map(|line| line.splitn(3, |&b| b == 0).nth(2))
            .any(|item| item == name.as_bytes())
    };
    // 只接受列出的分支名，不把任意版本表达式交给 git。
    if branch.is_some_and(|name| !known(name)) {
        return Err(Fault::InvalidPath);
    }
    let mut trees = repo.run(["worktree", "list", "--porcelain", "-z"])?;
    trees.bytes = hide_outside_worktrees(repo, &trees.bytes);

    let revision = format!("{}^{{commit}}", branch.unwrap_or("HEAD"));
    let tip = repo.run([
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &revision,
    ])?;
    if branch.is_none() && tip.code == Some(1) && !tip.clipped {
        let head = repo.run(["symbolic-ref", "--quiet", "HEAD"])?;
        // 还没有提交的分支：记录为空，不是错误。
        if head.done() && !known(head.line().ok_or(Fault::Failed)?) {
            return Ok(parts(json!({}), vec![refs, trees]));
        }
    }
    let hash = tip
        .line()
        .filter(|hash| tip.done() && valid_hash(hash))
        .ok_or(Fault::Failed)?;
    let log = repo.run([
        "log",
        &format!("--max-count={}", COMMIT_LIMIT + 1),
        "--no-show-signature",
        "--no-textconv",
        "--no-ext-diff",
        "--no-color",
        "--no-notes",
        "--no-decorate",
        "--encoding=UTF-8",
        "-z",
        "--format=tformat:%H%x00%P%x00%an%x00%ad%x00%s",
        "--date=format-local:%Y/%m/%d %H:%M:%S",
        hash,
        "--",
        ".",
    ])?;
    Ok(parts(json!({}), vec![refs, trees, log]))
}

/// 工作树可能在共享项目以外，只留目录名；包含项目或在项目之内的路径对方本来就知道。
fn hide_outside_worktrees(repo: &Repo, bytes: &[u8]) -> Vec<u8> {
    let mut shown = Vec::new();
    for field in bytes.split_inclusive(|&b| b == 0) {
        let Some(path) = field
            .strip_suffix(b"\0")
            .and_then(|f| f.strip_prefix(b"worktree "))
        else {
            continue;
        };
        let path = String::from_utf8_lossy(path);
        let known = fs::canonicalize(&*path).is_ok_and(|full| {
            repo.canonical.starts_with(&full) || full.starts_with(&repo.canonical)
        });
        let name = if known {
            &*path
        } else {
            path.trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default()
        };
        shown.extend_from_slice(format!("worktree {name}\0").as_bytes());
    }
    shown
}

/// 实时统计里显示的分支名；分离状态显示提交短号，不是仓库时没有。
pub(super) fn current_branch(root: &Path, cancel: &AtomicBool) -> Option<String> {
    let repo = Repo::locate(root, cancel).ok()?;
    let line = |args: &[&str]| {
        let output = repo.run(args).ok()?;
        let text = output.line().filter(|_| output.done())?;
        let shown = !text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control);
        shown.then(|| text.to_owned())
    };
    line(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .or_else(|| Some(format!("HEAD@{}", line(&["rev-parse", "--short", "HEAD"])?)))
}

fn commit_files(repo: &Repo, ask: &CommitFilesArgs) -> Result<Reply, Fault> {
    if !valid_hash(&ask.hash) {
        return Err(Fault::InvalidPath);
    }
    let read = |format: &str| {
        repo.run([
            "diff-tree",
            "--root",
            "--diff-merges=first-parent",
            "--no-commit-id",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            format,
            "-r",
            "-z",
            "--relative",
            &ask.hash,
            "--",
            ".",
        ])
    };
    Ok(parts(
        json!({}),
        vec![read("--name-status")?, read("--numstat")?],
    ))
}

fn nanos(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos())
}

fn valid_hash(hash: &str) -> bool {
    matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 项目内的相对路径，且沿途没有链接。文件不存在是允许的（已删除的文件也能看差异）。
/// 文件存在时返回它的元数据。
fn check_file(repo: &Repo, file: &str) -> Result<Option<fs::Metadata>, Fault> {
    let path = Path::new(file);
    let valid = !file.is_empty()
        && !(cfg!(windows) && file.contains('\\'))
        && path.components().all(|part| {
            matches!(part, Component::Normal(name)
                if !name.eq_ignore_ascii_case(".git") && !name.to_string_lossy().contains(':'))
        });
    if !valid {
        return Err(Fault::InvalidPath);
    }
    let mut full = repo.dir.clone();
    let mut found = None;
    for part in path.components() {
        full.push(part);
        match fs::symlink_metadata(&full) {
            Ok(meta) if is_link(&meta) => return Err(Fault::InvalidPath),
            Ok(meta) => found = Some(meta),
            // 上级目录变成了文件时，Unix 报 NotADirectory。
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(_) => return Err(Fault::InvalidPath),
        }
    }
    Ok(found)
}

/// Windows 的目录联接不算符号链接，但同样会通向项目外。
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
