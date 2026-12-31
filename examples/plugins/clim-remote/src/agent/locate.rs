//! 没装 Hook 时，找出远程终端里的 CLI 正在写哪份会话日志。
//! 只认进程证据：Codex 看日志文件被哪个进程打开，Claude Code 看它按进程登记的会话。
//! 目录和时间只用来缩小范围，从不单凭它们认定；认不准就返回 `None`。只在后台线程使用。
use super::tailer;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// 日志修改时间与终端启动时间允许的误差。
const SLACK: Duration = Duration::from_secs(2);
const CANDIDATES: usize = 12;
/// 会话头含整段系统提示，比普通行长得多。
const HEADER: u64 = 2 * 1024 * 1024;
/// 平时只看最近几天的目录；续聊旧会话时文件仍在当初那天的目录里，找不到再看全部。
const RECENT_DAYS: usize = 3;

pub struct Clue {
    pub tool: String,
    /// CLI 的配置目录，如 `~/.codex`。
    pub config: PathBuf,
    /// 被共享的项目目录。会话目录不在其中的一律不给对方。
    pub project: PathBuf,
    pub root_pid: u32,
    pub created_ms: i64,
    /// 正在跟踪的日志。它可能在较早日期的目录里，每次都要一起比较。
    pub current: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub file: PathBuf,
}

/// `everywhere` 为假时，Codex 只看最近几天的目录。
pub fn find(clue: &Clue, everywhere: bool) -> Option<Found> {
    let project = fs::canonicalize(&clue.project).ok()?;
    match clue.tool.as_str() {
        "codex" => codex(clue, &project, everywhere),
        "claude" => claude(clue, &project),
        _ => None,
    }
}

/// 终端下面的所有进程与层数。CLI 自己再启动的同名程序层数更深，以浅的为准。
fn tree(root: u32) -> HashMap<u32, usize> {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let root = Pid::from_u32(root);
    let depth = |pid: Pid| {
        let mut current = pid;
        for depth in 0..32 {
            if current == root {
                return Some(depth);
            }
            current = system.process(current)?.parent()?;
        }
        None
    };
    system
        .processes()
        .keys()
        .filter_map(|pid| Some((pid.as_u32(), depth(*pid)?)))
        .collect()
}

fn inside(cwd: Option<&str>, project: &Path) -> bool {
    cwd.and_then(|cwd| fs::canonicalize(cwd).ok())
        .is_some_and(|cwd| cwd.starts_with(project))
}

fn codex(clue: &Clue, project: &Path, everywhere: bool) -> Option<Found> {
    let since = UNIX_EPOCH + Duration::from_millis(u64::try_from(clue.created_ms).ok()?);
    let since = since.checked_sub(SLACK)?;
    let mut logs = Vec::new();
    let days = if everywhere { usize::MAX } else { RECENT_DAYS };
    rollouts(&clue.config.join("sessions"), days, since, &mut logs);
    if let Some(file) = &clue.current
        && !logs.iter().any(|(_, path)| path == file)
        && let Ok(at) = fs::metadata(file).and_then(|meta| meta.modified())
    {
        logs.push((at, file.clone()));
    }
    logs.sort_unstable_by_key(|(at, _)| std::cmp::Reverse(*at));
    logs.truncate(CANDIDATES);
    if logs.is_empty() {
        return None;
    }
    let tree = tree(clue.root_pid);
    let mut best: Option<(usize, Found)> = None;
    for (_, file) in logs {
        let Some(id) = codex_session(&file, project) else {
            continue;
        };
        let depth = platform::holders(&file, &tree)
            .iter()
            .filter_map(|pid| tree.get(pid))
            .min()
            .copied();
        // 同一进程打开多份时，取最近写过的那份；列表已按时间从新到旧。
        if let Some(depth) = depth
            && best.as_ref().is_none_or(|(last, _)| depth < *last)
        {
            best = Some((depth, Found { id, file }));
        }
    }
    best.map(|(_, found)| found)
}

/// `sessions/年/月/日/rollout-*.jsonl`。
fn rollouts(root: &Path, days: usize, since: SystemTime, out: &mut Vec<(SystemTime, PathBuf)>) {
    let mut folders = vec![root.to_owned()];
    for _ in 0..3 {
        folders = folders.iter().flat_map(|dir| numbered(dir)).collect();
    }
    folders.sort_unstable();
    for folder in folders.iter().rev().take(days) {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let named = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"));
            // Windows 上文件仍被打开时，目录里列出的时间可能是旧的，要逐个查。
            if named
                && let Ok(meta) = fs::symlink_metadata(&path)
                && meta.is_file()
                && let Ok(at) = meta.modified()
                && at >= since
            {
                out.push((at, path));
            }
        }
    }
}

fn numbered(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter(|entry| {
            let name = entry.file_name();
            let digits = |name: &str| name.bytes().all(|b| b.is_ascii_digit());
            name.to_str().is_some_and(digits) && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
        .collect()
}

/// 读会话头：必须是主会话，编号与文件名一致，目录在项目内。
fn codex_session(file: &Path, project: &Path) -> Option<String> {
    let mut line = Vec::new();
    BufReader::new(File::open(file).ok()?.take(HEADER))
        .read_until(b'\n', &mut line)
        .ok()?;
    let row: Value = serde_json::from_slice(&line).ok()?;
    let meta = &row["payload"];
    let id = meta["id"].as_str().filter(|id| tailer::valid_id(id))?;
    let main = meta["source"]["subagent"].is_null()
        && meta["parent_thread_id"].is_null()
        && meta["parentThreadId"].is_null();
    let named = file.file_stem()?.to_str()?.ends_with(id);
    (row["type"] == "session_meta" && main && named && inside(meta["cwd"].as_str(), project))
        .then(|| id.to_owned())
}

/// Claude Code 为每个进程登记当前会话，`/clear` 之后也会更新。
fn claude(clue: &Clue, project: &Path) -> Option<Found> {
    let entries = fs::read_dir(clue.config.join("sessions")).ok()?;
    let rows: Vec<(u32, String)> = entries
        .take(512)
        .flatten()
        .filter(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "json")
                && entry
                    .metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.len() < 64 * 1024)
        })
        .filter_map(|entry| {
            let row: Value = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            let pid = u32::try_from(row["pid"].as_u64()?).ok()?;
            let id = row["sessionId"].as_str()?;
            inside(row["cwd"].as_str(), project).then(|| (pid, id.to_owned()))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let tree = tree(clue.root_pid);
    let (_, id) = rows
        .into_iter()
        .filter_map(|(pid, id)| Some((*tree.get(&pid)?, id)))
        .min()?;
    // 首次提问之前还没有文件。
    let file = tailer::claude_log(&clue.config, &id)?;
    Some(Found { id, file })
}

#[cfg(windows)]
mod platform {
    use std::{collections::HashMap, os::windows::ffi::OsStrExt, path::Path, ptr};
    use windows_sys::Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS},
        System::RestartManager::{
            CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
            RmStartSession,
        },
    };

    /// 打开着这个文件的进程。只查询，不会关闭或重启任何进程。
    pub(super) fn holders(file: &Path, _: &HashMap<u32, usize>) -> Vec<u32> {
        let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let mut session = 0;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // SAFETY: 缓冲区在调用期间有效，长度与传入的一致；会话成功打开后只关闭一次。
        unsafe {
            if RmStartSession(&mut session, 0, key.as_mut_ptr()) != ERROR_SUCCESS {
                return Vec::new();
            }
            let files = [path.as_ptr()];
            let mut pids = Vec::new();
            if RmRegisterResources(session, 1, files.as_ptr(), 0, ptr::null(), 0, ptr::null())
                == ERROR_SUCCESS
            {
                let mut room = 16u32;
                for _ in 0..3 {
                    let mut list: Vec<RM_PROCESS_INFO> = vec![std::mem::zeroed(); room as usize];
                    let (mut needed, mut count, mut reason) = (0, room, 0);
                    let code = RmGetList(
                        session,
                        &mut needed,
                        &mut count,
                        list.as_mut_ptr(),
                        &mut reason,
                    );
                    if code == ERROR_MORE_DATA {
                        room = needed.saturating_add(8).min(1024);
                        continue;
                    }
                    if code == ERROR_SUCCESS {
                        list.truncate(count as usize);
                        pids.extend(list.iter().map(|info| info.Process.dwProcessId));
                    }
                    break;
                }
            }
            RmEndSession(session);
            pids
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::{collections::HashMap, fs, path::Path};

    pub(super) fn holders(file: &Path, tree: &HashMap<u32, usize>) -> Vec<u32> {
        let Ok(file) = fs::canonicalize(file) else {
            return Vec::new();
        };
        let open = |pid: &&u32| {
            fs::read_dir(format!("/proc/{pid}/fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|fd| fs::read_link(fd.path()).is_ok_and(|target| target == file))
        };
        tree.keys().filter(open).copied().collect()
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod platform {
    use std::{collections::HashMap, path::Path, process::Command};

    pub(super) fn holders(file: &Path, _: &HashMap<u32, usize>) -> Vec<u32> {
        let Ok(output) = Command::new("/usr/sbin/lsof")
            .arg("-t")
            .arg("--")
            .arg(file)
            .output()
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    const A: &str = "018f0012-aaaa-4000-8181-0123456789ab";
    const B: &str = "018f0012-bbbb-4000-8181-0123456789ab";

    fn clue(tool: &str, config: &Path, project: &Path) -> Clue {
        Clue {
            tool: tool.into(),
            config: config.into(),
            project: project.into(),
            root_pid: std::process::id(),
            created_ms: 0,
            current: None,
        }
    }

    fn rollout(config: &Path, day: &str, id: &str, meta: Value) -> (PathBuf, File) {
        let dir = config.join("sessions/2027/01").join(day);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("rollout-2027-01-{day}T00-00-00-{id}.jsonl"));
        let mut file = File::create(&path).unwrap();
        let mut payload = json!({ "id": id });
        payload
            .as_object_mut()
            .unwrap()
            .extend(meta.as_object().unwrap().clone());
        writeln!(file, "{}", json!({"type":"session_meta","payload":payload})).unwrap();
        (path, file)
    }

    #[test]
    fn codex_log_must_be_open_in_this_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let clue = clue("codex", dir.path(), &project);
        let (path, file) = rollout(dir.path(), "02", A, json!({ "cwd": project }));
        // 同目录里更新、但没有被本终端打开的会话不能冒充。
        let (_, other) = rollout(dir.path(), "02", B, json!({ "cwd": project }));
        drop(other);
        assert_eq!(
            find(&clue, false),
            Some(Found {
                id: A.into(),
                file: path
            })
        );
        drop(file);
        assert_eq!(find(&clue, true), None);
    }

    #[test]
    fn codex_skips_subagents_and_other_projects() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        // 名称以项目名开头的旁边目录不算项目内。
        let sibling = dir.path().join("project-two");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let clue = clue("codex", dir.path(), &project);
        let _child = rollout(
            dir.path(),
            "02",
            A,
            json!({ "cwd": project, "source": {"subagent": {"thread_spawn": {}}} }),
        );
        let _outside = rollout(dir.path(), "02", B, json!({ "cwd": sibling }));
        assert_eq!(find(&clue, true), None);
    }

    #[test]
    fn a_resumed_old_codex_session_needs_the_full_search() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        for day in ["10", "11", "12"] {
            fs::create_dir_all(dir.path().join("sessions/2027/01").join(day)).unwrap();
        }
        let _open = rollout(dir.path(), "02", A, json!({ "cwd": project }));
        let clue = clue("codex", dir.path(), &project);
        assert_eq!(find(&clue, false), None);
        assert_eq!(find(&clue, true).unwrap().id, A);
    }

    #[test]
    fn claude_follows_the_session_registered_by_its_process() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let logs = dir.path().join("projects/any");
        let sessions = dir.path().join("sessions");
        for path in [&project, &logs, &sessions] {
            fs::create_dir_all(path).unwrap();
        }
        let clue = clue("claude", dir.path(), &project);
        let register = |pid: u32, id: &str, cwd: &Path| {
            let row = json!({ "pid": pid, "sessionId": id, "cwd": cwd });
            fs::write(sessions.join(format!("{pid}.json")), row.to_string()).unwrap();
        };
        fs::write(logs.join(format!("{B}.jsonl")), "{}\n").unwrap();
        // 别的进程登记的会话不算。
        register(u32::MAX - 1, B, &project);
        assert_eq!(find(&clue, false), None);
        register(std::process::id(), A, &project);
        assert_eq!(find(&clue, false), None, "log is not written yet");
        fs::write(logs.join(format!("{A}.jsonl")), "{}\n").unwrap();
        assert_eq!(find(&clue, false).unwrap().id, A);
        register(std::process::id(), A, dir.path());
        assert_eq!(find(&clue, false), None, "outside the shared project");
    }
}
