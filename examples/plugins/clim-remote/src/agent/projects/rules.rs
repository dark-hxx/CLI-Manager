//! 项目字段的校验，与宿主本机的项目表单同一套规则
//! （`src/terminal/options.rs`、`src/terminal/startup.rs`、`src/model/tree.rs`）。
//! 插件是独立工程，不能直接引用；改动时两边一起改。
use super::EnvVars;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use std::{collections::HashSet, path::PathBuf};

/// 与主控端 `src/remote.rs` 收项目时的上限一致，超出的整条会被它丢掉。
pub const MAX_NAME: usize = 120;
pub const MAX_FOLDER_NAME: usize = 80;
pub const MAX_FOLDER_DEPTH: usize = 32;

/// 填写内容不合规。错误码里没有对应的一类，主控端遇到 `Internal` 会原样显示说明，
/// 因此说明必须可读，且不带用户填写的值。
pub fn refused(zh: &str, en: &str) -> RpcError {
    RpcError::new(ErrorCode::Internal, format!("{zh} / {en}"))
}

/// 可以在主控端界面上安全显示的一段文字。
pub fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= max
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}')
        })
}

pub fn project_name(raw: &str) -> Result<String, RpcError> {
    let name = raw.trim();
    if !label(name, MAX_NAME) {
        return Err(refused(
            "项目名称过长或含控制字符",
            "Project name is too long or contains control characters",
        ));
    }
    Ok(name.into())
}

pub fn folder_name(raw: &str) -> Result<String, RpcError> {
    let name = raw.trim();
    if !label(name, MAX_FOLDER_NAME) || name.contains('/') {
        return Err(refused(
            "请输入有效的目录名，不能过长，也不能包含 / 或控制字符",
            "Enter a shorter folder name without / or control characters",
        ));
    }
    Ok(name.into())
}

pub fn color(rgb: u32) -> Result<u32, RpcError> {
    if rgb > 0xff_ffff {
        return Err(refused("颜色无效", "Invalid color"));
    }
    Ok(rgb)
}

pub fn icon(raw: &str) -> Result<String, RpcError> {
    let icon = raw.trim();
    if !label(icon, 64) {
        return Err(refused("图标无效", "Invalid icon"));
    }
    Ok(icon.into())
}

/// 被控端已存在的目录。读磁盘，调用时不要持锁。
pub fn directory(raw: &str) -> Result<PathBuf, RpcError> {
    let path = PathBuf::from(raw.trim());
    if raw.chars().any(char::is_control) || !path.is_absolute() {
        return Err(refused(
            "请填写对方电脑上的绝对路径",
            "Enter an absolute path on the remote computer",
        ));
    }
    super::validate_project_dir(&path, false).map_err(|_| {
        refused(
            "目录不存在、无法访问，或是磁盘根目录",
            "The folder does not exist, is unreadable, or is a drive root",
        )
    })
}

// 即使在双引号内，cmd 也会展开 % 变量；npm 批处理还可能再转发一次。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn safe_argument(value: &str) -> bool {
    !value.chars().any(char::is_control)
        && !value.contains(['"', '%', '!', '^', '&', '|', '<', '>'])
}

fn sensitive(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.split(['-', '_']).any(|part| {
        matches!(
            part,
            "KEY"
                | "PASSWORD"
                | "PASSWD"
                | "SECRET"
                | "TOKEN"
                | "AUTHORIZATION"
                | "CREDENTIAL"
                | "CREDENTIALS"
                | "COOKIE"
                | "APIKEY"
        )
    }) || ["TOKEN", "PASSWORD", "SECRET", "PRIVATEKEY", "APIKEY"]
        .iter()
        .any(|suffix| upper.ends_with(suffix))
}

pub fn parse_args(raw: &str) -> Result<Vec<String>, RpcError> {
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(refused(
            "启动参数过长或含控制字符",
            "Arguments too long or contain control characters",
        ));
    }
    let args = argument_words(raw)?;
    for arg in &args {
        if (arg.starts_with('-') || arg.contains('='))
            && sensitive(arg.split('=').next().unwrap_or_default())
        {
            return Err(refused(
                "请勿在参数中填写凭据",
                "Do not store credentials in arguments",
            ));
        }
    }
    Ok(args)
}

#[cfg(windows)]
fn argument_words(raw: &str) -> Result<Vec<String>, RpcError> {
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quoted = None;
    let mut started = false;
    // 反斜线是 Windows 路径字符，不是转义符。空引号表示一个空参数。
    for ch in raw.chars() {
        if quoted == Some(ch) {
            quoted = None;
        } else if quoted.is_none() && matches!(ch, '\'' | '"') {
            quoted = Some(ch);
            started = true;
        } else if quoted.is_none() && ch.is_whitespace() {
            if started {
                args.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            started = true;
            word.push(ch);
        }
    }
    if quoted.is_some() {
        return Err(refused(
            "启动参数的引号未闭合",
            "Unclosed quote in arguments",
        ));
    }
    if started {
        args.push(word);
    }
    if args.iter().any(|arg| !safe_argument(arg)) {
        return Err(refused(
            "启动参数不能包含命令控制符",
            "Arguments cannot contain shell metacharacters",
        ));
    }
    Ok(args)
}

#[cfg(not(windows))]
fn argument_words(raw: &str) -> Result<Vec<String>, RpcError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    shlex::split(raw).ok_or_else(|| refused("启动参数的引号未闭合", "Unclosed quote in arguments"))
}

fn reserved(key: &str) -> bool {
    if cfg!(target_os = "macos")
        && (key.starts_with("DYLD_")
            || matches!(
                key,
                "ZDOTDIR" | "LD_PRELOAD" | "LD_LIBRARY_PATH" | "XDG_CONFIG_HOME" | "SSH_AUTH_SOCK"
            ))
    {
        return true;
    }
    // 会话事件通道的变量由本插件设置，项目不能改写。
    key.starts_with("CLIM_")
        || matches!(
            key,
            "FARDOCK_AGENT_CHANNEL"
                | "PATHEXT"
                | "COMSPEC"
                | "SYSTEMROOT"
                | "WINDIR"
                | "SYSTEMDRIVE"
                | "PROGRAMFILES"
                | "PROGRAMDATA"
                | "LOCALAPPDATA"
                | "APPDATA"
                | "USERPROFILE"
                | "HOME"
                | "HOMEDRIVE"
                | "HOMEPATH"
                | "WSLENV"
                | "CHERE_INVOKING"
                | "NODEFAULTCURRENTDIRECTORYINEXEPATH"
                | "TERM"
                | "COLORTERM"
                | "TERM_PROGRAM"
                | "SHELL"
                | "ENV"
                | "BASH_ENV"
                | "CDPATH"
                | "PSMODULEPATH"
                | "NODE_OPTIONS"
                | "NODE_PATH"
                | "PYTHONHOME"
                | "PYTHONPATH"
                | "PYTHONSTARTUP"
                | "GIT_ASKPASS"
                | "SSH_ASKPASS"
                | "GIT_SSH_COMMAND"
                | "GIT_EXEC_PATH"
        )
}

pub fn check_env(vars: &EnvVars) -> Result<(), RpcError> {
    if vars.0.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > 16384 {
        return Err(refused("环境变量过长", "Environment is too large"));
    }
    let mut seen = HashSet::new();
    for (name, value) in &vars.0 {
        let key = name.to_ascii_uppercase();
        if sensitive(&key) || reserved(&key) {
            return Err(refused(
                "不能保存敏感或系统保留的环境变量",
                "Sensitive or reserved environment variables are not allowed",
            ));
        }
        if key.is_empty()
            || key.starts_with(|ch: char| ch.is_ascii_digit())
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !seen.insert(key)
            || value.chars().any(char::is_control)
        {
            return Err(refused(
                "环境变量名无效、重复或值含控制字符",
                "Invalid or duplicate environment name, or control character in value",
            ));
        }
    }
    Ok(())
}

pub fn check_startup(raw: &str) -> Result<(), RpcError> {
    if raw.len() > 32 * 1024
        || raw
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n'))
    {
        return Err(refused(
            "启动命令不能超过 32 KiB，也不能包含换行以外的控制字符",
            "Startup command exceeds 32 KiB or contains unsupported control characters",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(rows: &[(&str, &str)]) -> EnvVars {
        EnvVars(
            rows.iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        )
    }

    #[test]
    fn invalid_launch_fields_do_not_echo_input() {
        for args in ["--token hidden", "--api-key=hidden", "hidden\nx", "'hidden"] {
            let err = parse_args(args).unwrap_err();
            assert!(!err.message.contains("hidden"), "{}", err.message);
        }
        for name in [
            "PathExt",
            "API_KEY",
            "accessToken",
            "1abc",
            "A=B",
            "",
            "Clim_X",
        ] {
            let err = check_env(&vars(&[(name, "hidden")])).unwrap_err();
            assert!(!err.message.contains("hidden"));
        }
        assert!(check_env(&vars(&[("a", "1"), ("A", "2")])).is_err());
        assert!(check_env(&vars(&[("DEMO", "a\0b")])).is_err());
        check_env(&vars(&[("DEMO", "你好"), ("Path", "tools")])).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn quoted_arguments_keep_windows_paths() {
        assert_eq!(
            parse_args(r#"  --limit=4 --name '两个 字' "C:\work space\" "" tail  "#).unwrap(),
            [
                "--limit=4",
                "--name",
                "两个 字",
                "C:\\work space\\",
                "",
                "tail"
            ]
        );
        assert!(parse_args("x & hidden").is_err());
    }
}
