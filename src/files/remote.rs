//! 远程项目的文件读写，由对方执行。各本机入口按 [`Place::parse`] 分流到这里，界面共用一份。
//!
//! 名字来自对端，拼进路径前都要经过 [`Place::child`]；写入带上读到的版本，对方不一致就拒绝。
use super::{
    operations::Action,
    text_buffer::{FileStamp, Snapshot},
    *,
};
use crate::{
    plugins::remote_bridge::{ErrorCode, RpcError},
    remote::{RemoteHost, RemoteHostState, RemoteOs, link::Reply},
};
use serde_json::{Value, json};
use std::{sync::atomic::AtomicBool, time::Duration};

const FEATURE: &str = "files.v1";
const TIMEOUT: Duration = Duration::from_secs(30);

type Result<T> = std::result::Result<T, Issue>;

impl From<RpcError> for Issue {
    fn from(err: RpcError) -> Self {
        [
            (ErrorCode::HostOffline, Self::Offline),
            (ErrorCode::ReadOnly, Self::ReadOnly),
            (ErrorCode::Unsupported, Self::Outdated),
            (ErrorCode::PathForbidden, Self::Unshared),
            (ErrorCode::Unauthorized, Self::Unshared),
            (ErrorCode::AuthRevoked, Self::Unshared),
        ]
        .into_iter()
        .find_map(|(code, issue)| err.is(code).then_some(issue))
        .unwrap_or(Self::RemoteFailed)
    }
}

fn fault(code: &str) -> Issue {
    match code {
        "outside" => Issue::Outside,
        "unsupported" => Issue::Unsupported,
        "large" => Issue::Large,
        "too_many" => Issue::TooMany,
        "invalid_name" => Issue::InvalidName,
        "conflict" => Issue::Conflict,
        "changed" => Issue::Changed,
        "write_failed" => Issue::WriteFailed,
        "no_trash" => Issue::NoTrash,
        _ => Issue::Unavailable,
    }
}

fn call(
    place: &Place,
    method: &str,
    params: Value,
    body: &[u8],
    stop: &AtomicBool,
) -> Result<Reply> {
    let reply = place.call_until(method, params, body, TIMEOUT, stop)?;
    match reply.result.get("fault").and_then(Value::as_str) {
        Some(code) => Err(fault(code)),
        None => Ok(reply),
    }
}

fn ask(place: &Place, method: &str, params: Value) -> Result<Reply> {
    call(place, method, params, &[], &AtomicBool::new(false))
}

/// 传给对方的相对路径。
fn name(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for part in path.components() {
        let Component::Normal(part) = part else {
            return Err(Issue::Outside);
        };
        parts.push(part.to_str().ok_or(Issue::Unsupported)?);
    }
    Ok(parts.join("/"))
}

fn stamp(revision: &Value) -> Result<FileStamp> {
    revision
        .as_str()
        .and_then(digest)
        .map(FileStamp::remote)
        .ok_or(Issue::RemoteFailed)
}

fn digest(hex: &str) -> Option<[u8; 32]> {
    let raw = hex.as_bytes();
    if raw.len() != 64 || !raw.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn listing(
    place: &Place,
    result: &Value,
    field: &str,
    max: usize,
    parent: &Path,
) -> Result<Listing> {
    let found = result["entries"].as_array().ok_or(Issue::RemoteFailed)?;
    let mut limited = result["limited"].as_bool().unwrap_or(false) || found.len() > max;
    let root = place.root();
    let mut entries = Vec::with_capacity(found.len().min(max));
    for item in found.iter().take(max) {
        let raw = item[field].as_str().ok_or(Issue::RemoteFailed)?;
        // 本机系统表示不了的名字无法再传回去，略过并标明列表不完整。
        if !raw.split('/').all(|part| root.child(part).is_some()) {
            limited = true;
            continue;
        }
        let mut relative = parent.to_owned();
        relative.extend(raw.split('/'));
        let depth = relative.components().count().saturating_sub(1);
        entries.push(Entry {
            name: raw.rsplit('/').next().unwrap_or(raw).to_owned(),
            relative,
            depth,
            folder: item["folder"].as_bool().unwrap_or(false),
            expanded: false,
        });
    }
    Ok(Listing { entries, limited })
}

pub(super) fn list(place: &Place, relative: &Path) -> Result<Listing> {
    let reply = ask(place, "files.list", json!({ "path": name(relative)? }))?;
    listing(place, &reply.result, "name", MAX_CHILDREN, relative)
}

pub(super) fn index(place: &Place, stop: &AtomicBool) -> Result<Listing> {
    let reply = call(place, "files.index", json!({}), &[], stop)?;
    listing(place, &reply.result, "path", MAX_ROWS, Path::new(""))
}

/// 文件的原始字节与版本；超过 `limit` 时返回 [`Issue::Large`]。
pub(super) fn read(place: &Place, relative: &Path, limit: usize) -> Result<(FileStamp, Vec<u8>)> {
    let params = json!({ "path": name(relative)?, "limit": limit });
    let reply = ask(place, "files.read", params)?;
    if reply.body.len() > limit {
        return Err(Issue::Large);
    }
    Ok((stamp(&reply.result["revision"])?, reply.body))
}

/// 文件此刻的版本，已不存在时返回 `None`。
pub(super) fn probe(place: &Place, relative: &Path) -> Result<Option<FileStamp>> {
    let reply = ask(place, "files.stat", json!({ "paths": [name(relative)?] }))?;
    match reply.result["revisions"].get(0) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(revision)) if revision.is_empty() => Err(Issue::Unavailable),
        Some(revision) => stamp(revision).map(Some),
        None => Err(Issue::RemoteFailed),
    }
}

pub(super) fn save(
    original: &Snapshot,
    place: &Place,
    relative: &Path,
    text: &str,
) -> Result<Snapshot> {
    let revision: String = original
        .stamp
        .digest
        .ok_or(Issue::Changed)?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let bytes = original.encoded(text)?;
    let params = json!({ "path": name(relative)?, "revision": revision });
    let stop = AtomicBool::new(false);
    let reply = call(place, "files.write", params, &bytes, &stop)?;
    Ok(Snapshot {
        raw: text.to_owned(),
        codec: original.codec,
        stamp: stamp(&reply.result["revision"])?,
    })
}

pub(super) fn change(place: &Place, action: &Action, new: &str) -> Result<PathBuf> {
    // 对方系统是否接受这个名字由对方判断，这里只保证它是单独一级。
    if place.root().child(new).is_none() {
        return Err(Issue::InvalidName);
    }
    let parent = match action {
        Action::File(parent) | Action::Folder(parent) => {
            let folder = matches!(action, Action::Folder(_));
            let params = json!({ "path": name(parent)?, "name": new, "folder": folder });
            ask(place, "files.create", params)?;
            parent.as_path()
        }
        Action::Rename(path) => {
            let params = json!({ "path": name(path)?, "name": new });
            ask(place, "files.rename", params)?;
            path.parent().ok_or(Issue::Outside)?
        }
        Action::Search => return Err(Issue::Outside),
    };
    Ok(parent.join(new))
}

pub(super) fn trash(place: &Place, path: &Path) -> Result<()> {
    ask(place, "files.trash", json!({ "paths": [name(path)?] })).map(drop)
}

/// 不必发起调用就知道远程项目读不了的原因。
fn gate(host: Option<&RemoteHost>, shared: bool) -> Option<Issue> {
    match host {
        Some(host) if host.state == RemoteHostState::Online => {
            if !host.supports(FEATURE) {
                Some(Issue::Outdated)
            } else {
                (!shared).then_some(Issue::Unshared)
            }
        }
        _ => Some(Issue::Offline),
    }
}

impl Workspace {
    fn scope_host(&self) -> Option<&RemoteHost> {
        let place = self.remote_scope()?;
        self.remote.find_host(&place.plugin_id, &place.host_id)
    }

    /// 当前项目的文件此刻不能读取的原因；本机项目总是返回 `None`。
    pub(crate) fn files_gate(&self) -> Option<Issue> {
        let place = self.remote_scope()?;
        gate(
            self.scope_host(),
            self.remote
                .find_project(&place.plugin_id, &place.host_id, &place.project_id)
                .is_some(),
        )
    }

    /// 对方只允许观看时不提供任何改动入口。
    pub(super) fn files_writable(&self) -> bool {
        self.remote_scope().is_none()
            || self.files_gate().is_none() && self.scope_host().is_some_and(|host| !host.read_only)
    }

    /// 删除只移到回收站，目前远程只有 Windows 能做到。
    pub(super) fn files_trashable(&self) -> bool {
        if self.remote_scope().is_none() {
            return transfer::CAN_TRASH;
        }
        self.files_writable() && self.scope_host().is_some_and(|h| h.os == RemoteOs::Windows)
    }

    /// 写进 AI 引用的项目名，不带主机名。
    pub(super) fn scope_project_name(&self) -> Option<String> {
        let Some(place) = self.remote_scope() else {
            return self.project().map(|p| p.name.clone());
        };
        self.remote
            .find_project(&place.plugin_id, &place.host_id, &place.project_id)
            .map(|p| p.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::link::fake;
    use std::sync::{Arc, Mutex};

    fn place(
        answer: impl Fn(&str, &Value, &[u8]) -> Reply + Send + Sync + 'static,
    ) -> (Place, PathBuf) {
        let place = Place {
            plugin_id: fake(move |method, params, body| Ok(answer(method, &params, body))),
            host_id: "h".into(),
            project_id: "p".into(),
            rel: String::new(),
        };
        let root = place.path();
        (place, root)
    }

    fn reply(result: Value, body: &[u8]) -> Reply {
        Reply {
            result,
            body: body.to_vec(),
        }
    }

    #[test]
    fn remote_folders_list_through_the_shared_entry_and_drop_escaping_names() {
        let (_, root) = place(|method, params, _| {
            assert_eq!(method, "files.list");
            assert_eq!(params["path"], "src/ui");
            reply(
                json!({ "limited": false, "entries": [
                    { "name": "a", "folder": true },
                    { "name": "../x", "folder": false },
                    { "name": "b.rs", "folder": false },
                ]}),
                b"",
            )
        });
        let found = list_folder(&root, &Path::new("src").join("ui")).unwrap();
        assert!(found.limited);
        assert_eq!(found.entries.len(), 2);
        let last = &found.entries[1];
        assert_eq!(last.relative, Path::new("src").join("ui").join("b.rs"));
        assert_eq!((last.depth, last.folder), (2, false));
    }

    #[test]
    fn saving_sends_the_original_revision_and_encoding() {
        let (old, new) = ("0a".repeat(32), "fF".repeat(32));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let (_, root) = place(move |method, params, body| match method {
            "files.read" => reply(json!({ "revision": old }), b"\xef\xbb\xbfone"),
            "files.write" => {
                assert_eq!(params["revision"], old);
                assert_eq!(params["path"], "a.txt");
                log.lock().unwrap().extend_from_slice(body);
                reply(json!({ "revision": new }), b"")
            }
            other => panic!("{other}"),
        });
        let path = Path::new("a.txt");
        let first = read_text(&root, path).unwrap();
        // 丢掉 BOM 等于悄悄改了编码，不能发出去。
        assert_eq!(first.save(&root, path, "two"), Err(Issue::Encoding));
        assert!(sent.lock().unwrap().is_empty());
        let next = first.save(&root, path, "\u{feff}two").unwrap();
        assert_eq!(*sent.lock().unwrap(), b"\xef\xbb\xbftwo");
        assert_eq!(next.stamp.digest, Some([255; 32]));
    }

    #[test]
    fn faults_and_missing_files_are_told_apart() {
        let (place, root) = place(|method, params, _| match method {
            "files.stat" if params["paths"][0] == "gone" => {
                reply(json!({ "revisions": [null] }), b"")
            }
            "files.stat" => reply(json!({ "revisions": [""] }), b""),
            "files.write" => reply(json!({ "fault": "changed" }), b""),
            "files.create" => reply(json!({ "fault": "conflict" }), b""),
            _ => reply(json!({ "revision": "short" }), b"x"),
        });
        assert_eq!(probe(&place, Path::new("gone")), Ok(None));
        assert_eq!(probe(&place, Path::new("locked")), Err(Issue::Unavailable));
        assert_eq!(
            read_text(&root, Path::new("a")).unwrap_err(),
            Issue::RemoteFailed
        );
        let new = Action::File(PathBuf::new());
        assert_eq!(operations::change(&root, &new, "a"), Err(Issue::Conflict));
        assert_eq!(
            operations::change(&root, &new, "a/b"),
            Err(Issue::InvalidName)
        );
    }

    #[test]
    fn unavailable_projects_are_explained_without_a_call() {
        let host = |state: &str, features: &[&str]| -> RemoteHost {
            serde_json::from_value(json!({
                "hostId": "h", "label": "B", "endpointHint": "", "state": state,
                "os": "windows", "arch": "x64", "fingerprintShort": "", "features": features,
            }))
            .unwrap()
        };
        let online = host("online", &[FEATURE]);
        assert_eq!(gate(Some(&online), true), None);
        assert_eq!(gate(Some(&online), false), Some(Issue::Unshared));
        let old = host("online", &["git.v1"]);
        assert_eq!(gate(Some(&old), true), Some(Issue::Outdated));
        let offline = host("offline", &[FEATURE]);
        assert_eq!(gate(Some(&offline), true), Some(Issue::Offline));
        assert_eq!(gate(None, true), Some(Issue::Offline));
    }
}
