//! Git reads and guarded local changes. Paths are project-relative.

mod commit;
mod remote;
mod staging;
mod wsl;
pub(super) use commit::CommitPlan;
pub(super) use remote::{BranchEdit, Target};
pub(super) use staging::{Action, IndexEdit};

use crate::remote::place::{Place, is_remote};
use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

const OUTPUT_LIMIT: usize = 384 * 1024;
const FILE_LIMIT: usize = 4096;
const LINE_LIMIT: usize = 3000;
pub(super) const COMMIT_LIMIT: usize = 200;
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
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
    Timeout,
    Failed,
    // 以下只出现在远程项目上。
    Offline,
    ReadOnly,
    Unsupported,
    Unshared,
    BranchScope,
    BranchName,
    BranchExists,
    SwitchFailed,
    Discard,
}

type Result<T> = std::result::Result<T, Fault>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Staged,
    Working,
    Untracked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineStats {
    Counts { added: u64, removed: u64 },
    Binary,
    NotApplicable,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub path: PathBuf,
    pub group: Group,
    pub mark: &'static str,
    pub stats: LineStats,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Item {
    Heading(Group, usize),
    File(Change),
}

/// When a snapshot was taken. A file written later no longer matches it.
#[derive(Clone, Debug)]
enum Checked {
    Local(SystemTime),
    // 对方的时钟，只原样带回：本机的时间精度可能更低。
    Remote(String),
}

#[derive(Debug, Default)]
pub(super) struct Snapshot {
    pub branch: String,
    pub initial: bool,
    pub items: Vec<Item>,
    pub marks: HashMap<PathBuf, &'static str>,
    pub clipped: bool,
    head: String,
    checked_at: Option<Checked>,
    records: HashMap<PathBuf, String>,
    subproject: bool,
}

impl Snapshot {
    pub(super) fn branch_label(&self) -> Option<&str> {
        match self.branch.as_str() {
            "" => None,
            "(detached)" => valid_hash(&self.head).then(|| &self.head[..8]),
            name => Some(name),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct History {
    pub branches: Vec<String>,
    pub worktrees: Vec<String>,
    pub commits: Vec<Commit>,
    pub tip: String,
    pub more: bool,
    pub clipped: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub subject: String,
    pub author: String,
    pub date: String,
}

#[derive(Debug, Default)]
pub(super) struct CommitFiles {
    pub files: Vec<CommitFile>,
    pub clipped: bool,
}

#[derive(Debug, Clone)]
pub(super) struct CommitFile {
    pub path: PathBuf,
    pub mark: &'static str,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Default)]
pub(super) struct Patch {
    pub lines: Vec<String>,
    pub widest: usize,
    pub added: usize,
    pub removed: usize,
    pub clipped: bool,
    pub binary: bool,
}

fn git(dir: &Path) -> Result<Command> {
    if is_remote(dir) {
        return Err(Fault::InvalidPath);
    }
    let place = wsl::place(dir);
    let (mut cmd, null) = if let Some(place) = &place {
        (wsl::git(place)?, "/dev/null")
    } else {
        let root = dir.canonicalize().map_err(|_| Fault::InvalidPath)?;
        let mut cmd = crate::platform::git_command(&root).ok_or(Fault::MissingGit)?;
        // A shell that launched CLI-Manager may have inherited another repository's index/config.
        for (key, _) in env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        let null = crate::platform::NULL_DEVICE;
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("LC_ALL", "C");
        (cmd, null)
    };
    cmd.args(["--no-pager", "--no-optional-locks", "--literal-pathspecs"])
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"])
        .args(["-c", &format!("core.hooksPath={null}"), "-C"])
        .arg(place.as_ref().map_or(dir, |place| Path::new(&place.dir)))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    Ok(cmd)
}

struct Output {
    bytes: Vec<u8>,
    clipped: bool,
    code: Option<i32>,
}

// Drain only the allowed bytes. Once full, stop Git rather than waiting on a full pipe.
fn run(command: &mut Command, stop: &AtomicBool) -> Result<Output> {
    if stop.load(Ordering::Relaxed) {
        return Err(Fault::Failed);
    }
    let mut child = command.spawn().map_err(|_| Fault::Failed)?;
    let pipe = child.stdout.take().ok_or(Fault::Failed)?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.take(OUTPUT_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let started = Instant::now();
    while !reader.is_finished() {
        if stop.load(Ordering::Relaxed) || started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fault::Timeout);
        }
        thread::sleep(Duration::from_millis(10));
    }
    let data = reader
        .join()
        .map_err(|_| Fault::Failed)
        .and_then(|r| r.map_err(|_| Fault::Failed));
    if !data.as_ref().is_ok_and(|bytes| bytes.len() <= OUTPUT_LIMIT) {
        let _ = child.kill();
    }
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|_| Fault::Failed)? {
            break status;
        }
        if stop.load(Ordering::Relaxed) || started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fault::Timeout);
        }
        thread::sleep(Duration::from_millis(10));
    };
    let mut bytes = data?;
    let clipped = bytes.len() > OUTPUT_LIMIT;
    bytes.truncate(OUTPUT_LIMIT);
    Ok(Output {
        bytes,
        clipped,
        code: status.code(),
    })
}

fn check_repo(dir: &Path, stop: &AtomicBool) -> Result<String> {
    if is_remote(dir) {
        return Err(Fault::InvalidPath);
    }
    let inside = wsl::place(dir).is_some();
    if !dir.is_absolute() || !inside && !dir.is_dir() {
        return Err(Fault::InvalidPath);
    }
    let prefix = run(git(dir)?.args(["rev-parse", "--show-prefix"]), stop)?;
    // env 找不到程序时的约定退出码。
    if inside && prefix.code == Some(127) {
        return Err(Fault::MissingGit);
    }
    if prefix.code != Some(0) || prefix.clipped {
        return Err(Fault::NoRepository);
    }
    // Even git status may invoke a user-defined clean/process driver. Refuse these
    // repositories rather than silently running code or displaying a misleading diff.
    let filters = run(
        git(dir)?.args([
            "config",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|smudge|process)$",
        ]),
        stop,
    )?;
    match filters.code {
        Some(1) if !filters.clipped => (),
        Some(0) => return Err(Fault::Filters),
        _ => return Err(Fault::Failed),
    }
    Ok(std::str::from_utf8(&prefix.bytes)
        .map_err(|_| Fault::InvalidPath)?
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

fn valid_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| {
            matches!(part, Component::Normal(name)
            if !name.eq_ignore_ascii_case(".git") && !name.to_string_lossy().contains(':'))
        })
}

fn valid_hash(hash: &str) -> bool {
    matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

// Only expose complete fields when the output cap stops Git in mid-record.
fn fields(out: &Output, separator: u8) -> Result<impl Iterator<Item = &[u8]>> {
    if !out.clipped && out.code != Some(0) {
        return Err(Fault::Failed);
    }
    Ok(out
        .bytes
        .split_inclusive(move |&b| b == separator)
        .filter_map(move |field| field.strip_suffix(&[separator])))
}

pub(super) fn history(dir: &Path, branch: Option<&str>, stop: &AtomicBool) -> Result<History> {
    if let Some(place) = Place::parse(dir) {
        return remote::history(&place, branch, stop);
    }
    history_page(dir, branch, None, 0, COMMIT_LIMIT, stop)
}

// Page offsets count complete records, not requested rows: the byte budget may
// end a page early. Never apply a previous offset to a different branch tip.
pub(super) fn history_page(
    dir: &Path,
    branch: Option<&str>,
    expected: Option<&str>,
    offset: usize,
    size: usize,
    stop: &AtomicBool,
) -> Result<History> {
    let size = size.clamp(1, COMMIT_LIMIT);
    check_repo(dir, stop)?;
    let refs = run(
        git(dir)?.args([
            "for-each-ref",
            "--sort=refname",
            "--format=%(objectname)%00%(*objectname)%00%(refname)",
            "refs/heads/",
            "refs/remotes/",
            "refs/tags/",
        ]),
        stop,
    )?;
    let mut data = History::default();
    let labels = parse_refs(&refs, branch, &mut data)?;
    let trees = run(
        git(dir)?.args(["worktree", "list", "--porcelain", "-z"]),
        stop,
    )?;
    parse_worktrees(&trees, &mut data)?;

    // Resolve annotated tags as commits and pin this query to a single revision. An unborn
    // branch has a symbolic HEAD but no corresponding object; it is an empty log, not a fault.
    let revision = format!("{}^{{commit}}", branch.unwrap_or("HEAD"));
    let tip = run(
        git(dir)?.args([
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &revision,
        ]),
        stop,
    )?;
    if branch.is_none() && tip.code == Some(1) && !tip.clipped {
        let head = run(git(dir)?.args(["symbolic-ref", "--quiet", "HEAD"]), stop)?;
        if head.code == Some(0) && !head.clipped {
            let name = std::str::from_utf8(&head.bytes)
                .map_err(|_| Fault::Failed)?
                .trim_end();
            if !data.branches.iter().any(|item| item == name) {
                return Ok(data);
            }
        }
    }
    let hash = std::str::from_utf8(&tip.bytes)
        .map_err(|_| Fault::Failed)?
        .trim_end();
    if tip.code != Some(0) || tip.clipped || !valid_hash(hash) {
        return Err(Fault::Failed);
    }
    if expected.is_some_and(|tip| tip != hash) {
        return Err(Fault::Changed);
    }
    data.tip = hash.to_owned();
    let log = run(
        git(dir)?.args([
            "log",
            &format!("--skip={offset}"),
            &format!("--max-count={}", size + 1),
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
        ]),
        stop,
    )?;
    parse_log(&log, labels, size, &mut data)?;
    Ok(data)
}

/// Returns the names pointing at each commit, for [`parse_log`].
fn parse_refs<'a>(
    refs: &'a Output,
    branch: Option<&str>,
    data: &mut History,
) -> Result<HashMap<&'a str, Vec<String>>> {
    data.clipped |= refs.clipped;
    // A comma or parenthesis is valid in a ref name. Use NUL fields and object IDs rather
    // than splitting the human-readable %D decoration; annotated tags need the peeled ID.
    let mut labels: HashMap<&str, Vec<String>> = HashMap::new();
    for record in fields(refs, b'\n')? {
        let Ok(record) = std::str::from_utf8(record) else {
            data.clipped = true;
            continue;
        };
        if data.branches.len() == FILE_LIMIT {
            data.clipped = true;
            break;
        }
        let mut parts = record.trim_end_matches('\r').splitn(3, '\0');
        let (Some(oid), Some(peeled), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(Fault::Failed);
        };
        let oid = if peeled.is_empty() { oid } else { peeled };
        let short = ["refs/heads/", "refs/remotes/", "refs/tags/"]
            .into_iter()
            .find_map(|prefix| name.strip_prefix(prefix))
            .ok_or(Fault::Failed)?;
        if !valid_hash(oid) || short.is_empty() {
            return Err(Fault::Failed);
        }
        labels.entry(oid).or_default().push(short.to_owned());
        data.branches.push(name.to_owned());
    }
    // A selection must still match an enumerated ref, never a free-form revision expression.
    if branch.is_some_and(|selected| !data.branches.iter().any(|name| name == selected)) {
        return Err(Fault::InvalidPath);
    }
    Ok(labels)
}

fn parse_worktrees(trees: &Output, data: &mut History) -> Result<()> {
    data.clipped |= trees.clipped;
    for field in fields(trees, 0)? {
        let Some(path) = field.strip_prefix(b"worktree ") else {
            continue;
        };
        if data.worktrees.len() == FILE_LIMIT {
            data.clipped = true;
            break;
        }
        data.worktrees
            .push(String::from_utf8_lossy(path).into_owned());
    }
    Ok(())
}

fn parse_log(
    log: &Output,
    mut labels: HashMap<&str, Vec<String>>,
    size: usize,
    data: &mut History,
) -> Result<()> {
    data.more = log.clipped;
    let mut tokens = fields(log, 0)?;
    while let Some(hash) = tokens.next() {
        if data.commits.len() == size {
            data.more = true;
            break;
        }
        let (Some(parents), Some(author), Some(date), Some(subject)) =
            (tokens.next(), tokens.next(), tokens.next(), tokens.next())
        else {
            if log.clipped {
                break;
            }
            return Err(Fault::Failed);
        };
        let hash = std::str::from_utf8(hash).map_err(|_| Fault::Failed)?;
        let parents: Vec<_> = std::str::from_utf8(parents)
            .map_err(|_| Fault::Failed)?
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect();
        if !valid_hash(hash) || !parents.iter().all(|parent| valid_hash(parent)) {
            return Err(Fault::Failed);
        }
        let mut display = |field: &[u8]| {
            let mut text = String::from_utf8_lossy(field).replace(char::is_control, " ");
            if let Some((offset, _)) = text.char_indices().nth(2048) {
                text.truncate(offset);
                text.push('…');
                data.clipped = true;
            }
            text
        };
        data.commits.push(Commit {
            hash: hash.into(),
            parents,
            refs: labels.remove(hash).unwrap_or_default(),
            subject: display(subject),
            author: display(author),
            date: display(date),
        });
    }
    if data.commits.is_empty() && data.more {
        data.more = false;
        data.clipped = true;
    }
    Ok(())
}

pub(super) fn commit_files(dir: &Path, hash: &str, stop: &AtomicBool) -> Result<CommitFiles> {
    if !valid_hash(hash) {
        return Err(Fault::InvalidPath);
    }
    if let Some(place) = Place::parse(dir) {
        return remote::commit_files(&place, hash, stop);
    }
    check_repo(dir, stop)?;
    // --relative is for presentation; the separate literal pathspec actually limits the query.
    let read = |format: &str| {
        run(
            git(dir)?.args([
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
                hash,
                "--",
                ".",
            ]),
            stop,
        )
    };
    let status = read("--name-status")?;
    let counts = read("--numstat")?;
    parse_commit_files(&status, &counts)
}

fn parse_commit_files(status: &Output, counts: &Output) -> Result<CommitFiles> {
    let mut detail = CommitFiles {
        clipped: status.clipped || counts.clipped,
        ..Default::default()
    };
    // The two commands can hit separate byte limits. Pair exact paths, not output indices,
    // and do not report a missing pair as a binary file. Tabs in filenames are significant.
    let mut stats = HashMap::new();
    for record in fields(counts, 0)? {
        if stats.len() == FILE_LIMIT {
            detail.clipped = true;
            break;
        }
        let mut parts = std::str::from_utf8(record)
            .map_err(|_| Fault::InvalidPath)?
            .splitn(3, '\t');
        let (Some(plus), Some(minus), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(Fault::Failed);
        };
        let totals = if (plus, minus) == ("-", "-") {
            (None, None)
        } else {
            (
                Some(plus.parse::<u64>().map_err(|_| Fault::Failed)?),
                Some(minus.parse::<u64>().map_err(|_| Fault::Failed)?),
            )
        };
        if stats.insert(path, totals).is_some() {
            return Err(Fault::Failed);
        }
    }
    let mut tokens = fields(status, 0)?;
    while let Some(mark) = tokens.next() {
        if detail.files.len() == FILE_LIMIT {
            detail.clipped = true;
            break;
        }
        let Some(path) = tokens.next() else {
            if status.clipped {
                break;
            }
            return Err(Fault::Failed);
        };
        let mark = match mark {
            b"A" => "A",
            b"D" => "D",
            b"M" => "M",
            b"T" => "T",
            _ => return Err(Fault::Failed),
        };
        let path = std::str::from_utf8(path).map_err(|_| Fault::InvalidPath)?;
        if !valid_path(Path::new(path)) {
            return Err(Fault::InvalidPath);
        }
        let Some((added, removed)) = stats.remove(path) else {
            if detail.clipped {
                continue;
            }
            return Err(Fault::Failed);
        };
        detail.files.push(CommitFile {
            path: path.into(),
            mark,
            added,
            removed,
        });
    }
    if !detail.clipped && !stats.is_empty() {
        return Err(Fault::Failed);
    }
    Ok(detail)
}

pub(super) fn scan(dir: &Path, stop: &AtomicBool) -> Result<Snapshot> {
    if let Some(place) = Place::parse(dir) {
        return remote::scan(&place, stop);
    }
    scan_path(dir, Path::new("."), stop)
}

fn scan_path(dir: &Path, path: &Path, stop: &AtomicBool) -> Result<Snapshot> {
    let checked_at = match wsl::place(dir) {
        Some(place) => wsl::now(&place)?,
        None => SystemTime::now(),
    };
    let prefix = check_repo(dir, stop)?;
    let output = run(
        git(dir)?
            .args([
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--no-ahead-behind",
                "--no-renames",
                "--untracked-files=all",
                "--ignore-submodules=all",
                "--",
            ])
            .arg(wsl::argument(dir, path)),
        stop,
    )?;
    if !output.clipped && output.code != Some(0) {
        return Err(Fault::Failed);
    }
    let mut snapshot = parse_status(output, &prefix)?;
    let staged = run_numstat(dir, path, true, stop);
    let working = run_numstat(dir, path, false, stop);
    apply_numstat(&mut snapshot, &staged, &working);
    snapshot.checked_at = Some(Checked::Local(checked_at));
    Ok(snapshot)
}

fn apply_numstat(
    snapshot: &mut Snapshot,
    staged: &Result<HashMap<PathBuf, LineStats>>,
    working: &Result<HashMap<PathBuf, LineStats>>,
) {
    for item in &mut snapshot.items {
        let Item::File(change) = item else { continue };
        if change.group == Group::Untracked || change.mark == "U" {
            change.stats = LineStats::NotApplicable;
            continue;
        }
        let result = match change.group {
            Group::Staged => staged,
            Group::Working => working,
            Group::Untracked => unreachable!(),
        };
        change.stats = result
            .as_ref()
            .ok()
            .and_then(|map| map.get(&change.path).copied())
            .unwrap_or(LineStats::Unavailable);
    }
}

fn run_numstat(
    dir: &Path,
    path: &Path,
    staged: bool,
    stop: &AtomicBool,
) -> Result<HashMap<PathBuf, LineStats>> {
    let mut command = git(dir)?;
    command.args([
        "diff",
        "--relative",
        "--numstat",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
    ]);
    if staged {
        command.arg("--cached");
    }
    let output = run(command.arg("--").arg(wsl::argument(dir, path)), stop)?;
    // Unlike porcelain status, --relative already strips the project prefix.
    parse_numstat(&output)
}

fn parse_numstat(output: &Output) -> Result<HashMap<PathBuf, LineStats>> {
    let mut stats = HashMap::new();
    // Git's -z numstat records are NUL-delimited. Keep the path field intact:
    // paths may contain tabs, spaces, or non-ASCII characters. A truncated final
    // record must never be mistaken for another complete path.
    if !output.clipped && !output.bytes.is_empty() && !output.bytes.ends_with(&[0]) {
        return Err(Fault::Failed);
    }
    for record in fields(output, 0)? {
        if record.is_empty() {
            continue;
        }
        let Some(first_tab) = record.iter().position(|byte| *byte == b'\t') else {
            if output.clipped {
                break;
            }
            return Err(Fault::Failed);
        };
        let rest = &record[first_tab + 1..];
        let Some(second_tab) = rest.iter().position(|byte| *byte == b'\t') else {
            if output.clipped {
                break;
            }
            return Err(Fault::Failed);
        };
        let added = &record[..first_tab];
        let removed = &rest[..second_tab];
        let path_bytes = &rest[second_tab + 1..];
        // With -z and rename detection disabled, a pathname is the remainder of
        // this NUL record. Refuse ambiguous records rather than splitting a name.
        if path_bytes.is_empty() {
            if output.clipped {
                break;
            }
            return Err(Fault::Failed);
        }
        let stat = if added == b"-" && removed == b"-" {
            LineStats::Binary
        } else {
            let added = std::str::from_utf8(added)
                .map_err(|_| Fault::Failed)?
                .parse::<u64>()
                .map_err(|_| Fault::Failed)?;
            let removed = std::str::from_utf8(removed)
                .map_err(|_| Fault::Failed)?
                .parse::<u64>()
                .map_err(|_| Fault::Failed)?;
            LineStats::Counts { added, removed }
        };
        let path = std::str::from_utf8(path_bytes).map_err(|_| Fault::InvalidPath)?;
        let path = PathBuf::from(path);
        if !valid_path(&path) {
            return Err(Fault::InvalidPath);
        }
        if stats.insert(path, stat).is_some() {
            return Err(Fault::Failed);
        }
    }
    Ok(stats)
}

fn parse_status(mut out: Output, prefix: &str) -> Result<Snapshot> {
    let mut snapshot = Snapshot {
        clipped: out.clipped,
        subproject: !prefix.is_empty(),
        ..Default::default()
    };
    if out.clipped {
        out.bytes
            .truncate(out.bytes.iter().rposition(|&b| b == 0).unwrap_or_default());
    }
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    for record in out.bytes.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let Ok(record) = std::str::from_utf8(record) else {
            snapshot.clipped = true;
            continue;
        };
        if let Some(name) = record.strip_prefix("# branch.head ") {
            snapshot.branch = name.to_owned();
        } else if let Some(hash) = record.strip_prefix("# branch.oid ") {
            snapshot.initial = hash == "(initial)";
            snapshot.head = hash.to_owned();
        }
        if record.starts_with('#') {
            continue;
        }
        if snapshot.marks.len() >= FILE_LIMIT {
            snapshot.clipped = true;
            break;
        }
        // Porcelain v2 emits NUL-terminated records. Only metadata fields are space-separated.
        let (name, staged, working, unknown) = if let Some(name) = record.strip_prefix("? ") {
            (name, None, None, true)
        } else if record.starts_with("u ") {
            (
                record.splitn(11, ' ').nth(10).ok_or(Fault::Failed)?,
                None,
                Some("U"),
                false,
            )
        } else if record.starts_with("1 ") {
            let flag = |b| match b {
                b'A' => Some("A"),
                b'D' => Some("D"),
                b'M' => Some("M"),
                b'T' => Some("T"),
                _ => None,
            };
            let path = record.splitn(9, ' ').nth(8).ok_or(Fault::Failed)?;
            (
                path,
                flag(record.as_bytes()[2]),
                flag(record.as_bytes()[3]),
                false,
            )
        } else {
            return Err(Fault::Failed);
        };
        let path = PathBuf::from(name.strip_prefix(prefix).ok_or(Fault::InvalidPath)?);
        if !valid_path(&path) {
            return Err(Fault::InvalidPath);
        }
        // A deleted index entry can coexist with an untracked file at the same path.
        // Keep both records: one change must never be mistaken for the other.
        let state = snapshot.records.entry(path.clone()).or_default();
        state.push_str(record);
        state.push('\0');
        for (group, mark) in [
            (Group::Staged, staged),
            (Group::Working, working),
            (Group::Untracked, unknown.then_some("?")),
        ] {
            if let Some(mark) = mark {
                snapshot.marks.insert(path.clone(), mark);
                groups[group as usize].push(Item::File(Change {
                    path: path.clone(),
                    group,
                    mark,
                    stats: LineStats::Unavailable,
                }));
            }
        }
    }
    for (group, entries) in [Group::Staged, Group::Working, Group::Untracked]
        .into_iter()
        .zip(groups)
    {
        if !entries.is_empty() {
            snapshot.items.push(Item::Heading(group, entries.len()));
            snapshot.items.extend(entries);
        }
    }
    Ok(snapshot)
}

pub(super) fn diff(dir: &Path, item: &Change, stop: &AtomicBool) -> Result<Patch> {
    if !valid_path(&item.path) || item.group == Group::Untracked {
        return Err(Fault::InvalidPath);
    }
    if let Some(place) = Place::parse(dir) {
        return remote::diff(&place, item, stop);
    }
    check_repo(dir, stop)?;
    if let Some(place) = wsl::place(dir) {
        wsl::modified(&place, &item.path)?;
    } else {
        let mut absolute = dir.to_path_buf();
        for part in item.path.components() {
            absolute.push(part);
            match fs::symlink_metadata(&absolute) {
                Ok(meta) if crate::files::is_link(&meta) => return Err(Fault::InvalidPath),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => return Err(Fault::InvalidPath),
            }
        }
    }
    let mut cmd = git(dir)?;
    cmd.args([
        "diff",
        "--relative",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--ignore-submodules=all",
        "--unified=3",
    ]);
    if item.group == Group::Staged {
        cmd.arg("--cached");
    }
    let out = run(cmd.arg("--").arg(wsl::argument(dir, &item.path)), stop)?;
    if !out.clipped && out.code != Some(0) {
        return Err(Fault::Failed);
    }
    Ok(parse_patch(out))
}

fn parse_patch(out: Output) -> Patch {
    let mut patch = Patch {
        clipped: out.clipped,
        ..Default::default()
    };
    let mut width = 0;
    for line in String::from_utf8_lossy(&out.bytes).lines() {
        if patch.lines.len() == LINE_LIMIT {
            patch.clipped = true;
            break;
        }
        if line.starts_with("Binary files ") {
            patch.binary = true;
            break;
        }
        if patch.lines.is_empty() && !line.starts_with("@@") {
            continue;
        }
        patch.added += usize::from(line.starts_with('+'));
        patch.removed += usize::from(line.starts_with('-'));
        let mut text = line.replace('\t', "    ");
        if let Some((off, _)) = text.char_indices().nth(2048) {
            text.truncate(off);
            text.push('…');
            patch.clipped = true;
        }
        if text.len() > width {
            patch.widest = patch.lines.len();
            width = text.len();
        }
        patch.lines.push(text);
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn setup(dir: &Path, args: &[&str]) {
        let output = git(dir)
            .unwrap()
            .args([
                "-c",
                "user.name=CLI-Manager test",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub(super) fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), &["init", "-q", "-b", "main"]);
        dir
    }

    fn edit(dir: &Path, group: Group, name: &str) -> IndexEdit {
        let state = scan(dir, &AtomicBool::default()).unwrap();
        let change = state
            .items
            .iter()
            .find_map(|item| match item {
                Item::File(change) if change.group == group && change.path == Path::new(name) => {
                    Some(change)
                }
                _ => None,
            })
            .unwrap();
        IndexEdit::prepare(&state, change).unwrap()
    }

    #[test]
    fn stage_and_unstage_literal_single_path_before_first_commit() {
        let repo = repo();
        let dir = repo.path().join("子 项目");
        let stop = AtomicBool::default();
        fs::create_dir(&dir).unwrap();
        let name = "-样例[1].txt";
        fs::write(dir.join(name), "selected").unwrap();
        fs::write(dir.join("-样例1.txt"), "untouched").unwrap();
        fs::write(repo.path().join("outside"), "unrelated").unwrap();
        edit(&dir, Group::Untracked, name)
            .apply(&dir, &stop)
            .unwrap();
        let staged = scan(&dir, &stop).unwrap();
        assert!(staged.initial);
        assert_eq!(staged.marks[Path::new(name)], "A");
        assert_eq!(staged.marks[Path::new("-样例1.txt")], "?");
        edit(&dir, Group::Staged, name).apply(&dir, &stop).unwrap();
        let result = scan(repo.path(), &stop).unwrap();
        assert_eq!(result.marks.len(), 3);
        assert!(result.marks.values().all(|mark| *mark == "?"));
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "selected");
    }

    #[test]
    fn index_edits_preserve_worktree_partial_edits_deletions_and_other_staged_files() {
        let repo = repo();
        let root = repo.path();
        let stop = AtomicBool::default();
        let file = root.join("tracked");
        fs::write(&file, "original\n").unwrap();
        setup(root, &["add", "."]);
        setup(root, &["commit", "-qm", "seed"]);
        fs::write(root.join("other"), "addition").unwrap();
        setup(root, &["add", "other"]);
        fs::write(&file, "index update\n").unwrap();
        edit(root, Group::Working, "tracked")
            .apply(root, &stop)
            .unwrap();
        fs::write(&file, "later edits\n").unwrap();
        let revert = edit(root, Group::Staged, "tracked");
        assert!(revert.partial);
        revert.apply(root, &stop).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "later edits\n");
        assert!(!edit(root, Group::Working, "tracked").partial);
        fs::remove_file(&file).unwrap();
        edit(root, Group::Working, "tracked")
            .apply(root, &stop)
            .unwrap();
        edit(root, Group::Staged, "tracked")
            .apply(root, &stop)
            .unwrap();
        assert!(!file.exists());
        let state = scan(root, &stop).unwrap();
        assert_eq!(state.marks[Path::new("other")], "A");
        assert_eq!(state.marks[Path::new("tracked")], "D");
        assert!(!edit(root, Group::Working, "tracked").partial);
    }

    #[test]
    fn refusal_paths_preserve_other_git_writer_and_never_stage_replacement_directory() {
        let repo = repo();
        let root = repo.path();
        let stop = AtomicBool::default();
        let file = root.join("change");
        fs::write(&file, "first").unwrap();
        let request = edit(root, Group::Untracked, "change");
        assert!(request.apply(root, &AtomicBool::new(true)).is_err());
        let lock = root.join(".git/index.lock");
        fs::write(&lock, "other process").unwrap();
        assert_eq!(request.apply(root, &stop), Err(Fault::IndexUpdate));
        assert_eq!(fs::read_to_string(&lock).unwrap(), "other process");
        fs::remove_file(lock).unwrap();
        setup(root, &["add", "change"]);
        assert_eq!(request.apply(root, &stop), Err(Fault::Changed));
        let stale = edit(root, Group::Staged, "change");
        fs::write(&file, "replacement").unwrap();
        setup(root, &["add", "change"]);
        let index = root.join(".git/index");
        let expected = fs::read(&index).unwrap();
        assert_eq!(stale.apply(root, &stop), Err(Fault::Changed));
        let pending = edit(root, Group::Staged, "change");
        setup(root, &["config", "filter.example.clean", "unavailable"]);
        assert_eq!(pending.apply(root, &stop), Err(Fault::Filters));
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        fs::write(file.join("nested"), "nested").unwrap();
        assert_eq!(pending.apply(root, &stop), Err(Fault::InvalidPath));
        assert_eq!(fs::read(&index).unwrap(), expected);
    }

    #[test]
    fn history_handles_unborn_head_local_refs_and_project_scope() {
        let repo = repo();
        let root = repo.path();
        let stop = AtomicBool::default();
        let empty = history(root, None, &stop).unwrap();
        assert!(empty.commits.is_empty() && empty.branches.is_empty() && !empty.clipped);
        let project = root.join("子 项目[1]");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("file"), "initial").unwrap();
        setup(root, &["add", "."]);
        setup(root, &["commit", "-qm", "seed"]);
        setup(root, &["branch", "topic"]);
        setup(root, &["update-ref", "refs/remotes/origin/topic", "HEAD"]);
        setup(root, &["tag", "-a", "v1,test", "-m", "annotated"]);
        let linked = tempfile::tempdir().unwrap();
        // Exercise a non-canonical spelling even on runners without macOS's
        // /var -> /private/var temporary-directory alias.
        let nested = linked.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let other = nested.join("..").join("linked tree");
        setup(
            root,
            &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
        );
        fs::write(root.join("outside"), "not in log").unwrap();
        setup(root, &["add", "."]);
        setup(root, &["commit", "-qm", "outside"]);
        fs::write(project.join("file"), "updated").unwrap();
        setup(root, &["commit", "-qam", "next | 本地提交"]);

        let first = history_page(&project, None, None, 0, 1, &stop).unwrap();
        assert!(first.more && !first.clipped);
        let second = history_page(&project, None, Some(&first.tip), 1, 1, &stop).unwrap();
        assert!(!second.more);
        assert_eq!(second.commits[0].subject, "seed");
        assert_ne!(first.commits[0].hash, second.commits[0].hash);
        assert_eq!(
            history_page(&project, None, Some("changed"), 1, 1, &stop).unwrap_err(),
            Fault::Changed
        );
        let data = history(&project, None, &stop).unwrap();
        assert_eq!(
            data.branches,
            [
                "refs/heads/main",
                "refs/heads/topic",
                "refs/remotes/origin/topic",
                "refs/tags/v1,test",
            ]
        );
        let expected = other.canonicalize().unwrap();
        assert!(data.worktrees.iter().any(|p| {
            let path = Path::new(p);
            path.is_absolute() && path.canonicalize().is_ok_and(|actual| actual == expected)
        }));
        assert!(!data.clipped);
        assert_eq!(data.commits.len(), 2);
        assert_eq!(data.commits[0].subject, "next | 本地提交");
        assert_eq!(data.commits[0].author, "CLI-Manager test");
        assert_eq!(data.commits[0].date.len(), 19);
        assert_eq!(&data.commits[0].date[4..5], "/");
        assert_eq!(&data.commits[0].date[13..14], ":");
        assert_eq!(&data.commits[0].date[16..17], ":");
        assert_eq!(data.commits[0].parents.len(), 1);
        assert!(valid_hash(&data.commits[0].parents[0]));
        assert!(data.commits[1].parents.is_empty());
        assert_eq!(data.commits[0].refs, ["main"]);
        assert_eq!(data.commits[1].refs, ["topic", "origin/topic", "v1,test"]);
        for branch in &data.branches[1..] {
            let previous = history(&project, Some(branch), &stop).unwrap();
            assert_eq!(previous.commits.len(), 1);
            assert_eq!(previous.commits[0].hash, data.commits[1].hash);
        }
        for invalid in ["--all", "refs/heads/main~1", "refs/heads/absent"] {
            assert_eq!(
                history(&project, Some(invalid), &stop).unwrap_err(),
                Fault::InvalidPath
            );
        }
        assert_eq!(
            history(root, None, &AtomicBool::new(true)).unwrap_err(),
            Fault::Failed
        );
    }

    #[test]
    fn commit_files_include_root_and_only_selected_project_relative_changes() {
        let repo = repo();
        let root = repo.path();
        let project = root.join("child");
        fs::create_dir(&project).unwrap();
        let stop = AtomicBool::default();
        fs::write(project.join("a file"), "initial").unwrap();
        fs::write(project.join("before"), "deleted").unwrap();
        fs::write(root.join("outside"), "initial").unwrap();
        setup(root, &["add", "."]);
        setup(root, &["commit", "-qm", "initial"]);
        fs::write(project.join("a file"), "modified\nsecond line\n").unwrap();
        fs::remove_file(project.join("before")).unwrap();
        fs::write(project.join("sample.bin"), [0, 1, 2]).unwrap();
        fs::write(project.join("中文.txt"), "added").unwrap();
        fs::write(root.join("outside"), "outside").unwrap();
        setup(root, &["add", "-A"]);
        setup(root, &["commit", "-qm", "update"]);
        let index = fs::read(root.join(".git/index")).unwrap();
        let log = history(&project, None, &stop).unwrap();
        assert_eq!(log.commits[0].parents[0], log.commits[1].hash);
        let initial = commit_files(&project, &log.commits[1].hash, &stop).unwrap();
        assert!(!initial.clipped);
        assert_eq!(initial.files.len(), 2);
        assert!(
            initial
                .files
                .iter()
                .all(|f| f.mark == "A" && f.added == Some(1) && f.removed == Some(0))
        );
        let detail = commit_files(&project, &log.commits[0].hash, &stop).unwrap();
        assert!(!detail.clipped);
        assert_eq!(detail.files.len(), 4);
        for (name, mark, added, removed) in [
            ("a file", "M", Some(2), Some(1)),
            ("before", "D", Some(0), Some(1)),
            ("sample.bin", "A", None, None),
            ("中文.txt", "A", Some(1), Some(0)),
        ] {
            let entry = detail
                .files
                .iter()
                .find(|f| f.path == Path::new(name))
                .unwrap();
            assert_eq!(
                (entry.mark, entry.added, entry.removed),
                (mark, added, removed)
            );
        }
        for invalid in [
            "--help",
            "HEAD",
            "deadbeef",
            &"z".repeat(40),
            &"0".repeat(65),
        ] {
            assert_eq!(
                commit_files(&project, invalid, &stop).unwrap_err(),
                Fault::InvalidPath
            );
        }
        assert!(valid_hash(&"a".repeat(64)));
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn commit_stats_match_by_exact_path_despite_order_and_truncation() {
        let output = |bytes: &[u8], clipped| Output {
            bytes: bytes.to_vec(),
            clipped,
            code: Some(0),
        };
        let status = output(b"A\0a\tb\0M\0other\0D\0last\0", false);
        let counts = output(b"3\t4\tother\x001\t0\ta\tb\x000\t5\tlas", true);
        let partial = parse_commit_files(&status, &counts).unwrap();
        assert!(partial.clipped);
        assert_eq!(partial.files.len(), 2);
        assert_eq!(partial.files[0].path, Path::new("a\tb"));
        assert_eq!(partial.files[0].added, Some(1));
        assert_eq!(partial.files[1].removed, Some(4));
        let missing = output(b"3\t4\tother\0", false);
        assert_eq!(
            parse_commit_files(&status, &missing).unwrap_err(),
            Fault::Failed
        );
        let duplicate = output(b"1\t1\tother\x002\t2\tother\0", false);
        assert_eq!(
            parse_commit_files(&status, &duplicate).unwrap_err(),
            Fault::Failed
        );
    }

    #[test]
    fn branch_decoration_tracks_checkout_and_detached_head() {
        let repo = repo();
        let dir = repo.path();
        let stop = AtomicBool::default();
        setup(dir, &["commit", "--allow-empty", "-qm", "seed"]);
        setup(dir, &["checkout", "-qb", "feature"]);
        assert_eq!(scan(dir, &stop).unwrap().branch_label(), Some("feature"));
        setup(dir, &["checkout", "-q", "--detach"]);
        let detached = scan(dir, &stop).unwrap();
        assert_eq!(detached.branch_label(), Some(&detached.head[..8]));
    }

    #[test]
    fn numstat_pairs_exact_paths_and_keeps_binary_distinct_from_zero() {
        let output = Output {
            bytes: b"-\t-\timage.bin\0"
                .iter()
                .copied()
                .chain(b"2\t1\tspace name.txt\0".iter().copied())
                .collect(),
            clipped: false,
            code: Some(0),
        };
        let stats = parse_numstat(&output).unwrap();
        assert_eq!(stats[Path::new("image.bin")], LineStats::Binary);
        assert_eq!(
            stats[Path::new("space name.txt")],
            LineStats::Counts {
                added: 2,
                removed: 1
            }
        );
        assert_eq!(
            parse_numstat(&Output {
                bytes: b"1\t0\tvalid.txt\0broken".to_vec(),
                clipped: true,
                code: Some(0),
            })
            .unwrap()[Path::new("valid.txt")],
            LineStats::Counts {
                added: 1,
                removed: 0
            }
        );
    }

    #[test]
    fn numstat_preserves_special_paths_and_rejects_failed_or_ambiguous_output() {
        let output = |bytes: &[u8], clipped, code| Output {
            bytes: bytes.to_vec(),
            clipped,
            code,
        };
        let stats = parse_numstat(&output(
            "3\t4\t子 目录/a\tb\nc.txt\x000\t0\tmode-only\0".as_bytes(),
            false,
            Some(0),
        ))
        .unwrap();
        assert_eq!(
            stats[Path::new("子 目录/a\tb\nc.txt")],
            LineStats::Counts {
                added: 3,
                removed: 4
            }
        );
        assert_eq!(
            stats[Path::new("mode-only")],
            LineStats::Counts {
                added: 0,
                removed: 0
            }
        );
        for bytes in [
            b"1\t2\tunterminated".as_slice(),
            b"1\t2\t\0old\0new\0",
            b"1\t2\tdup\x003\t4\tdup\0",
            b"-\t2\tmixed\0",
            b"1\t2\t../outside\0",
            b"18446744073709551616\t0\toverflow\0",
        ] {
            assert!(parse_numstat(&output(bytes, false, Some(0))).is_err());
        }
        assert!(parse_numstat(&output(b"1\t2\tfile\0", false, Some(1))).is_err());
        assert!(
            parse_numstat(&output(b"1\t2\tcut", true, None))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            parse_numstat(&output(b"1\t2\tkeep\x003\t4\tcut", true, None))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn numstat_failure_preserves_status_and_keeps_non_numeric_states_explicit() {
        let hash = "0".repeat(40);
        let status = format!(
            "1 MM N... 100644 100644 100644 {hash} {hash} tracked\0\
             1 .M N... 100644 100644 100644 {hash} {hash} missing\0\
             u UU N... 100644 100644 100644 100644 {hash} {hash} {hash} conflict\0\
             ? untracked\0"
        );
        let mut snapshot = parse_status(
            Output {
                bytes: status.into_bytes(),
                clipped: false,
                code: Some(0),
            },
            "",
        )
        .unwrap();
        let items = snapshot.items.len();
        let working = Ok(HashMap::from([
            (
                PathBuf::from("tracked"),
                LineStats::Counts {
                    added: 2,
                    removed: 3,
                },
            ),
            // Conflicts must not inherit a combined-diff count.
            (
                PathBuf::from("conflict"),
                LineStats::Counts {
                    added: 99,
                    removed: 99,
                },
            ),
        ]));
        apply_numstat(&mut snapshot, &Err(Fault::Failed), &working);
        assert_eq!(snapshot.items.len(), items);
        assert_eq!(snapshot.marks.len(), 4);
        for item in &snapshot.items {
            let Item::File(change) = item else { continue };
            assert_eq!(
                change.stats,
                match (change.mark, change.group) {
                    ("U" | "?", _) => LineStats::NotApplicable,
                    (_, Group::Working) if change.path == Path::new("tracked") =>
                        LineStats::Counts {
                            added: 2,
                            removed: 3
                        },
                    _ => LineStats::Unavailable,
                }
            );
        }
        apply_numstat(&mut snapshot, &Err(Fault::Timeout), &Err(Fault::Failed));
        assert!(snapshot.items.iter().all(|item| match item {
            Item::File(change) =>
                change.stats
                    == if matches!(change.mark, "U" | "?") {
                        LineStats::NotApplicable
                    } else {
                        LineStats::Unavailable
                    },
            _ => true,
        }));
    }

    #[test]
    fn real_status_and_both_diffs_are_scoped_and_do_not_update_index() {
        let stop = AtomicBool::default();
        let repo = repo();
        let dir = repo.path();
        let empty = scan(dir, &stop).unwrap();
        assert_eq!(empty.branch, "main");
        assert!(empty.initial && empty.items.is_empty());
        let root = dir.join("子 项目");
        fs::create_dir(&root).unwrap();
        let path = Path::new("测 试[1].txt");
        fs::write(root.join(path), "original\n").unwrap();
        fs::write(root.join("测 试1.txt"), "outside pathspec\n").unwrap();
        setup(dir, &["add", "."]);
        setup(dir, &["commit", "-qm", "seed"]);
        fs::write(root.join(path), "in index\nsecond staged\n").unwrap();
        setup(dir, &["add", "."]);
        fs::write(root.join(path), "in worktree\n").unwrap();
        fs::remove_file(root.join("测 试1.txt")).unwrap();
        fs::write(root.join("new file.txt"), "new").unwrap();
        fs::write(dir.join("outside.txt"), "hidden").unwrap();
        let before = fs::read(dir.join(".git/index")).unwrap();
        let snapshot = scan(&root, &stop).unwrap();
        assert!(!snapshot.initial);
        assert_eq!(snapshot.marks.len(), 3);
        assert_eq!(snapshot.marks[path], "M");
        assert_eq!(snapshot.marks[Path::new("测 试1.txt")], "D");
        assert_eq!(snapshot.marks[Path::new("new file.txt")], "?");
        assert!(snapshot.items.iter().any(|item| matches!(
            item,
            Item::File(Change {
                group: Group::Untracked,
                stats: LineStats::NotApplicable,
                ..
            })
        )));
        let scoped = scan_path(&root, path, &stop).unwrap();
        assert_eq!(scoped.marks.len(), 1);
        assert!(scoped.items.iter().all(|item| match item {
            Item::File(change) =>
                change.path == path && matches!(change.stats, LineStats::Counts { .. }),
            _ => true,
        }));
        let changes: Vec<_> = snapshot
            .items
            .iter()
            .filter_map(|item| match item {
                Item::File(c) if c.path == path => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(changes.len(), 2);
        assert_eq!(
            changes[0].stats,
            LineStats::Counts {
                added: 2,
                removed: 1
            }
        );
        assert_eq!(
            changes[1].stats,
            LineStats::Counts {
                added: 1,
                removed: 2
            }
        );
        let staged = diff(&root, changes[0], &stop).unwrap();
        let working = diff(&root, changes[1], &stop).unwrap();
        assert_eq!(
            staged.lines[1..],
            ["-original", "+in index", "+second staged"]
        );
        assert_eq!(
            working.lines[1..],
            ["-in index", "-second staged", "+in worktree"]
        );
        assert_eq!(fs::read(dir.join(".git/index")).unwrap(), before);
    }

    #[test]
    fn empty_head_staged_diff_works_and_binary_is_labeled() {
        let repo = repo();
        let root = repo.path();
        let stop = AtomicBool::default();
        fs::write(root.join("-image.bin"), [1, 0, 2]).unwrap();
        setup(root, &["add", "."]);
        let snap = scan(root, &stop).unwrap();
        assert!(snap.initial);
        let Item::File(change) = &snap.items[1] else {
            panic!("missing staged change")
        };
        assert_eq!(change.mark, "A");
        assert_eq!(change.stats, LineStats::Binary);
        let patch = diff(root, change, &stop).unwrap();
        assert!(patch.binary);
    }

    #[test]
    fn numstat_read_does_not_use_external_diff_or_textconv() {
        let repo = repo();
        let root = repo.path();
        fs::write(root.join("sample.log"), "old\n").unwrap();
        setup(root, &["add", "."]);
        setup(root, &["commit", "-qm", "seed"]);
        fs::write(root.join(".gitattributes"), "*.log diff=test-only\n").unwrap();
        setup(
            root,
            &["config", "diff.test-only.command", "absent-diff-program"],
        );
        setup(
            root,
            &["config", "diff.test-only.textconv", "absent-converter"],
        );
        fs::write(root.join("sample.log"), "new\nsecond\n").unwrap();
        let snapshot = scan(root, &AtomicBool::default()).unwrap();
        let change = snapshot
            .items
            .iter()
            .find_map(|item| match item {
                Item::File(change) if change.path == Path::new("sample.log") => Some(change),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            change.stats,
            LineStats::Counts {
                added: 2,
                removed: 1
            }
        );
    }

    #[test]
    fn large_staged_file_is_bounded_and_external_diff_is_not_used() {
        let repo = repo();
        let root = repo.path();
        let stop = AtomicBool::default();
        fs::write(root.join(".gitattributes"), "*.log diff=test-only\n").unwrap();
        setup(
            root,
            &["config", "diff.test-only.command", "absent-diff-program"],
        );
        setup(
            root,
            &["config", "diff.test-only.textconv", "absent-converter"],
        );
        fs::write(root.join("sample.log"), "0123456789\n".repeat(60_000)).unwrap();
        setup(root, &["add", "--", "sample.log"]);
        let change = Change {
            path: "sample.log".into(),
            group: Group::Staged,
            mark: "A",
            stats: LineStats::Unavailable,
        };
        let patch = diff(root, &change, &stop).unwrap();
        assert!(patch.clipped);
        assert_eq!(patch.lines.len(), LINE_LIMIT);
        assert_eq!(patch.lines[1], "+0123456789");
    }

    #[test]
    fn rejects_outside_paths_non_repository_and_external_filters() {
        for name in [
            "",
            "../parent",
            "/system",
            "dir/../../x",
            ".git/HEAD",
            "sub/.GIT/config",
            "x:ads",
        ] {
            assert!(!valid_path(Path::new(name)));
        }
        let stop = AtomicBool::default();
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(scan(plain.path(), &stop).unwrap_err(), Fault::NoRepository);
        let dir = repo();
        setup(
            dir.path(),
            &["config", "filter.example.clean", "disabled-test-driver"],
        );
        assert_eq!(scan(dir.path(), &stop).unwrap_err(), Fault::Filters);
        assert_eq!(
            scan(dir.path(), &AtomicBool::new(true)).unwrap_err(),
            Fault::Failed
        );
    }

    #[test]
    fn trims_incomplete_records_and_caps_long_lines() {
        let status = parse_status(
            Output {
                bytes: b"# branch.head main\0? keep\0? cut".to_vec(),
                clipped: true,
                code: None,
            },
            "",
        )
        .unwrap();
        assert!(status.clipped);
        assert_eq!(status.marks.len(), 1);
        assert_eq!(status.marks[Path::new("keep")], "?");
        let patch = parse_patch(Output {
            bytes: format!("+++ b/a\n@@ -1 +1 @@\n+{}\n-old", "字".repeat(3000)).into_bytes(),
            clipped: false,
            code: Some(0),
        });
        assert!(patch.clipped && patch.lines[1].ends_with('…'));
        assert_eq!((patch.added, patch.removed), (1, 1));
    }
}
