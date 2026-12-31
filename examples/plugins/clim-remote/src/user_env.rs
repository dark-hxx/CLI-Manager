//! 用户登录环境。
//!
//! 宿主用清空的环境启动插件：PATH 只有系统目录，HOME 指向插件存储目录。远程终端、工具探测和 git
//! 要的是用户平时的环境，所以由插件自己向系统取，并且只放行下面列出的变量：代理、凭据和宿主桥的
//! 令牌都不进入远程终端。无界面 Agent 由用户自己启动，沿用它继承到的环境。
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

static HOSTED: AtomicBool = AtomicBool::new(false);

/// 由宿主作为插件启动时调用一次，之后改取登录环境。
pub fn mark_hosted() {
    HOSTED.store(true, Ordering::Relaxed);
}

/// 启动终端用的基础环境。
pub fn vars() -> BTreeMap<String, String> {
    let mut vars = if HOSTED.load(Ordering::Relaxed) {
        login_vars()
    } else {
        std::env::vars().collect()
    };
    // 拿到令牌就能冒充本插件连接宿主，任何情况下都不能交给远程终端。
    vars.retain(|key, _| !key.to_ascii_uppercase().starts_with("CLIM_"));
    vars
}

/// 查找命令用的 PATH。
pub fn path() -> Option<OsString> {
    vars()
        .into_iter()
        .find(|(key, _)| same_key(key, "PATH"))
        .map(|(_, value)| value.into())
}

/// 用户主目录，不受宿主改写的 HOME 影响。
pub fn home() -> Option<PathBuf> {
    #[cfg(unix)]
    if HOSTED.load(Ordering::Relaxed) {
        return unix::account().map(|(_, home, _)| home);
    }
    dirs::home_dir()
}

/// CLI 存放会话的配置目录。终端里的 CLI 能看到这些变量，查找时也要按它们来。
pub fn cli_config(tool: &str) -> Option<PathBuf> {
    let (key, folder) = match tool {
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude"),
        "codex" => ("CODEX_HOME", ".codex"),
        _ => return None,
    };
    vars()
        .into_iter()
        .find(|(name, value)| same_key(name, key) && !value.is_empty())
        .map(|(_, value)| value.into())
        .or_else(|| Some(home()?.join(folder)))
}

/// 写入一个变量。Windows 的变量名不分大小写，`Path` 与 `PATH` 并存时子进程取到哪个不确定。
pub fn set(vars: &mut BTreeMap<String, String>, key: String, value: String) {
    vars.retain(|old, _| !same_key(old, &key));
    vars.insert(key, value);
}

fn same_key(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

#[cfg(windows)]
const ALLOWED: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "CommonProgramW6432",
    "COMPUTERNAME",
    "ComSpec",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "PUBLIC",
    "SystemDrive",
    "SystemRoot",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];

#[cfg(windows)]
fn login_vars() -> BTreeMap<String, String> {
    // 取不到时退回插件自己的环境：系统命令仍可用，只是找不到用户安装的工具。
    let mut vars: BTreeMap<String, String> = windows::login_block()
        .unwrap_or_else(|| std::env::vars().collect())
        .into_iter()
        .collect();
    vars.retain(|key, _| ALLOWED.iter().any(|name| same_key(name, key)));
    vars
}

#[cfg(windows)]
mod windows {
    use std::ptr;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{TOKEN_DUPLICATE, TOKEN_QUERY},
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    pub(super) fn login_block() -> Option<Vec<(String, String)>> {
        let mut token: HANDLE = ptr::null_mut();
        let mut block = ptr::null_mut();
        // SAFETY: 句柄和环境块都只在这里使用，成功后各释放一次；环境块以两个 NUL 结尾。
        unsafe {
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_DUPLICATE,
                &mut token,
            ) == 0
            {
                return None;
            }
            // 不继承当前进程的环境，否则宿主改写过的 PATH 会混进来。
            let ok = CreateEnvironmentBlock(&mut block, token, 0);
            CloseHandle(token);
            if ok == 0 || block.is_null() {
                return None;
            }
            let mut out = Vec::new();
            let mut at = block.cast::<u16>().cast_const();
            while *at != 0 {
                let mut len = 0;
                while *at.add(len) != 0 {
                    len += 1;
                }
                let line = String::from_utf16_lossy(std::slice::from_raw_parts(at, len));
                // 形如 `=C:=C:\dir` 的是 cmd 的内部变量，名称为空，跳过。
                if let Some((key, value)) = line.split_once('=')
                    && !key.is_empty()
                {
                    out.push((key.to_owned(), value.to_owned()));
                }
                at = at.add(len + 1);
            }
            DestroyEnvironmentBlock(block);
            Some(out)
        }
    }
}

#[cfg(unix)]
fn login_vars() -> BTreeMap<String, String> {
    let mut vars: BTreeMap<String, String> = std::env::vars()
        .filter(|(key, _)| key == "LANG" || key.starts_with("LC_"))
        .collect();
    let mut dirs: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some((name, home, shell)) = unix::account() {
        // 登录 Shell 的配置不执行，只补常见安装位置，与宿主在 macOS 上的做法一致。
        for part in [
            ".local/bin",
            ".npm-global/bin",
            ".cargo/bin",
            ".volta/bin",
            ".bun/bin",
            "Library/pnpm",
            ".local/share/mise/shims",
            ".asdf/shims",
            ".fnm/aliases/default/bin",
        ] {
            dirs.push(home.join(part));
        }
        vars.insert("HOME".into(), home.to_string_lossy().into_owned());
        vars.insert("USER".into(), name.clone());
        vars.insert("LOGNAME".into(), name);
        vars.insert("SHELL".into(), shell);
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/sbin", "/sbin"] {
        dirs.push(dir.into());
    }
    dirs.retain(|dir| dir.is_absolute() && dir.is_dir());
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    if let Ok(path) = std::env::join_paths(dirs) {
        vars.insert("PATH".into(), path.to_string_lossy().into_owned());
    }
    vars
}

#[cfg(unix)]
mod unix {
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
        path::PathBuf,
        ptr,
    };

    /// 系统账号记录里的用户名、主目录和登录 Shell。
    pub(super) fn account() -> Option<(String, PathBuf, String)> {
        let mut buf = vec![0 as libc::c_char; 16 * 1024];
        let mut found = ptr::null_mut();
        // SAFETY: passwd 是纯数据结构，可以零初始化；返回的指针都指向仍存活的 buf。
        unsafe {
            let mut entry: libc::passwd = std::mem::zeroed();
            let rc = libc::getpwuid_r(
                libc::getuid(),
                &mut entry,
                buf.as_mut_ptr(),
                buf.len(),
                &mut found,
            );
            if rc != 0 || found.is_null() || entry.pw_dir.is_null() {
                return None;
            }
            let text = |p: *const libc::c_char| {
                (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
            };
            let home = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(entry.pw_dir).to_bytes()));
            home.is_absolute().then(|| {
                (
                    text(entry.pw_name).unwrap_or_default(),
                    home,
                    text(entry.pw_shell)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "/bin/sh".into()),
                )
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_a_variable_replaces_the_same_name() {
        let mut vars = BTreeMap::from([("Path".to_owned(), "a".to_owned())]);
        set(&mut vars, "PATH".into(), "b".into());
        if cfg!(windows) {
            assert_eq!(vars, BTreeMap::from([("PATH".into(), "b".into())]));
        } else {
            assert_eq!(vars.len(), 2);
        }
    }

    #[cfg(windows)]
    #[test]
    fn login_environment_has_user_paths_and_nothing_unlisted() {
        let vars = login_vars();
        let get = |name: &str| {
            vars.iter()
                .find(|(key, _)| same_key(key, name))
                .map(|(_, value)| value.as_str())
        };
        let profile = get("USERPROFILE").unwrap();
        assert_eq!(std::path::Path::new(profile), dirs::home_dir().unwrap());
        assert!(get("PATH").unwrap().to_lowercase().contains("system32"));
        assert!(get("APPDATA").is_some());
        for key in vars.keys() {
            assert!(ALLOWED.iter().any(|name| same_key(name, key)), "{key}");
        }
    }
}
