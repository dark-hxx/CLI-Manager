//! 切换与新建本地分支。只接受列出的分支名，且仓库所在位置须与主控端看到的一致。
use super::{Fault, process::Repo, valid_hash, write::idle};
use crate::agent::rpc::Reply;
use serde::Deserialize;
use serde_json::json;
use std::fs;

#[derive(Deserialize)]
pub(super) struct SwitchArgs {
    /// 要切换到的本地分支，完整写法 `refs/heads/…`。
    target: String,
    #[serde(flatten)]
    from: Position,
}

#[derive(Deserialize)]
pub(super) struct CreateArgs {
    name: String,
    #[serde(flatten)]
    from: Position,
}

/// 当前提交与分支，写法与 `git status --porcelain=v2` 相同。
#[derive(Deserialize, PartialEq, Eq)]
struct Position {
    head: String,
    branch: String,
}

impl Position {
    fn read(repo: &Repo) -> Result<Self, Fault> {
        let branch = repo.run(["symbolic-ref", "--quiet", "HEAD"])?;
        let head = repo.run(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
        let branch = match branch.code {
            Some(0) => branch.line().and_then(|name| name.strip_prefix(HEADS)),
            Some(1) => Some("(detached)"),
            _ => None,
        };
        let head = match head.code {
            Some(0) => head.line().filter(|hash| valid_hash(hash)),
            Some(1) => Some("(initial)"),
            _ => None,
        };
        Ok(Self {
            head: head.ok_or(Fault::Failed)?.to_owned(),
            branch: branch.ok_or(Fault::Failed)?.to_owned(),
        })
    }

    fn check(&self, repo: &Repo) -> Result<(), Fault> {
        // 分支属于整个仓库，切换还会改写其中的文件，而对方只获准操作这个项目。
        if !repo.prefix.is_empty() {
            return Err(Fault::BranchScope);
        }
        if Self::read(repo)? == *self {
            idle(repo)
        } else {
            Err(Fault::Changed)
        }
    }
}

const HEADS: &str = "refs/heads/";

fn branches(repo: &Repo) -> Result<Vec<String>, Fault> {
    let out = repo.run(["for-each-ref", "--format=%(refname)", HEADS])?;
    if !out.done() {
        return Err(Fault::Failed);
    }
    let text = String::from_utf8_lossy(&out.bytes);
    Ok(text
        .lines()
        .filter_map(|name| name.strip_prefix(HEADS))
        .map(str::to_owned)
        .collect())
}

pub(super) fn switch(repo: &Repo, ask: &SwitchArgs) -> Result<Reply, Fault> {
    ask.from.check(repo)?;
    let name = ask.target.strip_prefix(HEADS).ok_or(Fault::InvalidPath)?;
    if name.starts_with('-') || !branches(repo)?.iter().any(|item| item == name) {
        return Err(Fault::InvalidPath);
    }
    // 尚无提交时 git 会改用强制检出，直接覆盖现有文件。
    if ask.from.head == "(initial)" {
        return Err(Fault::CommitState);
    }
    if ask.from.branch == "(detached)" {
        // 离开后没有任何引用指向的提交很难再找回。
        let kept = repo.run(["for-each-ref", "--count=1", "--contains", &ask.from.head])?;
        if !kept.done() || kept.bytes.is_empty() {
            return Err(Fault::CommitState);
        }
    }
    refuse_filters(repo, &ask.target)?;
    ask.from.check(repo)?;
    // 不强制：会覆盖未提交的改动、未跟踪或已忽略的文件时，由 git 拒绝。
    let out = repo.checkout(&[
        "switch",
        "--quiet",
        "--no-guess",
        "--no-overwrite-ignore",
        "--no-recurse-submodules",
        name,
    ])?;
    if out.done() && Position::read(repo)?.branch == name {
        Ok(json!({}).into())
    } else {
        Err(Fault::SwitchFailed)
    }
}

/// 过滤器（如 Git LFS）没有加载，检出的会是指针而不是文件内容。
fn refuse_filters(repo: &Repo, target: &str) -> Result<(), Fault> {
    let found = repo.run([
        "--no-literal-pathspecs",
        "grep",
        "--quiet",
        "--no-textconv",
        "--no-recurse-submodules",
        "-E",
        "-e",
        "^[^#].*[[:space:]]filter=",
        target,
        "--",
        ":(glob)**/.gitattributes",
    ])?;
    let local = repo.run(["rev-parse", "--git-path", "info/attributes"])?;
    let local = local.line().filter(|_| local.done()).ok_or(Fault::Failed)?;
    let local = match fs::read(repo.dir.join(local)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).contains("filter="),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(Fault::Failed),
    };
    match found.code {
        Some(0) => Err(Fault::Filters),
        Some(1) if local => Err(Fault::Filters),
        Some(1) => Ok(()),
        _ => Err(Fault::Failed),
    }
}

/// 从当前提交新建分支并切换过去，不改动任何文件，未提交的改动原样保留。
pub(super) fn create(repo: &Repo, ask: &CreateArgs) -> Result<Reply, Fault> {
    ask.from.check(repo)?;
    let name = ask.name.as_str();
    if name.starts_with('-') || name.chars().any(char::is_control) || name.chars().count() > 200 {
        return Err(Fault::BranchName);
    }
    // `--branch` 会展开 `@{-1}` 之类的写法，结果必须与输入相同。
    let checked = repo.run(["check-ref-format", "--branch", name])?;
    if !checked.done() || checked.line() != Some(name) {
        return Err(Fault::BranchName);
    }
    // 引用可能存成文件，只差大小写的名字在 Windows 和 macOS 上会互相覆盖。
    let lower = name.to_lowercase();
    if branches(repo)?.iter().any(|n| n.to_lowercase() == lower) {
        return Err(Fault::BranchExists);
    }
    ask.from.check(repo)?;
    if repo.cancelled() {
        return Err(Fault::Cancelled);
    }
    let mut args = vec!["switch", "--quiet", "--no-track"];
    args.extend(["--no-recurse-submodules", "--create", name]);
    if ask.from.head != "(initial)" {
        args.push(&ask.from.head);
    }
    if repo.finish(args)?.done() {
        Ok(json!({}).into())
    } else {
        Err(Fault::SwitchFailed)
    }
}
