//! 应用自身的物理内存统计与优化，口径对齐原版 app_memory.rs。
//!
//! 合计只含主进程；终端里运行的程序是用户负载，单独列出，不计入也不修剪。
//! 孤儿进程只认能证明属于本应用、且父进程已退出的无界面辅助进程。身份信息缺失时跳过，宁可漏判。
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// 刚启动的回调可能仍在交接，存活不足该时长的不判为孤儿。
const ORPHAN_MIN_AGE: u64 = 60;
/// 防止异常的父子映射导致长循环。
const MAX_DEPTH: usize = 64;
/// `main.rs` 中不打开窗口的入口，`__` 开头的回调另行判断。
/// `--open-terminal` 会启动界面，不在此列。
const HELPERS: [&str; 3] = ["--subagent-hook", "--claude-statusline", "--agy-statusline"];

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Group {
    pub(crate) bytes: u64,
    pub(crate) count: usize,
}

impl Group {
    fn add(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        self.count += 1;
    }
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Usage {
    pub(crate) main: Group,
    pub(crate) terminal: Group,
    pub(crate) orphan: Group,
}

#[derive(Default)]
struct Entry {
    pid: u32,
    parent: Option<u32>,
    start: u64,
    exe: Option<String>,
    command: Option<String>,
}

type Entries = HashMap<u32, Entry>;

fn normalized(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    raw.replace('/', "\\").to_lowercase()
}

/// 父进程必须先于子进程启动，否则是 pid 被复用。读不到启动时间时视为仍有父进程。
fn live_parent<'a>(entry: &Entry, all: &'a Entries) -> Option<&'a Entry> {
    let parent = all.get(&entry.parent?)?;
    (entry.start == 0 || parent.start <= entry.start).then_some(parent)
}

fn belongs_to(entry: &Entry, roots: &HashSet<u32>, all: &Entries) -> bool {
    let mut current = entry;
    for _ in 0..MAX_DEPTH {
        if roots.contains(&current.pid) {
            return true;
        }
        let Some(parent) = live_parent(current, all) else {
            return false;
        };
        current = parent;
    }
    false
}

fn orphan_root(entry: &Entry, exe: &str, all: &Entries, now: u64) -> bool {
    entry.exe.as_deref() == Some(exe)
        && entry
            .command
            .as_deref()
            .is_some_and(|arg| arg.starts_with("__") || HELPERS.contains(&arg))
        && entry.start > 0
        && now.saturating_sub(entry.start) >= ORPHAN_MIN_AGE
        && live_parent(entry, all).is_none()
}

/// 当前应用的后代与可清理的孤儿（含其后代），两者不重叠。
fn classify(app: u32, exe: Option<&str>, all: &Entries, now: u64) -> (Vec<u32>, Vec<u32>) {
    let own = HashSet::from([app]);
    let roots: HashSet<_> = exe.map_or_else(HashSet::new, |exe| {
        all.values()
            .filter(|entry| !belongs_to(entry, &own, all) && orphan_root(entry, exe, all, now))
            .map(|entry| entry.pid)
            .collect()
    });
    let mut terminal = Vec::new();
    let mut orphans = Vec::new();
    for entry in all.values().filter(|entry| entry.pid != app) {
        if belongs_to(entry, &own, all) {
            terminal.push(entry.pid);
        } else if !roots.is_empty() && belongs_to(entry, &roots, all) {
            orphans.push(entry.pid);
        }
    }
    (terminal, orphans)
}

fn scan(system: &mut System) -> Option<(Usage, Vec<Pid>)> {
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory().without_tasks(),
    );
    let app = Pid::from_u32(std::process::id());
    let name = system.process(app)?.name().to_os_string();
    // 只为同名进程读取路径与命令行，常规轮询不逐个打开其他进程。
    // 非 Windows 没有优化入口，不展示无法清理的孤儿。
    let candidates: Vec<_> = system
        .processes()
        .iter()
        .filter(|(pid, process)| {
            cfg!(windows) && **pid != app && process.name().eq_ignore_ascii_case(&name)
        })
        .map(|(pid, _)| *pid)
        .collect();
    if !candidates.is_empty() {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&candidates),
            false,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .without_tasks(),
        );
    }
    let entries: Entries = system
        .processes()
        .iter()
        .map(|(pid, process)| {
            let detailed = candidates.contains(pid);
            let entry = Entry {
                pid: pid.as_u32(),
                parent: process.parent().map(Pid::as_u32),
                start: process.start_time(),
                exe: process.exe().filter(|_| detailed).map(normalized),
                command: process
                    .cmd()
                    .get(1)
                    .filter(|_| detailed)
                    .map(|arg| arg.to_string_lossy().into_owned()),
            };
            (entry.pid, entry)
        })
        .collect();
    let exe = std::env::current_exe().ok().map(|path| normalized(&path));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (terminal, orphans) = classify(app.as_u32(), exe.as_deref(), &entries, now);
    let group = |pids: &[u32]| {
        let mut total = Group::default();
        for &pid in pids {
            if let Some(process) = system.process(Pid::from_u32(pid)) {
                total.add(process.memory());
            }
        }
        total
    };
    let usage = Usage {
        main: group(&[app.as_u32()]),
        terminal: group(&terminal),
        orphan: group(&orphans),
    };
    Some((usage, orphans.into_iter().map(Pid::from_u32).collect()))
}

pub(crate) fn measure(system: &mut System) -> Option<Usage> {
    scan(system).map(|(usage, _)| usage)
}

pub(crate) struct Optimized {
    pub(crate) before: Usage,
    pub(crate) after: Usage,
    /// 主进程工作集的下降量加上已结束孤儿进程的工作集。
    pub(crate) freed: u64,
    pub(crate) killed: usize,
}

/// 先结束孤儿进程，再修剪主进程工作集。被修剪的页面再次访问时按需换回。
#[cfg(windows)]
pub(crate) fn optimize() -> Option<Optimized> {
    // 修剪后留出短暂窗口让系统更新计数。
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(400);
    // 每次都用新快照重新判定，不拿轮询时的旧 pid 结束进程。
    let mut system = System::new();
    let (before, orphans) = scan(&mut system)?;
    let mut ended = Group::default();
    for pid in orphans {
        if let Some(process) = system.process(pid)
            && process.kill()
        {
            ended.add(process.memory());
        }
    }
    if !super::windows::resources::trim() && ended.count == 0 {
        return None;
    }
    std::thread::sleep(SETTLE);
    let after = measure(&mut system)?;
    Some(Optimized {
        before,
        after,
        freed: before
            .main
            .bytes
            .saturating_sub(after.main.bytes)
            .saturating_add(ended.bytes),
        killed: ended.count,
    })
}

#[cfg(not(windows))]
pub(crate) fn optimize() -> Option<Optimized> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"c:\app\cli-manager.exe";
    const NOW: u64 = 1_000;

    fn entry(pid: u32, parent: u32, start: u64, command: Option<&str>) -> Entry {
        Entry {
            pid,
            parent: (parent > 0).then_some(parent),
            start,
            exe: command.map(|_| EXE.to_owned()),
            command: command.map(str::to_owned),
        }
    }

    fn classified(entries: Vec<Entry>) -> (Vec<u32>, Vec<u32>) {
        let all = entries.into_iter().map(|e| (e.pid, e)).collect();
        let (mut terminal, mut orphans) = classify(10, Some(EXE), &all, NOW);
        terminal.sort_unstable();
        orphans.sort_unstable();
        (terminal, orphans)
    }

    #[test]
    fn terminal_tree_is_never_an_orphan_and_reused_parents_do_not_count() {
        let result = classified(vec![
            entry(10, 1, 100, None),
            entry(11, 10, 110, None),
            entry(12, 11, 120, Some("__hook")),
            // pid 10 被复用前启动的旧进程，不是本应用的后代。
            entry(13, 10, 50, None),
            entry(14, 99, 120, None),
        ]);
        assert_eq!(result, (vec![11, 12], vec![]));
    }

    #[test]
    fn only_proven_stale_helpers_and_their_children_are_orphans() {
        let mut foreign = entry(26, 99, 200, Some("__hook"));
        foreign.exe = Some(r"d:\other\cli-manager.exe".into());
        let mut unknown = entry(27, 99, 200, Some("__hook"));
        unknown.exe = None;
        let result = classified(vec![
            entry(10, 1, 100, None),
            entry(20, 99, 200, Some("__hook")),
            entry(21, 20, 210, None),
            entry(22, 99, 200, Some("--subagent-hook")),
            // 另一个界面实例、资源管理器入口、刚启动、读不到启动时间、仍有父进程。
            entry(23, 99, 200, Some("--open-terminal")),
            entry(24, 99, 950, Some("__hook")),
            entry(25, 99, 0, Some("__hook")),
            foreign,
            unknown,
            entry(28, 1, 5, None),
            entry(29, 28, 200, Some("__hook")),
            // 父 pid 已被更晚启动的进程复用。
            entry(30, 24, 300, Some("--claude-statusline")),
        ]);
        assert_eq!(result, (vec![], vec![20, 21, 22, 30]));
    }

    #[test]
    fn paths_compare_without_prefix_case_or_slash_differences() {
        assert_eq!(normalized(Path::new(r"\\?\C:\App\CLI-Manager.exe")), EXE);
        assert_eq!(normalized(Path::new("C:/App/cli-manager.EXE")), EXE);
    }

    #[test]
    fn real_scan_reports_this_process() {
        let usage = measure(&mut System::new()).unwrap();
        assert_eq!(usage.main.count, 1);
        assert!(usage.main.bytes > 0);
    }
}
