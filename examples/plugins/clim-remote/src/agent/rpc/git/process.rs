//! 在共享项目里运行 git：固定的安全参数、输出上限、超时与取消。
//!
//! 查询对「仅观看」设备开放，因此不能让仓库里的配置借 git 执行程序，也不能读到项目以外。
use super::Fault;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) const OUTPUT_LIMIT: usize = 384 * 1024;
/// 一次请求里全部 git 命令合计的时限。主控端等得更久一些。
const BUDGET: Duration = Duration::from_secs(20);
/// 改写工作区文件的时限。中途结束会留下改了一半的工作区，所以放宽。
const CHECKOUT_BUDGET: Duration = Duration::from_secs(120);
const NULL: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };
/// 图形界面启动的进程在 macOS 上拿不到登录 Shell 的 PATH。
const FALLBACK: &[&str] = if cfg!(target_os = "macos") {
    &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
} else {
    &[]
};

pub(super) struct Output {
    pub bytes: Vec<u8>,
    pub clipped: bool,
    pub code: Option<i32>,
}

impl Output {
    pub(super) fn done(&self) -> bool {
        self.code == Some(0) && !self.clipped
    }

    /// 单行结果。
    pub(super) fn line(&self) -> Option<&str> {
        let text = std::str::from_utf8(&self.bytes).ok()?;
        Some(text.trim_end_matches(['\r', '\n']))
    }
}

/// 一个共享项目所在的仓库，已确认工作树包含该项目，且没有会执行程序的过滤器。
pub(super) struct Repo<'a> {
    /// 交给 git 的目录。项目登记的是规范路径，Windows 上带 `\\?\`，git 不认。
    pub dir: PathBuf,
    pub canonical: PathBuf,
    /// 项目目录相对仓库根的前缀，以 `/` 结尾；空串表示项目就是仓库根。
    pub prefix: String,
    pub git_dir: PathBuf,
    git: PathBuf,
    cancel: &'a AtomicBool,
    deadline: Instant,
}

impl<'a> Repo<'a> {
    pub(super) fn open(root: &Path, cancel: &'a AtomicBool) -> Result<Self, Fault> {
        let repo = Self::locate(root, cancel)?;
        // 过滤器会在 status、diff 时执行，而且关不掉；宁可拒绝整个仓库。
        let filters = repo.run([
            "config",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|smudge|process)$",
        ])?;
        match filters.code {
            Some(1) if !filters.clipped => Ok(repo),
            Some(0) => Err(Fault::Filters),
            _ => Err(Fault::Failed),
        }
    }

    /// 只定位仓库，不检查过滤器。返回后只能执行不读工作区文件的命令。
    pub(super) fn locate(root: &Path, cancel: &'a AtomicBool) -> Result<Self, Fault> {
        let canonical = fs::canonicalize(root).map_err(|_| Fault::NoRepository)?;
        if !root.is_absolute() || !canonical.is_dir() {
            return Err(Fault::NoRepository);
        }
        let mut repo = Self {
            git: find_git(&canonical, &search_path(), FALLBACK).ok_or(Fault::MissingGit)?,
            dir: plain(root),
            canonical,
            prefix: String::new(),
            git_dir: PathBuf::new(),
            cancel,
            deadline: Instant::now() + BUDGET,
        };
        let place = repo.run([
            "rev-parse",
            "--show-prefix",
            "--show-toplevel",
            "--absolute-git-dir",
        ])?;
        if !place.done() {
            return Err(Fault::NoRepository);
        }
        let lines: Vec<_> = place
            .line()
            .ok_or(Fault::InvalidPath)?
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .collect();
        let [prefix, top, git_dir] = lines[..] else {
            return Err(Fault::InvalidPath);
        };
        // `core.worktree` 可以把工作树指到别处，此时 git 会从那里开始读，越过共享范围。
        if !fs::canonicalize(top).is_ok_and(|top| repo.canonical.starts_with(top)) {
            return Err(Fault::NoRepository);
        }
        repo.prefix = prefix.to_owned();
        repo.git_dir = git_dir.into();
        Ok(repo)
    }

    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub(super) fn run<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<Output, Fault> {
        run(
            self.command().args(args),
            self.deadline,
            Some(self.cancel),
            OUTPUT_LIMIT,
        )
    }

    /// 已经开始改动仓库的命令：中途结束会留下锁，不再响应取消，时限也重新计算。
    pub(super) fn finish<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<Output, Fault> {
        run(
            self.command().args(args),
            Instant::now() + BUDGET,
            None,
            OUTPUT_LIMIT,
        )
    }

    /// 会改写工作区文件的命令。换行与长路径设置通常写在系统或全局配置里，而那两份配置不加载，
    /// 要单独带上，否则写出的文件与用户自己执行 git 时不同。
    pub(super) fn checkout(&self, args: &[&str]) -> Result<Output, Fault> {
        let mut settings = Vec::new();
        for key in ["core.autocrlf", "core.eol", "core.longpaths"] {
            let value = run(
                self.command()
                    .env_remove("GIT_CONFIG_NOSYSTEM")
                    .env_remove("GIT_CONFIG_GLOBAL")
                    .args(["config", "--get", key]),
                self.deadline,
                Some(self.cancel),
                OUTPUT_LIMIT,
            )?;
            if let Some(value) = value.line().filter(|_| value.done()) {
                settings.extend(["-c".to_owned(), format!("{key}={value}")]);
            }
        }
        if self.cancelled() {
            return Err(Fault::Cancelled);
        }
        run(
            self.command().args(settings).args(args),
            Instant::now() + CHECKOUT_BUDGET,
            None,
            OUTPUT_LIMIT,
        )
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.git);
        for (key, _) in env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        // 全局配置里的别名、外部差异、凭据助手都不加载；协议全部禁用，缺对象时不会联网补取，
        // 因而也不会启动 `core.sshCommand` 或凭据窗口。
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", NULL)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("LC_ALL", "C")
            .args(["--no-pager", "--no-optional-locks", "--literal-pathspecs"])
            .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"])
            .args(["-c", &format!("core.hooksPath={NULL}"), "-C"])
            .arg(&self.dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        cmd
    }
}

fn plain(path: &Path) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{share}").into();
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return rest.into();
        }
    }
    path.to_owned()
}

/// 只读取上限内的输出，读满就结束 git；取消或超时时连同它启动的程序一起结束。
fn run(
    command: &mut Command,
    deadline: Instant,
    cancel: Option<&AtomicBool>,
    limit: usize,
) -> Result<Output, Fault> {
    let check = || {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            Err(Fault::Cancelled)
        } else if Instant::now() > deadline {
            Err(Fault::Timeout)
        } else {
            Ok(())
        }
    };
    check()?;
    let (mut child, group) = group::spawn(command).map_err(|_| Fault::Failed)?;
    let pipe = child.stdout.take().ok_or(Fault::Failed)?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let mut wait = |done: &mut dyn FnMut(&mut std::process::Child) -> Result<bool, Fault>| {
        while !done(&mut child)? {
            check()?;
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    let mut status = None;
    let read = wait(&mut |_| Ok(reader.is_finished()));
    let mut bytes = Vec::new();
    let finished = read.and_then(|()| {
        bytes = reader
            .join()
            .map_err(|_| Fault::Failed)?
            .map_err(|_| Fault::Failed)?;
        if bytes.len() > limit {
            group.kill();
        }
        wait(&mut |child| {
            status = child.try_wait().map_err(|_| Fault::Failed)?;
            Ok(status.is_some())
        })
    });
    if let Err(fault) = finished {
        group.kill();
        let _ = child.wait();
        return Err(fault);
    }
    let clipped = bytes.len() > limit;
    bytes.truncate(limit);
    Ok(Output {
        bytes,
        clipped,
        code: status.and_then(|s| s.code()),
    })
}

/// 查找 git 的目录。插件由桌面版启动时环境是清空的，要取用户登录环境里的。
fn search_path() -> OsString {
    crate::user_env::path().unwrap_or_default()
}

/// 不使用项目目录里的同名程序，包括从别处链接过来的。`project` 须是规范路径。
fn find_git(project: &Path, path: &OsStr, fallback: &[&str]) -> Option<PathBuf> {
    env::split_paths(path)
        .chain(fallback.iter().map(PathBuf::from))
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let bin = dir.join(if cfg!(windows) { "git.exe" } else { "git" });
            if !bin.is_file() || dir.canonicalize().ok()?.starts_with(project) {
                return None;
            }
            let resolved = bin.canonicalize().ok()?;
            if resolved.starts_with(project) {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if resolved.metadata().ok()?.permissions().mode() & 0o111 == 0 {
                    return None;
                }
            }
            Some(bin)
        })
}

/// Windows 版 git.exe 只是外壳，真正的 git 是它的子进程，必须整组结束。
#[cfg(windows)]
mod group {
    use std::{
        io,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::{ChildExt, CommandExt},
        },
        process::{Child, Command},
        ptr,
    };
    use windows_sys::Win32::System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
    };

    pub(super) struct Group(OwnedHandle);

    impl Group {
        pub(super) fn kill(&self) {
            // SAFETY: 句柄由 self 持有。
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }
    }

    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        // SAFETY: 匿名作业对象，句柄随即交给 OwnedHandle 独占。
        let job = unsafe {
            let raw = CreateJobObjectW(ptr::null(), ptr::null());
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(raw)
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: 缓冲区与信息类别一致，调用是同步的。
        let set = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        // 先挂起，归入作业后再运行，否则子进程可能赶在归入之前启动而漏掉。
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        // SAFETY: 两个句柄都由存活的对象持有。
        let failed = unsafe {
            AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0
                || ResumeThread(child.main_thread_handle().as_raw_handle()) == u32::MAX
        };
        if failed {
            let err = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        Ok((child, Group(job)))
    }
}

#[cfg(unix)]
mod group {
    use std::{
        io,
        os::unix::process::CommandExt,
        process::{Child, Command},
    };

    pub(super) struct Group(libc::pid_t);

    impl Group {
        /// 只在子进程尚未回收时调用，进程组号不会被别人复用。
        pub(super) fn kill(&self) {
            // SAFETY: 负数表示整个进程组，组长是刚启动的 git。
            unsafe { libc::kill(-self.0, libc::SIGKILL) };
        }
    }

    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        let child = command.process_group(0).spawn()?;
        let id = child.id() as libc::pid_t;
        Ok((child, Group(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 启动一个会再启动子进程的命令，返回命令和子进程写下的文件。
    fn nested(dir: &Path) -> (Command, PathBuf) {
        let mark = dir.join("alive");
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = Command::new("cmd.exe");
            // 子进程每秒追加一次；只结束外层时它会继续写。
            fs::write(
                dir.join("inner.cmd"),
                "@echo off\r\n:loop\r\necho x>>alive\r\nping -n 2 127.0.0.1 >nul\r\ngoto loop\r\n",
            )
            .unwrap();
            cmd.args(["/d", "/c", "cmd.exe /d /c .\\inner.cmd & exit /b 0"]);
            cmd
        };
        #[cfg(unix)]
        let mut cmd = {
            let mut cmd = Command::new("/bin/sh");
            cmd.args([
                "-c",
                "/bin/sh -c 'while :; do echo x >>alive; sleep 1; done'; exit 0",
            ]);
            cmd
        };
        cmd.current_dir(dir)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        (cmd, mark)
    }

    #[test]
    fn cancelling_ends_the_whole_process_tree() {
        let dir = tempfile::tempdir().unwrap();
        let (mut cmd, mark) = nested(dir.path());
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let out = thread::scope(|scope| {
            scope.spawn(|| {
                while !mark.exists() && started.elapsed() < Duration::from_secs(20) {
                    thread::sleep(Duration::from_millis(20));
                }
                cancel.store(true, Ordering::Release);
            });
            let deadline = Instant::now() + Duration::from_secs(60);
            run(&mut cmd, deadline, Some(&cancel), OUTPUT_LIMIT)
        });
        assert_eq!(out.err(), Some(Fault::Cancelled));
        assert!(mark.exists(), "the nested process never started");
        thread::sleep(Duration::from_millis(300));
        let size = fs::metadata(&mark).unwrap().len();
        thread::sleep(Duration::from_millis(2500));
        assert_eq!(fs::metadata(&mark).unwrap().len(), size);
    }

    #[test]
    fn the_time_budget_and_output_limit_both_stop_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let (mut cmd, _) = nested(dir.path());
        let soon = Instant::now() + Duration::from_millis(400);
        assert_eq!(
            run(&mut cmd, soon, None, OUTPUT_LIMIT).err(),
            Some(Fault::Timeout)
        );
        #[cfg(windows)]
        let mut endless = {
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/d", "/c", "for /l %i in (1,0,2) do @echo 0123456789"]);
            cmd
        };
        #[cfg(unix)]
        let mut endless = {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "while :; do echo 0123456789; done"]);
            cmd
        };
        endless
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        let later = Instant::now() + Duration::from_secs(60);
        let out = run(&mut endless, later, None, 4096).unwrap();
        assert!(out.clipped);
        assert_eq!(out.bytes.len(), 4096);
    }

    #[test]
    fn a_git_inside_the_project_or_on_a_relative_path_is_never_used() {
        let root = tempfile::tempdir().unwrap();
        let fake = |dir: &Path| {
            fs::create_dir_all(dir).unwrap();
            let bin = dir.join(if cfg!(windows) { "git.exe" } else { "git" });
            fs::write(&bin, b"never executed").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
            }
            bin
        };
        let project = root.path().join("项目 目录");
        fake(&project);
        fake(&project.join("bin"));
        let path = env::join_paths([Path::new("."), &project, &project.join("bin")]).unwrap();
        let project = project.canonicalize().unwrap();
        assert_eq!(find_git(&project, &path, &[]), None);
        let system = root.path().join("system");
        let good = fake(&system);
        assert_eq!(
            find_git(&project, &path, &[system.to_str().unwrap()]),
            Some(good)
        );
    }
}
