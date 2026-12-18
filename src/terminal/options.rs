//! 项目参数是 argv，不是提交给 Shell 的文本。编辑器、持久化和进程创建共用校验。

use crate::model::Language;
use std::collections::{HashMap, HashSet};

pub(crate) fn validate_launch(args: &str, env: &str, lang: Language) -> Result<(), String> {
    parse_args(args, lang)?;
    parse_env(env, lang)?;
    Ok(())
}

// 即使在双引号内，cmd 也会展开 % 变量；npm 批处理还可能再转发一次。
pub(crate) fn safe_argument(value: &str) -> bool {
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

pub(super) fn parse_args(raw: &str, lang: Language) -> Result<Vec<String>, String> {
    if raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(lang
            .t(
                "启动参数过长或含控制字符",
                "Arguments too long or contain control characters",
            )
            .into());
    }
    let args = crate::platform::shell::argument_words(raw, lang)?;
    for arg in &args {
        if (arg.starts_with('-') || arg.contains('='))
            && sensitive(arg.split('=').next().unwrap_or_default())
        {
            return Err(lang
                .t(
                    "请勿在参数中填写凭据",
                    "Do not store credentials in arguments",
                )
                .into());
        }
    }
    Ok(args)
}

pub(crate) fn reserved(key: &str) -> bool {
    if cfg!(target_os = "macos")
        && (key.starts_with("DYLD_")
            || matches!(
                key,
                "ZDOTDIR" | "LD_PRELOAD" | "LD_LIBRARY_PATH" | "XDG_CONFIG_HOME" | "SSH_AUTH_SOCK"
            ))
    {
        return true;
    }
    matches!(
        key,
        "PATH"
            | "FARDOCK_AGENT_CHANNEL"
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

pub(crate) fn parse_env(raw: &str, lang: Language) -> Result<HashMap<String, String>, String> {
    if raw.trim().is_empty() {
        return Ok(HashMap::new());
    }
    if raw.len() > 16384 {
        return Err(lang.t("环境变量过长", "Environment is too large").into());
    }
    // 不转发 serde 错误或输入片段，以免面板和日志暴露配置值。
    let env: HashMap<String, String> = serde_json::from_str(raw).map_err(|_| {
        lang.t(
            "环境变量需为 JSON 字符串键值对象",
            "Use a JSON object with string values",
        )
    })?;
    let mut seen = HashSet::new();
    for (name, value) in &env {
        let key = name.to_ascii_uppercase();
        if sensitive(&key) || reserved(&key) {
            return Err(lang
                .t(
                    "不能保存敏感或系统保留的环境变量",
                    "Sensitive or reserved environment variables are not allowed",
                )
                .into());
        }
        if key.is_empty()
            || key.starts_with(|ch: char| ch.is_ascii_digit())
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !seen.insert(key)
            || value.chars().any(char::is_control)
        {
            return Err(lang
                .t(
                    "环境变量名无效、重复或值含控制字符",
                    "Invalid or duplicate environment name, or control character in value",
                )
                .into());
        }
    }
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn unix_arguments_are_literal_words_without_expansion() {
        let raw = r#"--dir /tmp/a\ b --value '中 & $HOME | 50%' "" "a\"b""#;
        assert_eq!(
            parse_args(raw, Language::English).unwrap(),
            [
                "--dir",
                "/tmp/a b",
                "--value",
                "中 & $HOME | 50%",
                "",
                "a\"b"
            ]
        );
        assert!(parse_args("--api-key=secret", Language::English).is_err());
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn project_options_parse_quoted_arguments_and_preserve_windows_paths() {
        let args = parse_args(
            r#"  --limit=4 --name '两个 字' "C:\work space\" "" tail  "#,
            Language::English,
        )
        .unwrap();
        assert_eq!(
            args,
            [
                "--limit=4",
                "--name",
                "两个 字",
                "C:\\work space\\",
                "",
                "tail"
            ]
        );
        assert_eq!(
            parse_env(r#"{"DEMO":"你好","COLOR_MODE":"dark"}"#, Language::Chinese).unwrap()["DEMO"],
            "你好"
        );
    }

    #[test]
    fn invalid_launch_fields_do_not_echo_input() {
        for args in [
            "--token hidden",
            "--api-key=hidden",
            #[cfg(not(target_os = "macos"))]
            "x & hidden",
            #[cfg(not(target_os = "macos"))]
            "hidden%TEMP%",
            "hidden\nx",
            "'hidden",
        ] {
            let err = validate_launch(args, "", Language::English).unwrap_err();
            assert!(!err.contains("hidden"));
        }
        for name in [
            "Path",
            "ComSpec",
            "NoDefaultCurrentDirectoryInExePath",
            "BASH_ENV",
            "NODE_OPTIONS",
            "API_KEY",
            "Service_ToKeN",
            "SECRET",
            "PASSWORD",
            "accessToken",
            "1abc",
            "A=B",
            "",
        ] {
            let env = serde_json::json!({name: "hidden"}).to_string();
            let err = validate_launch("", &env, Language::Chinese).unwrap_err();
            assert!(!err.contains("hidden"));
        }
        for raw in [
            r#"{"A":1}"#,
            r#"{"A":"\u0000"}"#,
            r#"{"a":"1","A":"2"}"#,
            "[1]",
            "{",
        ] {
            assert!(validate_launch("", raw, Language::Chinese).is_err());
        }
    }
}
