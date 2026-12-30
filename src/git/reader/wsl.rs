//! 发行版内仓库的 Git 命令和文件检查。Windows Git 经 UNC 读取会误判权限、链接和换行。
use super::*;
use crate::wsl::Place;

// 固定搜索路径，避免经 interop 继承的 Windows PATH 或项目目录里的同名程序。
const PATH: &str =
    "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/bin";

// 逐级检查，链接一律拒绝；普通文件输出修改时间。
const STATE: &str = r#"cd -- "$1" || exit 1
p= t=$2
set -f
IFS=/
for c in $t; do
  p=$p$c
  [ -L "./$p" ] && exit 46
  [ -e "./$p" ] || exit 44
  if [ "$p" = "$t" ]; then
    [ -f "./$p" ] || exit 46
    stat -c %.9Y -- "./$p" 2>/dev/null || stat -c %Y -- "./$p"
    exit
  fi
  [ -d "./$p" ] || exit 46
  p=$p/
done
exit 46"#;

const BUSY: &str = r#"cd -- "$1" || exit 1
shift
for n; do
  if [ -e "./$n" ] || [ -L "./$n" ]; then exit 45; fi
done"#;

/// 项目位于发行版内时返回其位置；盘符项目仍使用 Windows Git。
pub(super) fn place(dir: &Path) -> Option<Place> {
    Place::of(dir).filter(|place| place.distro.is_some())
}

pub(super) fn git(place: &Place) -> Result<Command> {
    let mut cmd = crate::wsl::command(place.distro.as_deref()).ok_or(Fault::MissingGit)?;
    // `env -i` 等价于本机路径上逐项清除 GIT_*。
    cmd.args(["--exec", "/usr/bin/env", "-i", PATH])
        .args(["GIT_CONFIG_NOSYSTEM=1", "GIT_CONFIG_GLOBAL=/dev/null"])
        .args(["GIT_TERMINAL_PROMPT=0", "GIT_NO_LAZY_FETCH=1"])
        .args(["GIT_ALLOW_PROTOCOL=", "LC_ALL=C", "git"]);
    Ok(cmd)
}

/// Git 参数中的项目相对路径。Linux 端只认正斜线。
pub(super) fn argument(dir: &Path, path: &Path) -> PathBuf {
    match (place(dir), path.to_str()) {
        (Some(_), Some(text)) => text.replace('\\', "/").into(),
        _ => path.to_owned(),
    }
}

fn script(place: &Place, args: &[&str]) -> Result<crate::wsl::Output> {
    let args: Vec<_> = ["/bin/sh", "-c"].iter().chain(args).copied().collect();
    place.run(&args, b"", 256).map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut {
            Fault::Timeout
        } else {
            Fault::Failed
        }
    })
}

/// 秒与可选的纳秒。BusyBox 只给整秒。
fn time(bytes: &[u8], missing: u32) -> Option<SystemTime> {
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let (secs, nanos) = text.split_once('.').unwrap_or((text, ""));
    let nanos = match nanos.parse::<u32>() {
        Ok(value) if nanos.len() == 9 => value,
        _ => missing,
    };
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs.parse().ok()?, nanos))
}

/// 发行版自己的时钟。WSL2 与 Windows 的时钟可能有偏差，不能混用两边的时间比较。
pub(super) fn now(place: &Place) -> Result<SystemTime> {
    let out = script(place, &["date +%s.%N"])?;
    time(&out.bytes, 0)
        .filter(|_| out.code == Some(0))
        .ok_or(Fault::Failed)
}

/// 普通文件的修改时间；不存在返回 None，链接和其他类型拒绝。精度不足时按较晚计算。
pub(super) fn modified(place: &Place, path: &Path) -> Result<Option<SystemTime>> {
    let path = path.to_str().ok_or(Fault::InvalidPath)?.replace('\\', "/");
    let out = script(place, &[STATE, "cli-manager", &place.dir, &path])?;
    match out.code {
        Some(0) => time(&out.bytes, 999_999_999)
            .map(Some)
            .ok_or(Fault::Changed),
        Some(44) => Ok(None),
        Some(46) => Err(Fault::InvalidPath),
        _ => Err(Fault::Failed),
    }
}

pub(super) fn busy(place: &Place, git_dir: &str, names: &[&str]) -> Result<bool> {
    if !git_dir.starts_with('/') {
        return Err(Fault::InvalidPath);
    }
    let args: Vec<_> = [BUSY, "cli-manager", git_dir]
        .iter()
        .chain(names)
        .copied()
        .collect();
    match script(place, &args)?.code {
        Some(0) => Ok(false),
        Some(45) => Ok(true),
        _ => Err(Fault::InvalidPath),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn distribution_projects_run_linux_git_with_an_isolated_environment() {
        let dir = Path::new(r"\\wsl.localhost\Debian\srv\my app");
        let cmd = super::super::git(dir).unwrap();
        let args: Vec<_> = cmd.get_args().filter_map(|a| a.to_str()).collect();
        assert_eq!(
            args[..5],
            ["--distribution", "Debian", "--exec", "/usr/bin/env", "-i"]
        );
        assert_eq!(args[args.len() - 2..], ["-C", "/srv/my app"]);
        assert!(args.contains(&"git") && args.contains(&"core.hooksPath=/dev/null"));
        assert_eq!(
            argument(dir, Path::new(r"src\a.rs")).to_str(),
            Some("src/a.rs")
        );
        assert!(place(Path::new(r"D:\work")).is_none());
    }

    #[test]
    fn coarse_or_malformed_times_never_look_older_than_they_are() {
        let precise = time(b"100.250000000\n", 0).unwrap();
        assert!(time(b"100\n", 999_999_999).unwrap() > precise);
        assert!(time(b"100.N", 0).unwrap() < precise);
        assert!(time(b"", 0).is_none() && time(b"-1", 0).is_none());
    }

    #[test]
    fn file_state_script_rejects_links_folders_and_reports_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("a b")).unwrap();
        fs::write(dir.path().join("a b/-x.rs"), "x").unwrap();
        let run = |script: &str, args: &[&str]| {
            let args: Vec<_> = ["-c", script, "x", "."]
                .iter()
                .chain(args)
                .copied()
                .collect();
            crate::wsl::posix_script(&args, b"", &[], dir.path())
        };
        let Some(out) = run(STATE, &["a b/-x.rs"]) else {
            return;
        };
        assert_eq!(out.code, Some(0));
        assert!(time(&out.bytes, 0).is_some());
        for (path, code) in [("a b/none", 44), ("a b", 46), ("a b/-x.rs/c", 46)] {
            assert_eq!(run(STATE, &[path]).unwrap().code, Some(code), "{path}");
        }
        assert_eq!(run(BUSY, &["index.lock"]).unwrap().code, Some(0));
        assert_eq!(run(BUSY, &["index.lock", "a b"]).unwrap().code, Some(45));
    }
}
