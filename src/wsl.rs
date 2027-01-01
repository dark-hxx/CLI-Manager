//! WSL 路径换算与发行版内的受限命令。
//!
//! 发行版内的文件经 9P 暴露为 UNC，枚举和元数据并不可靠，所以存在性检查与写入都在
//! 发行版内完成。这里不放宽 `local_fs` 的本机路径规则，只提供独立的 WSL 入口。
#![cfg_attr(not(windows), allow(dead_code))]

use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) mod mounts;

pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

/// 目录所在的发行版。`distro` 为空表示 wsl.exe 的默认发行版（盘符项目）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub distro: Option<String>,
    pub dir: String,
}

pub(crate) fn valid_distro(s: &str) -> bool {
    s.len() <= 128
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
}

fn valid_linux(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|part| part == "..")
}

fn clean(parts: &str) -> String {
    let mut out = String::new();
    for part in parts
        .split(['\\', '/'])
        .filter(|p| !p.is_empty() && *p != ".")
    {
        out.push('/');
        out.push_str(part);
    }
    if out.is_empty() { "/".into() } else { out }
}

/// `\\wsl.localhost\Ubuntu\home\a`、`\\wsl$\…` 与 `\\?\UNC\…` 写法 → 发行版和 Linux 路径。
pub(crate) fn unc(path: &Path) -> Option<(String, String)> {
    if !cfg!(windows) {
        return None;
    }
    let text = path.to_str()?;
    // 绝大多数是盘符路径，不为它们分配。
    if !text.starts_with(['\\', '/']) {
        return None;
    }
    let text = text.replace('/', "\\");
    let rest = text.strip_prefix(r"\\")?;
    let rest = match rest.get(..6) {
        Some(prefix) if prefix.eq_ignore_ascii_case(r"?\UNC\") => &rest[6..],
        _ => rest,
    };
    let (host, tail) = rest.split_once('\\')?;
    if !host.eq_ignore_ascii_case("wsl$") && !host.eq_ignore_ascii_case("wsl.localhost") {
        return None;
    }
    let (distro, dir) = tail.split_once('\\').unwrap_or((tail, ""));
    let dir = clean(dir);
    (valid_distro(distro) && valid_linux(&dir)).then(|| (distro.to_owned(), dir))
}

/// 仅限发行版内的普通文件和目录。其他 UNC 主机仍不访问，避免触发远端认证。
pub(crate) fn metadata(path: &Path) -> Option<std::fs::Metadata> {
    unc(path)?;
    std::fs::symlink_metadata(path)
        .ok()
        .filter(|meta| !crate::files::is_link(meta))
}

/// Convert a drive path only when its mount was observed in the default distribution.
pub(crate) fn drive_to_linux(path: &Path) -> Option<String> {
    mounts::linux(None, path)
}

/// 仅识别旧 Hook 命令中的历史路径，不用于实际会话换算。`/mnt/d/a` → `D:\a`。`/mnt/data` 是普通 Linux 目录，不换算。
pub(crate) fn linux_to_drive(path: &str) -> Option<PathBuf> {
    let rest = path.strip_prefix("/mnt/")?;
    let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() || !valid_linux(path) {
        return None;
    }
    let tail = clean(tail);
    Some(PathBuf::from(format!(
        "{}:{}",
        drive.to_ascii_uppercase(),
        tail.replace('/', "\\")
    )))
}

pub(crate) fn to_unc(distro: &str, path: &str) -> Option<PathBuf> {
    // 反斜线和冒号在 Linux 文件名中合法，但无法经 UNC 无歧义表示。
    if !valid_distro(distro) || !valid_linux(path) || path.contains(['\\', ':']) {
        return None;
    }
    let tail = clean(path).replace('/', "\\");
    Some(PathBuf::from(format!(r"\\wsl.localhost\{distro}{tail}")))
}

/// 项目选用 WSL Shell，或目录本身位于发行版内时，CLI 也在发行版内运行。
pub(crate) fn hosts_cli(project: &crate::model::Project, shell: crate::model::Tool) -> bool {
    cfg!(windows)
        && project.ssh.is_none()
        && (project.shell_or(shell) == crate::model::Tool::Wsl || unc(&project.path).is_some())
}

/// CLI 实际所在的发行版（盘符项目已填入默认发行版）。返回 None 表示在 Windows 中运行；
/// 无法确定发行版时仍返回 Some，调用方不能据此退回本机。
pub(crate) fn place(project: &crate::model::Project, shell: crate::model::Tool) -> Option<Place> {
    hosts_cli(project, shell).then(|| resolved(&project.path))
}

pub(crate) fn resolved(path: &Path) -> Place {
    let mut place = Place::of(path).unwrap_or(Place {
        distro: None,
        dir: String::new(),
    });
    place.distro = place.distro.or_else(default_distro);
    place
}

/// 会话记录里的工作目录。记录文件位于发行版内时，把其中的 Linux 路径换成宿主路径。
pub(crate) fn record_dir(file: &Path, dir: PathBuf) -> PathBuf {
    let Some((distro, home)) = unc(file) else {
        return dir;
    };
    let place = Place {
        distro: Some(distro),
        dir: home,
    };
    dir.to_str()
        .and_then(|text| place.host_path(text))
        .unwrap_or(dir)
}

/// 输入框里的 Linux 绝对路径，按默认发行版解释。
pub(crate) fn linux_input(path: &Path) -> bool {
    cfg!(windows)
        && path
            .to_str()
            .is_some_and(|text| !text.starts_with("//") && valid_linux(text))
}

/// 用户填写的项目目录。UNC 不能穿过发行版内的符号链接，此时改用链接指向的真实目录。
/// 返回 None 表示这不是 WSL 路径。
pub(crate) fn project_folder(path: &Path) -> Option<io::Result<PathBuf>> {
    let place = if linux_input(path) {
        let distro = default_distro();
        if let Some(name) = &distro {
            mounts::refresh(name);
        }
        if let Some(local) = mounts::windows(distro.as_deref(), path.to_str()?) {
            return Some(Ok(local));
        }
        Place {
            distro,
            dir: path.to_str()?.to_owned(),
        }
    } else {
        unc(path)?;
        if metadata(path).is_some_and(|meta| meta.is_dir()) {
            return Some(Ok(path.to_owned()));
        }
        Place::of(path)?
    };
    Some(place.physical())
}

const PHYSICAL: &str = r#"cd -- "$1" && exec pwd -P"#;

const LIST: &str =
    r#"exec find "$1" -mindepth 1 -maxdepth 1 \( -type d -o -type f \) -printf '%y/%f\0'"#;

/// 目录的直接子项（是否目录、名称），不含链接和特殊文件。第二项表示结果可能不完整。
pub(crate) fn children(dir: &Path) -> io::Result<(Vec<(bool, String)>, bool)> {
    const LIMIT: usize = 1024 * 1024;
    let (distro, dir) = unc(dir).ok_or(io::ErrorKind::InvalidInput)?;
    let args = ["/bin/sh", "-c", LIST, "cli-manager", &dir];
    listed(run(Some(&distro), &args, b"", LIMIT, TIMEOUT)?, LIMIT)
}

fn listed(out: Output, limit: usize) -> io::Result<(Vec<(bool, String)>, bool)> {
    let full = out.bytes.len() >= limit;
    // 超限后关闭管道，find 会以非零码退出；其他失败不能当作空目录。
    if out.code != Some(0) && !full {
        return Err(io::ErrorKind::Other.into());
    }
    let mut partial = full;
    let mut items = Vec::new();
    let mut rest = out.bytes.as_slice();
    while let Some(end) = rest.iter().position(|b| *b == 0) {
        match std::str::from_utf8(&rest[..end])
            .ok()
            .and_then(|line| line.split_once('/'))
        {
            // 冒号在 Linux 文件名中合法，但无法经 UNC 无歧义表示。
            Some((kind, name)) if !name.contains(['\\', ':']) => {
                items.push((kind == "d", name.to_owned()));
            }
            _ => partial = true,
        }
        rest = &rest[end + 1..];
    }
    partial |= !rest.is_empty();
    Ok((items, partial))
}

pub(crate) struct Found {
    pub path: PathBuf,
    pub size: u64,
    pub modified: std::time::SystemTime,
}

// 与本机枚举相同的跳过规则。9P 上逐项列目录既慢又可能漏项，因此在发行版内查找。
const FIND: &str = r#"[ -d "$1" ] || exit 44
exec find "$1" -mindepth 1 -maxdepth "$2" -type d \( -name '.*' -o -name node_modules -o -name subagents -o -name tool-results \) -prune -o -type f -name "${3:-*.jsonl}" -printf '%T@/%s/%P\0'"#;

/// 发行版目录下的 `.jsonl` 普通文件，按修改时间倒序。第二项表示结果可能不完整。
/// 目录尚不存在时返回空列表，不算错误。
pub(crate) fn find_records(root: &Path, depth: usize) -> io::Result<(Vec<Found>, bool)> {
    find_named_records(root, depth, "*.jsonl")
}

/// 发行版目录下按文件名通配符筛选的普通文件，按修改时间倒序。
pub(crate) fn find_named_records(
    root: &Path,
    depth: usize,
    pattern: &str,
) -> io::Result<(Vec<Found>, bool)> {
    if pattern.is_empty()
        || pattern.contains(['/', '\\'])
        || pattern.contains("..")
        || pattern.chars().any(char::is_control)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    const LIMIT: usize = 4 * 1024 * 1024;
    let (distro, dir) = unc(root).ok_or(io::ErrorKind::InvalidInput)?;
    mounts::refresh(&distro);
    let depth = depth.to_string();
    let args = ["/bin/sh", "-c", FIND, "cli-manager", &dir, &depth, pattern];
    let out = run(Some(&distro), &args, b"", LIMIT, Duration::from_secs(20))?;
    records(root, out, LIMIT)
}

fn records(root: &Path, out: Output, limit: usize) -> io::Result<(Vec<Found>, bool)> {
    match out.code {
        Some(44) => return Ok((Vec::new(), false)),
        // 个别目录无权限时 find 以 1 退出，已输出的记录仍然有效。
        Some(0) => {}
        Some(1) if !out.bytes.is_empty() => {}
        _ => return Err(io::ErrorKind::Other.into()),
    }
    let mut partial = out.code != Some(0) || out.bytes.len() >= limit;
    let mut found = Vec::new();
    let mut rest = out.bytes.as_slice();
    // 只接受以 NUL 结尾的完整记录；截断的最后一条丢弃。
    while let Some(end) = rest.iter().position(|b| *b == 0) {
        match std::str::from_utf8(&rest[..end])
            .ok()
            .and_then(|line| record(root, line))
        {
            Some(item) => found.push(item),
            None => partial = true,
        }
        rest = &rest[end + 1..];
    }
    partial |= !rest.is_empty();
    found.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok((found, partial))
}

fn record(root: &Path, line: &str) -> Option<Found> {
    let mut fields = line.splitn(3, '/');
    let (time, size, name) = (fields.next()?, fields.next()?, fields.next()?);
    // 这些字符在 Linux 文件名中合法，但无法经 UNC 无歧义表示。
    if name.is_empty() || name.contains(['\\', ':']) || name.chars().any(char::is_control) {
        return None;
    }
    let (secs, fraction) = time.split_once('.').unwrap_or((time, "0"));
    // NTFS 时间精度是 100 纳秒，与经 9P 读到的时间保持同一精度。
    let ticks: u32 = format!("{fraction:0<7}").get(..7)?.parse().ok()?;
    let modified =
        std::time::UNIX_EPOCH.checked_add(Duration::new(secs.parse().ok()?, ticks * 100))?;
    let mut path = root.to_owned();
    path.extend(name.split('/'));
    Some(Found {
        path,
        size: size.parse().ok()?,
        modified,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileFingerprint {
    pub device: u64,
    pub inode: u64,
    pub links: u64,
    pub size: u64,
    pub modified_seconds: i64,
    pub digest: [u8; 20],
}

impl Place {
    pub(crate) fn for_launch(path: &Path) -> Option<Self> {
        let (name, dir) = match unc(path) {
            Some((name, dir)) => (name, Some(dir)),
            None => (default_distro()?, None),
        };
        mounts::refresh(&name);
        let dir = dir.or_else(|| mounts::linux(Some(&name), path))?;
        Some(Self {
            distro: Some(name),
            dir,
        })
    }

    pub(crate) fn of(path: &Path) -> Option<Self> {
        if let Some((distro, dir)) = unc(path) {
            return Some(Self {
                distro: Some(distro),
                dir,
            });
        }
        Some(Self {
            distro: None,
            dir: drive_to_linux(path)?,
        })
    }

    /// 终端输出中的 Linux 绝对路径 → 宿主可打开的路径。
    pub(crate) fn host_path(&self, path: &str) -> Option<PathBuf> {
        mounts::windows(self.distro.as_deref(), path)
            .or_else(|| to_unc(self.distro.as_deref()?, path))
    }

    /// 把宿主路径换成此发行版可见的路径。其他发行版的文件在这里不可见，返回 None。
    pub(crate) fn translate(&self, path: &Path) -> Option<String> {
        match unc(path) {
            Some((distro, dir)) => self
                .distro
                .clone()
                .or_else(default_distro)
                .is_some_and(|own| own.eq_ignore_ascii_case(&distro))
                .then_some(dir),
            None => mounts::linux(self.distro.as_deref(), path),
        }
    }

    pub(crate) fn run(&self, args: &[&str], input: &[u8], limit: usize) -> io::Result<Output> {
        run(self.distro.as_deref(), args, input, limit, TIMEOUT)
    }

    pub(crate) fn has_directory(&self) -> io::Result<bool> {
        Ok(self.run(&["test", "-d", &self.dir], b"", 0)?.code == Some(0))
    }

    fn physical(&self) -> io::Result<PathBuf> {
        let args = ["/bin/sh", "-c", PHYSICAL, "cli-manager", &self.dir];
        // 首次调用可能要先启动发行版。
        let out = run(
            self.distro.as_deref(),
            &args,
            b"",
            8192,
            Duration::from_secs(30),
        )?;
        if out.code != Some(0) {
            return Err(io::ErrorKind::NotFound.into());
        }
        std::str::from_utf8(&out.bytes)
            .ok()
            .and_then(|text| self.host_path(text.trim_end_matches('\n')))
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    /// 读取普通文件；不存在返回 None，链接目标由发行版解析。
    pub(crate) fn read(&self, path: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let out = self.run(
            &["/bin/sh", "-c", READ, "cli-manager", path],
            b"",
            limit.saturating_add(1),
        )?;
        match out.code {
            Some(44) => Ok(None),
            // 超限后关闭管道，cat 可能因此以非零码退出。
            _ if out.bytes.len() > limit => Err(io::ErrorKind::FileTooLarge.into()),
            Some(0) => Ok(Some(out.bytes)),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    /// 仅当文件仍等于 `old` 时原子替换。内容走 stdin，不出现在进程参数里。
    pub(crate) fn replace(&self, path: &str, old: Option<&[u8]>, new: &[u8]) -> io::Result<()> {
        use sha2::{Digest, Sha256};
        let sum = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let before = old.map_or_else(|| "-".to_owned(), sum);
        let after = sum(new);
        let out = self.run(
            &["/bin/sh", "-c", REPLACE, "cli-manager", path, &before, &after],
            new,
            64,
        )?;
        match out.code {
            Some(0) => Ok(()),
            Some(45) => Err(io::ErrorKind::AlreadyExists.into()),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    /// 文件指纹在发行版内采集；拒绝链接、硬链接和读期间变化。
    pub(crate) fn fingerprint(&self, path: &str) -> io::Result<Option<FileFingerprint>> {
        if !valid_linux(path) || path.contains(['\\', ':']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let output = self.run(&["/bin/sh", "-c", FINGERPRINT, "fardock", path], b"", 256)?;
        if output.code == Some(44) {
            return Ok(None);
        }
        if output.code != Some(0) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let text = std::str::from_utf8(&output.bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        parse_fingerprint(text).map(Some)
    }

    pub(crate) fn path_exists(&self, path: &str) -> io::Result<bool> {
        if !valid_linux(path) || path.contains(['\\', ':']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let output = self.run(
            &[
                "/bin/sh",
                "-c",
                "[ -e \"$1\" ] || [ -L \"$1\" ]",
                "fardock",
                path,
            ],
            b"",
            1,
        )?;
        match output.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    /// 目录身份用于确认历史根目录没有被替换。
    pub(crate) fn directory_identity(&self, path: &str) -> io::Result<(u64, u64)> {
        if !valid_linux(path) || path.contains(['\\', ':']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let output = self.run(
            &["/bin/sh", "-c", DIRECTORY_IDENTITY, "fardock", path],
            b"",
            128,
        )?;
        if output.code != Some(0) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let text = std::str::from_utf8(&output.bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        let mut fields = text.split_whitespace();
        let device = fields
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or(io::ErrorKind::InvalidData)?;
        let inode = fields
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or(io::ErrorKind::InvalidData)?;
        if fields.next().is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((device, inode))
    }

    /// 仅在原文件指纹仍匹配时，发行版内原子改名并删除；改名后的再次校验失败会尝试原位回滚。
    pub(crate) fn remove_file_if_unchanged(
        &self,
        path: &str,
        expected: &FileFingerprint,
    ) -> io::Result<()> {
        let quarantine = format!("{path}.fardock-delete-{}", uuid::Uuid::new_v4());
        let output = self.run(
            &[
                "/bin/sh",
                "-c",
                REMOVE_IF_UNCHANGED,
                "fardock",
                path,
                &quarantine,
                &expected.device.to_string(),
                &expected.inode.to_string(),
                &expected.links.to_string(),
                &expected.size.to_string(),
                &expected.modified_seconds.to_string(),
                &hex(&expected.digest),
            ],
            b"",
            64,
        )?;
        if output.code == Some(0) {
            Ok(())
        } else {
            Err(if output.code == Some(45) {
                io::ErrorKind::AlreadyExists
            } else {
                io::ErrorKind::PermissionDenied
            }
            .into())
        }
    }

    /// 不覆盖已有路径；在原目录写入并校验暂存文件，再用无 clobber 改名提交。
    /// 流式恢复本机备份，避免把可能很大的会话文件整体读进内存。
    pub(crate) fn create_file_from_reader<R>(
        &self,
        path: &str,
        reader: R,
        size: u64,
        modified_seconds: i64,
        digest: &[u8; 20],
    ) -> io::Result<()>
    where
        R: Read + Send + 'static,
    {
        if !valid_linux(path) || path.contains(['\\', ':']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let size = size.to_string();
        let modified = modified_seconds.to_string();
        let expected = hex(digest);
        let output = run_reader(
            self.distro.as_deref(),
            &[
                "/bin/sh",
                "-c",
                CREATE_IF_ABSENT,
                "fardock",
                path,
                &size,
                &modified,
                &expected,
            ],
            reader,
            64,
            TIMEOUT,
        )?;
        if output.code == Some(0) {
            Ok(())
        } else {
            Err(if output.code == Some(45) {
                io::ErrorKind::AlreadyExists
            } else {
                io::ErrorKind::PermissionDenied
            }
            .into())
        }
    }

    pub(crate) fn home(&self) -> io::Result<String> {
        // 首次调用可能要先启动发行版，比普通命令慢。
        let out = run(
            self.distro.as_deref(),
            &["/bin/sh", "-c", "printf %s \"$HOME\""],
            b"",
            4096,
            Duration::from_secs(30),
        )?;
        String::from_utf8(out.bytes)
            .ok()
            .filter(|s| out.code == Some(0) && valid_linux(s))
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

const READ: &str = r#"[ -e "$1" ] || exit 44
[ -f "$1" ] || exit 1
exec cat -- "$1""#;

const FINGERPRINT: &str = r#"set -eu
p=$1
[ -f "$p" ] && [ ! -L "$p" ] || exit 44
[ "$(realpath -e -- "$p")" = "$p" ] || exit 1
before=$(stat -c '%d %i %h %s %Y' -- "$p") || exit 1
[ "$(stat -c '%h' -- "$p")" = 1 ] || exit 1
digest=$(sha1sum < "$p" | cut -d ' ' -f 1) || exit 1
after=$(stat -c '%d %i %h %s %Y' -- "$p") || exit 1
[ "$before" = "$after" ] || exit 45
printf '%s %s\n' "$after" "$digest""#;

const DIRECTORY_IDENTITY: &str = r#"set -eu
p=$1
[ -d "$p" ] && [ ! -L "$p" ] || exit 1
[ "$(realpath -e -- "$p")" = "$p" ] || exit 1
stat -c '%d %i' -- "$p""#;

const REMOVE_IF_UNCHANGED: &str = r#"set -eu
src=$1; moved=$2; expected="$3 $4 $5 $6 $7"; expected_digest=$8
parent=$(dirname -- "$src"); name=$(basename -- "$src"); quarantine=$(basename -- "$moved")
cd -- "$parent" || exit 1
[ "$(pwd -P)" = "$parent" ] || exit 1
[ -f "$name" ] && [ ! -L "$name" ] || exit 44
stamp() { stat -c '%d %i %h %s %Y' -- "$1"; }
valid() { [ "$(stamp "$1")" = "$expected" ] && [ "$(sha1sum < "$1" | cut -d ' ' -f 1)" = "$expected_digest" ]; }
valid "$name" || exit 45
[ ! -e "$quarantine" ] && [ ! -L "$quarantine" ] || exit 45
mv -n -- "$name" "$quarantine" || exit 1
[ ! -e "$name" ] && [ -f "$quarantine" ] || exit 45
if valid "$quarantine" && rm -- "$quarantine"; then exit 0; fi
if [ ! -e "$name" ] && [ ! -L "$name" ]; then mv -n -- "$quarantine" "$name" || exit 1; fi
exit 45"#;

const CREATE_IF_ABSENT: &str = r#"set -eu
umask 077
target=$1; size=$2; modified=$3; digest=$4
parent=$(dirname -- "$target"); name=$(basename -- "$target")
cd -- "$parent" || exit 1
[ "$(pwd -P)" = "$parent" ] || exit 1
[ ! -e "$name" ] && [ ! -L "$name" ] || exit 45
t=$(mktemp .fardock-restore.XXXXXX) || exit 1
trap 'rm -f -- "$t"' EXIT
cat > "$t" || exit 1
[ "$(wc -c < "$t")" = "$size" ] || exit 1
[ "$(sha1sum < "$t" | cut -d ' ' -f 1)" = "$digest" ] || exit 1
touch -m -d "@$modified" -- "$t" || exit 1
mv -n -- "$t" "$name" || exit 1
[ ! -e "$t" ] || exit 45
[ -f "$name" ] && [ ! -L "$name" ] && [ "$(wc -c < "$name")" = "$size" ] && [ "$(sha1sum < "$name" | cut -d ' ' -f 1)" = "$digest" ]"#;

fn parse_fingerprint(text: &str) -> io::Result<FileFingerprint> {
    let mut fields = text.split_whitespace();
    let device = fields
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let inode = fields
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let links = fields
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let size = fields
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let modified_seconds = fields
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidData)?;
    let digest = fields.next().ok_or(io::ErrorKind::InvalidData)?;
    if fields.next().is_some() || digest.len() != 40 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = [0u8; 20];
    let (pairs, _) = digest.as_bytes().as_chunks::<2>();
    for (index, pair) in pairs.iter().enumerate() {
        let pair = std::str::from_utf8(pair).map_err(|_| io::ErrorKind::InvalidData)?;
        bytes[index] = u8::from_str_radix(pair, 16).map_err(|_| io::ErrorKind::InvalidData)?;
    }
    Ok(FileFingerprint {
        device,
        inode,
        links,
        size,
        modified_seconds,
        digest: bytes,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

const REPLACE: &str = r#"umask 077
hash() { sha256sum | cut -d ' ' -f 1; }
[ -L "$1" ] && exit 1
mkdir -p -- "$(dirname -- "$1")" || exit 1
t=$(mktemp "$1.XXXXXX") || exit 1
trap 'rm -f -- "$t"' EXIT
cat > "$t" || exit 1
[ "$(hash < "$t")" = "$3" ] || exit 1
if [ "$2" = - ]; then
  [ -e "$1" ] && exit 45
else
  [ -f "$1" ] && [ "$(hash < "$1")" = "$2" ] || exit 45
fi
mv -f -- "$t" "$1""#;

#[derive(Debug)]
pub(crate) struct Output {
    pub code: Option<i32>,
    pub bytes: Vec<u8>,
}

pub(crate) fn command(distro: Option<&str>) -> Option<Command> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if distro.is_some_and(|name| !valid_distro(name)) {
            return None;
        }
        let mut cmd = Command::new(crate::terminal::system_program("wsl.exe").trim_matches('"'));
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        if let Some(name) = distro {
            cmd.args(["--distribution", name]);
        }
        Some(cmd)
    }
    #[cfg(not(windows))]
    {
        let _ = distro;
        None
    }
}

/// 在发行版内执行固定程序。`--exec` 不经登录 Shell，也不会展开参数。
pub(crate) fn run(
    distro: Option<&str>,
    args: &[&str],
    input: &[u8],
    limit: usize,
    timeout: Duration,
) -> io::Result<Output> {
    let mut cmd = command(distro).ok_or(io::ErrorKind::NotFound)?;
    cmd.arg("--exec").args(args);
    collect(cmd, input, limit, timeout)
}

fn run_reader<R>(
    distro: Option<&str>,
    args: &[&str],
    reader: R,
    limit: usize,
    timeout: Duration,
) -> io::Result<Output>
where
    R: Read + Send + 'static,
{
    let mut cmd = command(distro).ok_or(io::ErrorKind::NotFound)?;
    cmd.arg("--exec").args(args);
    collect_reader(cmd, reader, limit, timeout)
}

fn collect(cmd: Command, input: &[u8], limit: usize, timeout: Duration) -> io::Result<Output> {
    collect_reader(cmd, io::Cursor::new(input.to_vec()), limit, timeout)
}

fn collect_reader<R>(
    mut cmd: Command,
    mut reader: R,
    limit: usize,
    timeout: Duration,
) -> io::Result<Output>
where
    R: Read + Send + 'static,
{
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    // 写入和读取分开，避免两端管道同时写满。提前退出的子进程由退出码报告。
    std::thread::spawn(move || {
        let _ = io::copy(&mut reader, &mut stdin);
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(limit as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    let received = rx.recv_timeout(timeout);
    let bytes = match received {
        Ok(Ok(bytes)) => bytes,
        other => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(match other {
                Ok(Err(err)) => err,
                _ => io::ErrorKind::TimedOut.into(),
            });
        }
    };
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Output {
                code: status.code(),
                bytes,
            });
        }
        if limit > 0 && bytes.len() >= limit {
            // 调用方会按长度识别截断；不必等对端把剩余内容写完。
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Output {
                code: Some(0),
                bytes,
            });
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 只读注册表，不启动发行版。
pub(crate) fn default_distro() -> Option<String> {
    #[cfg(windows)]
    {
        const ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
        let id = registry_text(ROOT, "DefaultDistribution")?;
        registry_text(&format!("{ROOT}\\{id}"), "DistributionName").filter(|s| valid_distro(s))
    }
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
fn registry_text(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut buffer = [0u16; 256];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: 名称以 NUL 结尾，缓冲区与字节数对应，调用期间均有效。
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0)?;
    String::from_utf16(&buffer[..end]).ok()
}

/// 按 Microsoft C 运行库的 argv 规则加引号。ConPTY 只拼接命令行，不会代为处理。
pub(crate) fn quote(arg: &str) -> String {
    // 与标准库一致，只给需要的参数加引号；wsl.exe 自己的选项保持原样。
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for ch in arg.chars() {
        match ch {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(ch);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

// 用户的 nvm、~/.local/bin 等常只在交互登录配置里加入 PATH，所以先经用户的 Shell。
// 配置文件可能改写供应商、代理变量或切换目录；进入 CLI 前恢复本次启动的值。
const LOGIN: &str = r#"i=$1 n=$2
shift 2
for k in $n; do eval "export CLI_MANAGER_KEEP_$k=\"\${$k-}\""; done
export CLI_MANAGER_KEEP_DIR="$PWD"
s=${SHELL:-$(getent passwd "$(id -u)" 2>/dev/null | cut -d : -f 7)}
[ -x "$s" ] || s=/bin/sh
case ${s##*/} in
bash|zsh|ksh) exec "$s" -lic 'exec /bin/sh -c "$0" cli-manager "$@"' "$i" "$n" "$@" ;;
fish) exec "$s" -lic 'exec /bin/sh -c $argv[1] cli-manager $argv[2..-1]' -- "$i" "$n" "$@" ;;
*) exec /bin/sh -c "$i" cli-manager "$n" "$@" ;;
esac"#;

const ENTER: &str = r#"n=$1
shift
for k in $n; do eval "export $k=\"\$CLI_MANAGER_KEEP_$k\"; unset CLI_MANAGER_KEEP_$k"; done
cd -- "$CLI_MANAGER_KEEP_DIR" || exit 1
unset CLI_MANAGER_KEEP_DIR
PATH="$PATH:$HOME/.local/bin"
command -v -- "$1" >/dev/null 2>&1 || {
  printf '%s\n' "WSL 发行版内未找到 $1，请先在其中安装 / $1 is not installed in this WSL distribution" >&2
  exit 127
}
exec "$@""#;

/// 交给 `wsl.exe --exec` 的参数。`names` 是要在登录配置之后恢复的变量名。
pub(crate) fn login_command(names: &[String], program: &str, args: &[String]) -> Vec<String> {
    let mut names: Vec<_> = names
        .iter()
        .filter(|name| {
            !name.is_empty()
                && !name.starts_with(|c: char| c.is_ascii_digit())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    names.dedup();
    [
        "/bin/sh",
        "-c",
        LOGIN,
        "cli-manager",
        ENTER,
        &names.join(" "),
        program,
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(args.iter().cloned())
    .collect()
}

#[cfg(all(test, windows))]
#[path = "wsl/tests.rs"]
mod tests;
#[cfg(all(test, windows))]
pub(crate) use tests::script as posix_script;
