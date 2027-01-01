//! 远程项目的 Git 读写。命令由对方执行并带回原始输出，解析与本机共用一份。
use super::*;
use crate::{
    plugins::remote_bridge::{ErrorCode, RpcError},
    remote::link::Reply,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// 都要长于对方的时限，否则对方还在写，这里已报告失败。
const QUICK: Duration = Duration::from_secs(30);
/// 会改写工作区文件的操作。
const LONG: Duration = Duration::from_secs(150);

#[derive(Deserialize)]
struct Part {
    len: usize,
    clipped: bool,
    code: Option<i32>,
}

impl From<RpcError> for Fault {
    fn from(err: RpcError) -> Self {
        [
            (ErrorCode::HostOffline, Self::Offline),
            (ErrorCode::ReadOnly, Self::ReadOnly),
            (ErrorCode::Unsupported, Self::Unsupported),
            (ErrorCode::PathForbidden, Self::Unshared),
            (ErrorCode::Unauthorized, Self::Unshared),
            (ErrorCode::AuthRevoked, Self::Unshared),
        ]
        .into_iter()
        .find_map(|(code, fault)| err.is(code).then_some(fault))
        .unwrap_or(Self::Failed)
    }
}

fn fault(code: &str) -> Fault {
    match code {
        "missing_git" => Fault::MissingGit,
        "no_repository" => Fault::NoRepository,
        "invalid_path" => Fault::InvalidPath,
        "filters" => Fault::Filters,
        "changed" => Fault::Changed,
        "index_update" => Fault::IndexUpdate,
        "commit_scope" => Fault::CommitScope,
        "commit_state" => Fault::CommitState,
        "identity" => Fault::Identity,
        "commit_failed" => Fault::CommitFailed,
        "branch_scope" => Fault::BranchScope,
        "branch_name" => Fault::BranchName,
        "branch_exists" => Fault::BranchExists,
        "switch_failed" => Fault::SwitchFailed,
        "discard" => Fault::Discard,
        "timeout" => Fault::Timeout,
        _ => Fault::Failed,
    }
}

fn call(
    place: &Place,
    method: &str,
    params: Value,
    timeout: Duration,
    stop: &AtomicBool,
) -> Result<Reply> {
    let reply = place.call_until(method, params, &[], timeout, stop)?;
    match reply.result.get("fault").and_then(Value::as_str) {
        Some(code) => Err(fault(code)),
        None => Ok(reply),
    }
}

fn query(
    place: &Place,
    method: &str,
    params: Value,
    stop: &AtomicBool,
) -> Result<(Value, Vec<Output>)> {
    let Reply {
        mut result,
        mut body,
    } = call(place, method, params, QUICK, stop)?;
    let parts: Vec<Part> =
        serde_json::from_value(result["parts"].take()).map_err(|_| Fault::Failed)?;
    let mut outputs = Vec::with_capacity(parts.len());
    for part in parts {
        if part.len > body.len() {
            return Err(Fault::Failed);
        }
        let rest = body.split_off(part.len);
        outputs.push(Output {
            bytes: std::mem::replace(&mut body, rest),
            clipped: part.clipped,
            code: part.code,
        });
    }
    Ok((result, outputs))
}

fn parts<const N: usize>(outputs: Vec<Output>) -> Result<[Output; N]> {
    outputs.try_into().map_err(|_| Fault::Failed)
}

/// 路径保持 git 给出的原文：换掉反斜线会认错对方电脑上名字里带反斜线的文件。
fn name(path: &Path) -> Result<&str> {
    path.to_str().ok_or(Fault::InvalidPath)
}

pub(super) fn scan(place: &Place, stop: &AtomicBool) -> Result<Snapshot> {
    let (result, outputs) = query(place, "git.status", json!({}), stop)?;
    let [status, staged, working] = parts(outputs)?;
    if !status.clipped && status.code != Some(0) {
        return Err(Fault::Failed);
    }
    let prefix = result["prefix"].as_str().ok_or(Fault::Failed)?;
    let checked_at = result["checkedAt"].as_str().ok_or(Fault::Failed)?;
    let mut snapshot = parse_status(status, prefix)?;
    apply_numstat(
        &mut snapshot,
        &parse_numstat(&staged),
        &parse_numstat(&working),
    );
    snapshot.checked_at = Some(Checked::Remote(checked_at.to_owned()));
    Ok(snapshot)
}

pub(super) fn diff(place: &Place, item: &Change, stop: &AtomicBool) -> Result<Patch> {
    let params = json!({ "file": name(&item.path)?, "staged": item.group == Group::Staged });
    let [out] = parts(query(place, "git.diff", params, stop)?.1)?;
    if !out.clipped && out.code != Some(0) {
        return Err(Fault::Failed);
    }
    Ok(parse_patch(out))
}

pub(super) fn history(place: &Place, branch: Option<&str>, stop: &AtomicBool) -> Result<History> {
    let params = branch.map_or_else(|| json!({}), |name| json!({ "branch": name }));
    let mut outputs = query(place, "git.log", params, stop)?.1;
    // 还没有提交时没有第三段。
    let log = (outputs.len() == 3).then(|| outputs.pop()).flatten();
    let [refs, trees] = parts(outputs)?;
    let mut data = History::default();
    let labels = parse_refs(&refs, branch, &mut data)?;
    parse_worktrees(&trees, &mut data)?;
    if let Some(log) = log {
        parse_log(&log, labels, super::COMMIT_LIMIT, &mut data)?;
        // 远程只取最近一页，还有更早的提交时按“不完整”提示，不能翻页。
        data.clipped |= std::mem::take(&mut data.more);
    }
    Ok(data)
}

pub(super) fn commit_files(place: &Place, hash: &str, stop: &AtomicBool) -> Result<CommitFiles> {
    let outputs = query(place, "git.commit_files", json!({ "hash": hash }), stop)?.1;
    let [status, counts] = parts(outputs)?;
    parse_commit_files(&status, &counts)
}

pub(super) fn edit(place: &Place, edit: &IndexEdit, stop: &AtomicBool) -> Result<()> {
    let (method, timeout) = match edit.action {
        Action::Stage => ("git.stage", QUICK),
        Action::Unstage => ("git.unstage", QUICK),
        Action::Discard => ("git.discard", LONG),
    };
    let Checked::Remote(checked_at) = &edit.checked_at else {
        return Err(Fault::Changed);
    };
    let params = json!({
        "file": name(&edit.change.path)?,
        "head": edit.head,
        "branch": edit.branch,
        "record": edit.record,
        "checkedAt": checked_at,
    });
    call(place, method, params, timeout, stop).map(drop)
}

pub(super) fn commit(
    place: &Place,
    plan: &CommitPlan,
    message: &str,
    stop: &AtomicBool,
) -> Result<String> {
    let files = plan
        .expected
        .iter()
        .map(|(path, entry)| Ok(json!({ "path": name(path)?, "entry": entry })))
        .collect::<Result<Vec<_>>>()?;
    let params = json!({
        "branch": plan.branch,
        "head": plan.head,
        "files": files,
        "message": message,
    });
    let reply = call(place, "git.commit", params, QUICK, stop)?;
    reply.result["hash"]
        .as_str()
        .filter(|hash| valid_hash(hash))
        .map(str::to_owned)
        .ok_or(Fault::CommitFailed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::git) enum Target {
    /// 完整引用名，如 `refs/heads/main`。
    Switch(String),
    /// 从当前提交新建并切换过去的分支名。
    Create(String),
}

/// 切换或新建分支。本机面板没有这两项，只对远程项目提供。
#[derive(Clone, Debug)]
pub(in crate::git) struct BranchEdit {
    pub target: Target,
    pub branch: String,
    head: String,
}

impl BranchEdit {
    pub(in crate::git) fn prepare(snapshot: &Snapshot, target: Target) -> Result<Self> {
        if snapshot.subproject {
            return Err(Fault::BranchScope);
        }
        if snapshot.branch.is_empty() || !(snapshot.initial || valid_hash(&snapshot.head)) {
            return Err(Fault::Changed);
        }
        Ok(Self {
            target,
            branch: snapshot.branch.clone(),
            head: snapshot.head.clone(),
        })
    }

    pub(in crate::git) fn apply(&self, dir: &Path, stop: &AtomicBool) -> Result<()> {
        let place = Place::parse(dir).ok_or(Fault::InvalidPath)?;
        let (method, key, value) = match &self.target {
            Target::Switch(name) => ("git.switch", "target", name.as_str()),
            Target::Create(name) => ("git.create_branch", "name", name.trim()),
        };
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(Fault::BranchName);
        }
        let params = json!({ key: value, "head": self.head, "branch": self.branch });
        call(&place, method, params, LONG, stop).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::link::fake;
    use std::sync::{Arc, Mutex};

    const HEAD: &str = "1111111111111111111111111111111111111111";
    const BLOB: &str = "2222222222222222222222222222222222222222";
    const TAG: &str = "3333333333333333333333333333333333333333";

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    fn reply(mut result: Value, outputs: &[(&str, Option<i32>)]) -> Reply {
        result["parts"] = outputs
            .iter()
            .map(|(text, code)| json!({ "len": text.len(), "clipped": false, "code": code }))
            .collect();
        Reply {
            result,
            body: outputs.iter().flat_map(|(text, _)| text.bytes()).collect(),
        }
    }

    /// 项目目录的虚拟路径，和对方收到的调用。
    fn remote(
        answer: impl Fn(&str, &Value) -> std::result::Result<Reply, RpcError> + Send + Sync + 'static,
    ) -> (PathBuf, Calls) {
        let calls = Calls::default();
        let log = Arc::clone(&calls);
        let plugin_id = fake(move |method, params, _| {
            log.lock().unwrap().push((method.into(), params.clone()));
            answer(method, &params)
        });
        let place = Place {
            plugin_id,
            host_id: "h".into(),
            project_id: "p".into(),
            rel: String::new(),
        };
        (place.path(), calls)
    }

    fn status(prefix: &str) -> Reply {
        let text = format!(
            "# branch.oid {HEAD}\0# branch.head main\0\
             1 M. N... 100644 100644 100644 {HEAD} {BLOB} {prefix}a b中.txt\0\
             1 .M N... 100644 100644 100644 {BLOB} {BLOB} {prefix}-x\0\
             ? {prefix}new\nname\0"
        );
        reply(
            json!({ "prefix": prefix, "checkedAt": "1700000000123456789" }),
            &[(&text, Some(0)), ("3\t1\ta b中.txt\0", Some(0)), ("", None)],
        )
    }

    fn file(snapshot: &Snapshot, group: Group) -> &Change {
        let found = snapshot.items.iter().find_map(|item| match item {
            Item::File(change) if change.group == group => Some(change),
            _ => None,
        });
        found.unwrap()
    }

    #[test]
    fn remote_status_shares_the_local_parser_and_edits_echo_the_raw_record() {
        let (dir, calls) = remote(|method, _| match method {
            "git.status" => Ok(status("")),
            _ => Ok(Reply::default()),
        });
        let stop = AtomicBool::default();
        let snapshot = scan(&Place::parse(&dir).unwrap(), &stop).unwrap();
        assert_eq!(snapshot.branch_label(), Some("main"));
        let staged = file(&snapshot, Group::Staged);
        assert_eq!(
            staged.stats,
            LineStats::Counts {
                added: 3,
                removed: 1
            }
        );
        let working = file(&snapshot, Group::Working);
        // 对方没能算出行数，不能显示成 0。
        assert_eq!(working.stats, LineStats::Unavailable);
        assert!(IndexEdit::discard(&snapshot, file(&snapshot, Group::Untracked)).is_err());
        assert!(IndexEdit::discard(&snapshot, staged).is_err());
        IndexEdit::prepare(&snapshot, working)
            .unwrap()
            .apply(&dir, &stop)
            .unwrap();
        IndexEdit::discard(&snapshot, working)
            .unwrap()
            .apply(&dir, &stop)
            .unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls[1].0, "git.stage");
        assert_eq!(calls[2].0, "git.discard");
        for (_, params) in &calls[1..] {
            assert_eq!(params["remoteProjectId"], "p");
            assert_eq!(params["file"], "-x");
            assert_eq!(params["head"], HEAD);
            assert_eq!(params["branch"], "main");
            assert_eq!(params["checkedAt"], "1700000000123456789");
            let record = format!("1 .M N... 100644 100644 100644 {BLOB} {BLOB} -x\0");
            assert_eq!(params["record"], record.as_str());
        }
    }

    #[test]
    fn remote_commit_sends_the_reviewed_entries_and_rejects_a_bad_hash() {
        let (dir, calls) = remote(
            |method, params| match (method, params["message"].as_str()) {
                ("git.status", _) => Ok(status("")),
                (_, Some("坏")) => Ok(Reply {
                    result: json!({ "hash": "HEAD" }),
                    ..Default::default()
                }),
                _ => Ok(Reply {
                    result: json!({ "hash": HEAD }),
                    ..Default::default()
                }),
            },
        );
        let stop = AtomicBool::default();
        let plan = CommitPlan::prepare(&super::super::scan(&dir, &stop).unwrap()).unwrap();
        assert_eq!(plan.apply(&dir, " 提交 ", &stop).as_deref(), Ok(HEAD));
        assert_eq!(plan.apply(&dir, "坏", &stop), Err(Fault::CommitFailed));
        assert_eq!(plan.apply(&dir, "a\nb", &stop), Err(Fault::CommitFailed));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1].1["message"], "提交");
        assert_eq!(
            calls[1].1["files"],
            json!([{
                "path": "a b中.txt",
                "entry": format!(":100644 100644 {HEAD} {BLOB} M"),
            }])
        );
    }

    #[test]
    fn remote_history_and_commit_files_use_the_shared_parsers() {
        let refs = format!("{TAG}\0{HEAD}\0refs/tags/v1\n{HEAD}\0\0refs/heads/main\n");
        let log = format!("{HEAD}\0\0作者\02026/01/01 00:00:00\0主题\0");
        let (dir, _) = remote(move |method, params| {
            Ok(match method {
                "git.commit_files" => {
                    reply(json!({}), &[("A\0x\0", Some(0)), ("1\t0\tx\0", Some(0))])
                }
                "git.diff" => reply(json!({}), &[("@@ -1 +1 @@\n-a\n+b\n", Some(0))]),
                // 指定分支时对方带回记录，否则模拟还没有提交的仓库。
                _ if params["branch"].is_string() => reply(
                    json!({}),
                    &[
                        (&refs, Some(0)),
                        ("worktree demo\0\0", Some(0)),
                        (&log, Some(0)),
                    ],
                ),
                _ => reply(json!({}), &[("", Some(0)), ("worktree demo\0\0", Some(0))]),
            })
        });
        let stop = AtomicBool::default();
        assert!(
            super::super::history(&dir, None, &stop)
                .unwrap()
                .commits
                .is_empty()
        );
        let data = super::super::history(&dir, Some("refs/heads/main"), &stop).unwrap();
        assert_eq!(data.worktrees, ["demo"]);
        assert_eq!(data.commits[0].refs, ["v1", "main"]);
        assert_eq!(data.commits[0].subject, "主题");
        // 对方没有列出所选分支时不能当作有效结果。
        assert!(super::super::history(&dir, Some("refs/heads/gone"), &stop).is_err());
        let detail = super::super::commit_files(&dir, HEAD, &stop).unwrap();
        assert_eq!(detail.files[0].path, Path::new("x"));
        let change = Change {
            path: "x".into(),
            group: Group::Working,
            mark: "M",
            stats: LineStats::Unavailable,
        };
        let patch = super::super::diff(&dir, &change, &stop).unwrap();
        assert_eq!((patch.added, patch.removed), (1, 1));
    }

    #[test]
    fn branch_changes_need_the_repository_root_and_a_name() {
        let (dir, calls) = remote(|method, _| match method {
            "git.status" => Ok(status("")),
            "git.switch" => Ok(Reply {
                result: json!({ "fault": "switch_failed" }),
                ..Default::default()
            }),
            _ => Ok(Reply::default()),
        });
        let stop = AtomicBool::default();
        let mut snapshot = super::super::scan(&dir, &stop).unwrap();
        let apply = |snapshot: &Snapshot, target| {
            BranchEdit::prepare(snapshot, target).and_then(|edit| edit.apply(&dir, &stop))
        };
        let create = |name: &str| Target::Create(name.into());
        assert_eq!(apply(&snapshot, create(" 新分支 ")), Ok(()));
        assert_eq!(apply(&snapshot, create("  ")), Err(Fault::BranchName));
        let switch = Target::Switch("refs/heads/dev".into());
        assert_eq!(apply(&snapshot, switch), Err(Fault::SwitchFailed));
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[1].1["name"], "新分支");
            assert_eq!(calls[2].1["target"], "refs/heads/dev");
            assert_eq!(calls[2].1["head"], HEAD);
        }
        snapshot.subproject = true;
        assert_eq!(apply(&snapshot, create("x")), Err(Fault::BranchScope));
        // 本机目录没有这两项操作。
        snapshot.subproject = false;
        let edit = BranchEdit::prepare(&snapshot, create("x")).unwrap();
        assert_eq!(
            edit.apply(tempfile::tempdir().unwrap().path(), &stop),
            Err(Fault::InvalidPath)
        );
    }

    #[test]
    fn remote_failures_keep_their_reason_and_never_reach_local_git() {
        for (code, fault) in [
            (ErrorCode::HostOffline, Fault::Offline),
            (ErrorCode::ReadOnly, Fault::ReadOnly),
            (ErrorCode::Unsupported, Fault::Unsupported),
            (ErrorCode::PathForbidden, Fault::Unshared),
            (ErrorCode::Internal, Fault::Failed),
        ] {
            let (dir, _) = remote(move |_, _| Err(RpcError::new(code, "x")));
            let stop = AtomicBool::default();
            assert_eq!(super::super::scan(&dir, &stop).unwrap_err(), fault);
            assert_eq!(git(&dir).unwrap_err(), Fault::InvalidPath);
            assert_eq!(check_repo(&dir, &stop), Err(Fault::InvalidPath));
        }
        // 残缺的虚拟路径也不能落到本机。
        let (dir, _) = remote(|_, _| Ok(status("")));
        let broken = dir.parent().unwrap();
        assert!(Place::parse(broken).is_none());
        let stop = AtomicBool::default();
        assert_eq!(
            super::super::scan(broken, &stop).unwrap_err(),
            Fault::InvalidPath
        );
        let (dir, _) = remote(|_, _| {
            Ok(Reply {
                result: json!({ "parts": [{ "len": 9, "clipped": false, "code": 0 }] }),
                body: b"short".to_vec(),
            })
        });
        assert_eq!(super::super::scan(&dir, &stop).unwrap_err(), Fault::Failed);
    }
}
