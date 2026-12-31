//! 暂存、取消暂存、放弃改动与提交。规则与本机面板一致：主控端带回它看到的状态，执行前重新核对，
//! 不一致就拒绝，不替用户决定。
use super::{Fault, check_file, nanos, process::Repo, read_status, valid_hash};
use crate::agent::rpc::Reply;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Stage,
    Unstage,
    /// 用暂存区里的内容覆盖工作区文件。未跟踪的文件没有可恢复的版本，不处理。
    Discard,
}

/// 主控端看到的一个改动。`record` 是状态输出里该文件的原始记录。
#[derive(Deserialize)]
pub(super) struct FileArgs {
    file: String,
    head: String,
    branch: String,
    record: String,
    #[serde(rename = "checkedAt")]
    checked_at: String,
}

#[derive(Deserialize)]
pub(super) struct CommitArgs {
    branch: String,
    head: String,
    files: Vec<Staged>,
    message: String,
}

#[derive(Deserialize)]
struct Staged {
    path: String,
    /// `:旧模式 新模式 旧对象 新对象 标记`，与 `diff-tree --raw` 的写法相同。
    entry: String,
}

#[derive(Default)]
struct State {
    head: String,
    branch: String,
    /// 每个文件的原始记录，都以 NUL 结尾；同一文件可能有两条（已删除又未跟踪）。
    records: HashMap<String, String>,
}

impl State {
    fn read(repo: &Repo, file: &str) -> Result<Self, Fault> {
        let out = read_status(repo, file)?;
        if !out.done() {
            return Err(Fault::Changed);
        }
        let text = String::from_utf8(out.bytes).map_err(|_| Fault::InvalidPath)?;
        let mut state = Self::default();
        for record in text.split_terminator('\0') {
            if let Some(name) = record.strip_prefix("# branch.head ") {
                state.branch = name.to_owned();
            } else if let Some(hash) = record.strip_prefix("# branch.oid ") {
                state.head = hash.to_owned();
            }
            if record.starts_with('#') {
                continue;
            }
            let name = match record.as_bytes().first() {
                Some(b'?') => record.get(2..),
                Some(b'1') => record.splitn(9, ' ').nth(8),
                Some(b'u') => record.splitn(11, ' ').nth(10),
                _ => None,
            };
            let name = name
                .and_then(|name| name.strip_prefix(&repo.prefix))
                .ok_or(Fault::InvalidPath)?;
            let saved = state.records.entry(name.to_owned()).or_default();
            saved.push_str(record);
            saved.push('\0');
        }
        if state.initial() || valid_hash(&state.head) {
            Ok(state)
        } else {
            Err(Fault::Failed)
        }
    }

    fn initial(&self) -> bool {
        self.head == "(initial)"
    }
}

/// 从记录得出要处理的那一栏的标记，以及文件是否同时出现在别的栏。
fn mark(record: &str, action: Action) -> Result<(char, bool), Fault> {
    let mut groups = 0;
    let mut found = None;
    for entry in record.split_terminator('\0') {
        if entry.starts_with("? ") {
            groups += 1;
            if action == Action::Stage {
                found = Some('?');
            }
            continue;
        }
        let fields: Vec<_> = entry.splitn(9, ' ').collect();
        // 冲突、链接和子模块不处理，删除时也一样。
        if fields.len() != 9
            || fields[0] != "1"
            || !fields[3..6]
                .iter()
                .all(|mode| matches!(*mode, "000000" | "100644" | "100755"))
        {
            return Err(Fault::InvalidPath);
        }
        let mut flags = fields[1].chars();
        for staged in [true, false] {
            let flag = flags.next().ok_or(Fault::Failed)?;
            if flag == '.' {
                continue;
            }
            groups += 1;
            if staged == (action == Action::Unstage) {
                found = Some(flag);
            }
        }
    }
    match found {
        Some('A') if action == Action::Discard => Err(Fault::InvalidPath),
        Some(mark @ ('?' | 'A' | 'D' | 'M')) => Ok((mark, groups > 1)),
        Some(_) => Err(Fault::InvalidPath),
        None => Err(Fault::Changed),
    }
}

pub(super) fn file(repo: &Repo, ask: &FileArgs, action: Action) -> Result<Reply, Fault> {
    if ask.file.chars().any(char::is_control) {
        return Err(Fault::InvalidPath);
    }
    let checked_at: u128 = ask.checked_at.parse().map_err(|_| Fault::Changed)?;
    let (mark, partial) = mark(&ask.record, action)?;
    let discard = action == Action::Discard;
    let unchanged = || match check_file(repo, &ask.file)? {
        Some(meta) if !meta.is_file() => Err(Fault::InvalidPath),
        Some(meta) => {
            let modified = meta.modified().map_err(|_| Fault::Changed)?;
            if nanos(modified) > checked_at {
                Err(Fault::Changed)
            } else {
                Ok(())
            }
        }
        // 文件已从磁盘消失时，暂存区可能是仅存的一份，不能丢掉。放弃改动不动暂存区。
        None if mark != 'D' || partial && !discard => Err(Fault::Changed),
        None => Ok(()),
    };
    unchanged()?;
    let state = State::read(repo, &ask.file)?;
    if state.head != ask.head
        || state.branch != ask.branch
        || state.records.len() != 1
        || state.records.get(&ask.file) != Some(&ask.record)
    {
        return Err(Fault::Changed);
    }
    if discard {
        // 过滤器（如 Git LFS）没有加载，恢复出来的会是指针而不是文件内容。
        let filter = repo.run(["check-attr", "-z", "filter", "--", &ask.file])?;
        let value = filter.bytes.split(|&b| b == 0).nth(2).unwrap_or_default();
        if !filter.done() {
            return Err(Fault::Failed);
        }
        if !matches!(value, b"unspecified" | b"unset") {
            return Err(Fault::Filters);
        }
    }
    unchanged()?;
    if discard {
        let args = ["restore", "--worktree", "--no-recurse-submodules", "--"];
        let out = repo.checkout(&[&args[..], &[&ask.file]].concat())?;
        return if out.done() {
            Ok(json!({}).into())
        } else {
            Err(Fault::Discard)
        };
    }
    let args = if action == Action::Stage {
        // 与 `git add` 不同，`update-index` 不会递归暂存整个目录。
        vec!["update-index", "--add", "--remove", "--", &ask.file]
    } else if state.initial() {
        vec!["rm", "--cached", "--quiet", "--", &ask.file]
    } else {
        let head = &state.head;
        vec!["restore", "--staged", "--source", head, "--", &ask.file]
    };
    if repo.cancelled() {
        return Err(Fault::Cancelled);
    }
    if repo.finish(args)?.done() {
        Ok(json!({}).into())
    } else {
        Err(Fault::IndexUpdate)
    }
}

pub(super) fn commit(repo: &Repo, ask: &CommitArgs) -> Result<Reply, Fault> {
    let subject = ask.message.trim();
    if subject.is_empty() || subject.chars().any(char::is_control) || subject.chars().count() > 256
    {
        return Err(Fault::CommitFailed);
    }
    let expected: HashMap<&str, &str> = ask
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.entry.as_str()))
        .collect();
    verify(repo, ask, &expected)?;
    for key in ["user.name", "user.email"] {
        let value = repo.run(["config", "--get", key])?;
        if !value.done() || value.bytes.iter().all(u8::is_ascii_whitespace) {
            return Err(Fault::Identity);
        }
    }
    // `write-tree` 可能顺带刷新暂存区并持有锁，不能中途结束。
    let tree = oid(repo.finish(["write-tree"])?)?;
    let mut args = vec![
        "-c",
        "user.useConfigOnly=true",
        "-c",
        "commit.gpgSign=false",
    ];
    args.extend(["commit-tree", "--no-gpg-sign", &tree]);
    let initial = !valid_hash(&ask.head);
    if !initial {
        args.extend(["-p", &ask.head]);
    }
    args.extend(["-m", subject]);
    let hash = oid(repo.run(args)?)?;
    verify_tree(repo, &hash, expected.clone())?;
    verify(repo, ask, &expected)?;
    let branch = format!("refs/heads/{}", ask.branch);
    let old = if initial {
        "0".repeat(hash.len())
    } else {
        ask.head.clone()
    };
    if repo.cancelled() {
        return Err(Fault::Cancelled);
    }
    // git 在同一个引用事务里核对旧编号并加锁，期间别处提交了就会失败。
    let note = "CLI-Manager local commit";
    let update = ["update-ref", "--no-deref", "-m", note, &branch, &hash, &old];
    if repo.finish(update)?.done() {
        Ok(json!({ "hash": hash }).into())
    } else {
        Err(Fault::CommitFailed)
    }
}

fn oid(out: super::Output) -> Result<String, Fault> {
    out.line()
        .filter(|hash| out.done() && valid_hash(hash))
        .map(str::to_owned)
        .ok_or(Fault::CommitFailed)
}

/// 暂存区、分支与主控端看到的一致，且仓库没有处于合并、变基等过程中。
fn verify(repo: &Repo, ask: &CommitArgs, expected: &HashMap<&str, &str>) -> Result<(), Fault> {
    // 项目只是仓库的一部分时，提交会带上看不见的其他文件。
    if !repo.prefix.is_empty() {
        return Err(Fault::CommitScope);
    }
    let state = State::read(repo, ".")?;
    if matches!(state.branch.as_str(), "" | "(detached)") {
        return Err(Fault::CommitState);
    }
    let mut staged = HashMap::new();
    for (path, record) in &state.records {
        for entry in record.split_terminator('\0') {
            if entry.starts_with("u ") {
                return Err(Fault::CommitScope);
            }
            let fields: Vec<_> = entry.splitn(9, ' ').collect();
            if fields[0] != "1" || fields[1].starts_with('.') {
                continue;
            }
            let mark = &fields[1][..1];
            if path.chars().any(char::is_control)
                || !matches!(mark, "M" | "A" | "D")
                || !fields[3..5]
                    .iter()
                    .all(|mode| matches!(*mode, "100644" | "100755" | "000000"))
            {
                return Err(Fault::CommitScope);
            }
            let entry = format!(
                ":{} {} {} {} {mark}",
                fields[3], fields[4], fields[6], fields[7]
            );
            staged.insert(path.as_str(), entry);
        }
    }
    if state.head != ask.head
        || state.branch != ask.branch
        || staged.len() != expected.len()
        || staged
            .iter()
            .any(|(path, entry)| expected.get(path) != Some(&entry.as_str()))
    {
        return Err(Fault::Changed);
    }
    if staged.is_empty() {
        return Err(Fault::CommitScope);
    }
    idle(repo)?;
    // 签名需要对方在场输入口令，不支持。
    let signing = repo.run(["config", "--bool", "--get", "commit.gpgsign"])?;
    if signing.code == Some(1) || signing.done() && signing.line() == Some("false") {
        Ok(())
    } else {
        Err(Fault::CommitState)
    }
}

/// 仓库没有处于合并、变基等过程中，也没有别的 git 正在写入。
pub(super) fn idle(repo: &Repo) -> Result<(), Fault> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "BISECT_START",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "index.lock",
        "HEAD.lock",
    ] {
        let state = repo.git_dir.join(name).symlink_metadata();
        if !matches!(state, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return Err(Fault::CommitState);
        }
    }
    Ok(())
}

/// 候选提交里的每一项都必须是用户确认过的，包括状态里不显示的子模块。
fn verify_tree(repo: &Repo, hash: &str, mut expected: HashMap<&str, &str>) -> Result<(), Fault> {
    let out = repo.run([
        "diff-tree",
        "--root",
        "--raw",
        "--no-commit-id",
        "-r",
        "-z",
        "--no-abbrev",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=none",
        hash,
        "--",
    ])?;
    let text = std::str::from_utf8(&out.bytes).map_err(|_| Fault::Changed)?;
    if !out.done() {
        return Err(Fault::CommitFailed);
    }
    let mut fields = text.split_terminator('\0');
    while let Some(entry) = fields.next() {
        let path = fields.next().ok_or(Fault::Changed)?;
        if expected.remove(path) != Some(entry) {
            return Err(Fault::Changed);
        }
    }
    if expected.is_empty() {
        Ok(())
    } else {
        Err(Fault::Changed)
    }
}
