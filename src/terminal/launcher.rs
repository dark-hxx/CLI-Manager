use super::{Language, Tool, options::safe_argument, system_program, tty};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

// UI 校验不得访问文件系统；只接受命名配置或本地文件路径，不接受任意命令行。
pub(crate) fn validate_target(tool: Tool, target: &str) -> Result<()> {
    let bytes = target.as_bytes();
    match tool {
        Tool::Codex => ensure!(
            (1..=64).contains(&bytes.len())
                && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
                && bytes
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c)),
            "Invalid Codex profile name"
        ),
        Tool::Claude => ensure!(
            bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/')
                && !target[2..].contains([':', '?', '*'])
                && safe_argument(target)
                && Path::new(target)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
            "Invalid Claude Code settings path"
        ),
        _ => bail!("This tool does not accept a provider"),
    }
    Ok(())
}

pub(super) fn shell_env(tool: Tool, vars: &mut HashMap<String, String>) -> Vec<&'static str> {
    if tool == Tool::GitBash {
        // Git for Windows 的登录脚本默认会跳回 HOME。
        vars.insert("CHERE_INVOKING".into(), "1".into());
    } else if tool == Tool::Wsl && !vars.is_empty() {
        // ConPTY 的 Windows 环境块不允许大小写重复。由 WSLENV 将同一代理值传给 Linux 的两种名称。
        let previous = env::var("WSLENV").unwrap_or_default();
        let mut names: Vec<_> = vars.keys().cloned().collect();
        for proxy in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            if vars.keys().any(|name| name.eq_ignore_ascii_case(proxy)) {
                names.push(proxy.into());
                names.push(proxy.to_ascii_lowercase());
            }
        }
        names.sort_unstable();
        names.dedup();
        let inherited = previous.split(':').filter(|entry| {
            let key = entry.split('/').next().unwrap_or_default();
            !key.is_empty() && !vars.keys().any(|name| name.eq_ignore_ascii_case(key))
        });
        names.extend(inherited.map(str::to_owned));
        vars.insert("WSLENV".into(), names.join(":"));
    }
    let mut aliases = Vec::new();
    if cfg!(windows) && matches!(tool, Tool::GitBash | Tool::Wsl) {
        for key in crate::connections::PROXY_KEYS {
            if vars.contains_key(key) && vars.remove(&key.to_ascii_lowercase()).is_some() {
                aliases.push(key);
            }
        }
    }
    aliases
}

pub(super) fn git_bash_with_proxy(project: &Path, aliases: &[&str]) -> Result<tty::Shell> {
    let path = env::var_os("PATH").unwrap_or_default();
    let program = quoted_program(&program_path(project, Tool::GitBash, &path)?)?;
    let mut command = String::new();
    for key in aliases {
        command.push_str(&format!("export {}=${key}; ", key.to_ascii_lowercase()));
    }
    command.push_str("exec /bin/bash --login -i");
    Ok(tty::Shell::new(
        program,
        vec!["-c".into(), quote_arg(&command)],
    ))
}

pub(super) fn shell(
    project: &Path,
    tool: Tool,
    target: Option<&str>,
    args: &[String],
) -> Result<tty::Shell> {
    let path = env::var_os("PATH").unwrap_or_default();
    shell_with_path(project, tool, target, args, &path)
}

fn shell_with_path(
    project: &Path,
    tool: Tool,
    target: Option<&str>,
    args: &[String],
    path: &OsStr,
) -> Result<tty::Shell> {
    if let Some(value) = target {
        validate_target(tool, value)?;
    }
    if Tool::CLIS.contains(&tool) {
        let program = program_path(project, tool, path)?;
        return cli_shell(&program, tool, target, args);
    }
    ensure!(args.is_empty(), "CLI arguments cannot be passed to a shell");
    let (exe, options) = match tool {
        Tool::PowerShell => (
            system_program("WindowsPowerShell\\v1.0\\powershell.exe"),
            vec!["-NoLogo".into()],
        ),
        Tool::Pwsh => (
            quoted_program(&program_path(project, tool, path)?)?,
            vec!["-NoLogo".into()],
        ),
        Tool::Cmd => (system_program("cmd.exe"), vec!["/D".into()]),
        Tool::GitBash => (
            quoted_program(&program_path(project, tool, path)?)?,
            vec!["--login".into(), "-i".into()],
        ),
        // wsl.exe 从 CreateProcess 的工作目录自行做 Windows → 发行版路径映射。
        Tool::Wsl => (system_program("wsl.exe"), vec![]),
        _ => bail!("Unsupported shell"),
    };
    Ok(tty::Shell::new(exe, options))
}

fn program_path(project: &Path, tool: Tool, path: &OsStr) -> Result<PathBuf> {
    // 只解析宿主的绝对 PATH；排除项目内同名文件、子目录和解析到项目内的链接。
    let project = project
        .canonicalize()
        .context("Project directory unavailable")?;
    let allowed = |bin: &Path| {
        bin.is_absolute()
            && bin.is_file()
            && bin
                .canonicalize()
                .is_ok_and(|file| !file.starts_with(&project))
    };
    for dir in env::split_paths(path).filter(|p| p.is_absolute()) {
        if tool == Tool::GitBash {
            // 不选 System32\bash.exe (WSL)，也不启动另开窗口的 git-bash.exe。
            if let Some(root) = dir.parent()
                && (dir.join("git.exe").is_file() || root.join("cmd/git.exe").is_file())
            {
                let bash = root.join("bin/bash.exe");
                if allowed(&bash) {
                    return Ok(bash);
                }
            }
            continue;
        }
        for ext in ["exe", "cmd"] {
            if ext == "cmd" && tool == Tool::Pwsh {
                continue;
            }
            let bin = dir.join(format!("{}.{ext}", tool.command()));
            if allowed(&bin) {
                return Ok(bin);
            }
        }
    }
    if matches!(tool, Tool::GitBash | Tool::Pwsh) {
        for (key, relative) in [
            ("ProgramFiles", ""),
            ("ProgramFiles(x86)", ""),
            ("LOCALAPPDATA", "Programs"),
        ] {
            let Some(root) = env::var_os(key) else {
                continue;
            };
            let bin = PathBuf::from(root)
                .join(relative)
                .join(if tool == Tool::GitBash {
                    "Git/bin/bash.exe"
                } else {
                    "PowerShell/7/pwsh.exe"
                });
            if allowed(&bin) {
                return Ok(bin);
            }
        }
    }
    bail!(
        "{} not found in PATH or installation directories",
        tool.label()
    )
}

pub(crate) fn valid_shell_path(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    let bytes = text.as_bytes();
    (4..=1024).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
        && !text[2..].contains([':', '?', '*'])
        && text[3..]
            .split(['\\', '/'])
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
        && safe_argument(text)
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

// 添加和每次启动都核对，不让项目目录里的同名程序替换显式选择。
pub(crate) fn check_shell_file(
    project: Option<&Path>,
    program: &Path,
    lang: Language,
) -> Result<()> {
    ensure!(
        valid_shell_path(program)
            && crate::extensions::local_drive_metadata(program).is_some_and(|m| m.is_file()),
        lang.t(
            "请选择存在的本地 .exe 文件，不支持链接",
            "Choose an existing local .exe, not a link"
        )
    );
    if let Some(project) = project {
        let dir = project
            .canonicalize()
            .context(lang.t("无法验证项目目录", "Cannot verify project directory"))?;
        let file = program
            .canonicalize()
            .context(lang.t("无法验证程序", "Cannot verify shell"))?;
        ensure!(
            !file
                .ancestors()
                .any(|ancestor| ancestor.as_os_str().eq_ignore_ascii_case(dir.as_os_str())),
            lang.t("不能启动项目内的程序", "Shell must be outside the project")
        );
    }
    Ok(())
}

pub(super) fn custom_shell(project: &Path, program: &Path, lang: Language) -> Result<tty::Shell> {
    check_shell_file(Some(project), program, lang)?;
    let args = if program
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe"))
    {
        vec!["/D".to_owned()]
    } else {
        Vec::new()
    };
    Ok(tty::Shell::new(quoted_program(program)?, args))
}

fn quoted_program(path: &Path) -> Result<String> {
    let file = path.to_str().context("Invalid program path")?;
    ensure!(safe_argument(file), "Unsupported program path");
    Ok(format!("\"{file}\""))
}

fn quote_arg(value: &str) -> String {
    // ConPTY 按原样拼接。结束引号前的反斜线在 Windows argv 解析时会折半。
    let suffix = &value[value.trim_end_matches('\\').len()..];
    format!("\"{value}{suffix}\"")
}

fn cli_shell(bin: &Path, tool: Tool, target: Option<&str>, extra: &[String]) -> Result<tty::Shell> {
    let program = quoted_program(bin)?;
    let mut args = Vec::new();
    if let Some(value) = target {
        let flag = match tool {
            Tool::Codex => "--profile",
            Tool::Claude => {
                ensure!(
                    Path::new(value).is_file(),
                    "Claude Code settings file not found"
                );
                "--settings"
            }
            _ => bail!("This tool does not accept a provider"),
        };
        ensure!(
            !extra.iter().any(|arg| arg.split('=').next() == Some(flag)
                || tool == Tool::Codex && arg.starts_with("-p")),
            "Launch arguments conflict with the selected provider"
        );
        args.extend([flag.to_owned(), quote_arg(value)]);
    }
    args.extend(extra.iter().map(|arg| quote_arg(arg)));
    if bin.extension() != Some(OsStr::new("cmd")) {
        return Ok(tty::Shell::new(program, args));
    }
    // /S /C 只去掉最外层引号，保留脚本与每个参数自己的引号。
    let command = std::iter::once(program)
        .chain(args)
        .collect::<Vec<_>>()
        .join(" ");
    ensure!(
        command.encode_utf16().count() < 8100,
        "CLI command too long"
    );
    let mut options = vec!["/D".into(), "/V:OFF".into(), "/S".into(), "/C".into()];
    options.push(format!("\"{command}\""));
    Ok(tty::Shell::new(system_program("cmd.exe"), options))
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn saved_proxy_reaches_new_terminals_and_status_only_reaches_codex() -> Result<()> {
        use super::super::{Runtime, Session};
        use crate::model::Settings;
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("project");
        std::fs::create_dir(&dir)?;
        let config = tmp.path().join("workspace.json");
        let state = serde_json::json!({
            "version":6, "projects":[{"name":"First","id":1,"path":dir,"proxy":"Global"}],
            "order":[1],"last":1,"connections":{
                "global":{"Custom":{"url":"http://127.0.0.1:7788","bypass":"localhost"}},
                "cli":{"codex":"Direct"}
            },
            "appearance":{"status_enabled":true,"low_memory":true}
        });
        Settings::from_bytes(&serde_json::to_vec(&state)?)?.save(&config)?;
        let saved = Settings::load(&config)?;
        let project = saved.project(1).unwrap();
        let runtime = Runtime {
            cmd_init: false,
            agent_key: None,
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: saved.connections.for_project(&project.proxy),
            history: saved.appearance.scrollback(),
            status: saved.appearance.status_line(Tool::Codex),
        };
        assert_eq!(runtime.history, 1000);
        let mut env = HashMap::new();
        let mut args = Vec::new();
        runtime.configure(Tool::Cmd, &mut args, &mut env)?;
        assert_eq!(env["HTTP_PROXY"], "http://127.0.0.1:7788");
        assert!(args.is_empty());
        env.clear();
        let config_dir = tmp.path().join(".codex");
        std::fs::create_dir(&config_dir)?;
        let runtime = Runtime {
            home: Some(tmp.path().to_owned()),
            ..runtime
        };
        runtime.configure(Tool::Codex, &mut args, &mut env)?;
        assert_eq!(env["CODEX_HOME"], config_dir.to_string_lossy());
        let bin = tmp.path().join("codex.cmd");
        std::fs::write(
            &bin,
            concat!(
                "@echo off\r\n",
                "if /I not \"%CODEX_HOME%\"==\"%~dp0.codex\" exit /b 10\r\n",
                "if not \"%HTTP_PROXY%\"==\"http://127.0.0.1:7788\" exit /b 11\r\n",
                "if not \"%NO_PROXY%\"==\"localhost,127.0.0.1,::1\" exit /b 12\r\n",
                "if not \"%~1\"==\"-c\" exit /b 13\r\n",
                "if not \"%~2\"==\"tui.status_line=['model-with-reasoning','current-dir','git-branch','context-remaining']\" exit /b 14\r\n",
                "exit /b 0\r\n"
            ),
        )?;
        let program = cli_shell(&bin, Tool::Codex, None, &args)?;
        let (session, _) = Session::start_with_snapshot(&dir, program, env, None, runtime.history)?;
        let until = Instant::now() + Duration::from_secs(10);
        while !session.done() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(session.code(), Some(0));
        assert!(
            runtime
                .configure(Tool::Codex, &mut args, &mut HashMap::new())
                .is_err()
        );
        Ok(())
    }

    use super::*;

    #[test]
    fn profiles_are_names_not_options_or_commands() {
        for value in ["fast", "_team.2-prod", "21"] {
            assert!(validate_target(Tool::Codex, value).is_ok());
        }
        for value in ["", "--help", ".env", "p q", "p&x", "foo\n", &"a".repeat(65)] {
            assert!(validate_target(Tool::Codex, value).is_err());
        }
        assert!(validate_target(Tool::Cmd, "fast").is_err());
    }

    #[test]
    #[cfg(windows)]
    fn settings_require_a_local_json_path_and_never_expose_invalid_input() {
        assert!(validate_target(Tool::Claude, r"D:\团队 配置\Local (test).JSON").is_ok());
        for value in [
            "settings.json",
            r"C:settings.json",
            r"\\host\share\settings.json",
            r"\\?\C:\settings.json",
            r"C:\settings.yaml",
            r"C:\a:b.json",
            r"C:\%TEMP%\settings.json",
            r"C:\!env!\a.json",
            r"C:\a&b.json",
            "C:\\a\"\r\nb.json",
        ] {
            let err = validate_target(Tool::Claude, value).unwrap_err();
            assert!(!err.to_string().contains(value));
        }
    }

    #[test]
    #[cfg(windows)]
    fn absolute_exe_is_launched_directly_and_never_from_the_project() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        let bin = tmp.path().join("工具 bin");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&bin)?;
        std::fs::write(project.join("codex.exe"), [])?;
        let shadow_path = env::join_paths([Path::new("."), &project])?;
        assert!(shell_with_path(&project, Tool::Codex, None, &[], &shadow_path).is_err());
        let exe = bin.join("codex.exe");
        std::fs::write(&exe, [])?;
        let path = env::join_paths([&project, &bin])?;
        let program = format!("\"{}\"", exe.display());
        assert_eq!(
            shell_with_path(&project, Tool::Codex, Some("team-2"), &[], &path)?,
            tty::Shell::new(
                program.clone(),
                vec!["--profile".into(), "\"team-2\"".into()]
            )
        );
        assert_eq!(
            shell_with_path(&project, Tool::Codex, None, &[], &path)?,
            tty::Shell::new(program, vec![])
        );
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn conpty_forwards_each_target_as_one_argument_to_local_test_shims() -> Result<()> {
        use super::super::Session;
        use std::time::{Duration, Instant};

        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("项目 工作区");
        let bin = tmp.path().join("CLI 工具");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&bin)?;
        let path = env::join_paths([&bin])?;
        let settings = tmp.path().join("配置 file.json");
        let target = settings.to_str().unwrap();
        assert!(shell_with_path(&project, Tool::Claude, Some(target), &[], &path).is_err());
        std::fs::write(&settings, "{}")?;
        for (tool, file, value, check) in [
            (
                Tool::Codex,
                "codex.cmd",
                "team-a",
                "if not \"%~2\"==\"team-a\" exit /b 11",
            ),
            (
                Tool::Claude,
                "claude.cmd",
                target,
                "if not exist \"%~2\" exit /b 12",
            ),
        ] {
            std::fs::write(project.join(file), "@exit /b 50\r\n")?;
            std::fs::write(
                bin.join(file),
                format!(
                    "@echo off\r\n{check}\r\nif not \"%~3\"==\"\" exit /b 13\r\necho ARG=%~1\r\nexit /b 0\r\n"
                ),
            )?;
            let shell = shell_with_path(&project, tool, Some(value), &[], &path)?;
            let (session, _) = Session::start(&project, shell, HashMap::new())?;
            let until = Instant::now() + Duration::from_secs(10);
            while !session.done() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(40));
            }
            assert_eq!(session.code(), Some(0));
            let flag = if tool == Tool::Codex {
                "--profile"
            } else {
                "--settings"
            };
            assert!(session.text().contains(&format!("ARG={flag}")));
        }
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn shells_and_cli_exes_resolve_without_running_real_tools() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        let shadow = project.join("bin");
        let bin = tmp.path().join("bin");
        let cmd = tmp.path().join("cmd");
        for dir in [&shadow, &bin, &cmd] {
            std::fs::create_dir_all(dir)?;
        }
        let path = env::join_paths([&shadow, &cmd, &bin])?;
        let extra = vec![
            "--model".into(),
            "alpha beta".into(),
            "C:\\with space\\".into(),
        ];
        for tool in Tool::CLIS {
            let name = format!("{}.exe", tool.command());
            std::fs::write(shadow.join(&name), [])?;
            let exe = bin.join(name);
            std::fs::write(&exe, [])?;
            let shell = shell_with_path(&project, tool, None, &extra, &path)?;
            assert_eq!(
                shell,
                tty::Shell::new(
                    quoted_program(&exe)?,
                    vec![
                        "\"--model\"".into(),
                        "\"alpha beta\"".into(),
                        "\"C:\\with space\\\\\"".into(),
                    ]
                )
            );
        }
        assert!(
            shell_with_path(
                &project,
                Tool::Codex,
                Some("demo"),
                &["--profile=other".into()],
                &path
            )
            .is_err()
        );
        std::fs::write(shadow.join("pwsh.exe"), [])?;
        std::fs::write(bin.join("pwsh.exe"), [])?;
        std::fs::write(cmd.join("git.exe"), [])?;
        std::fs::write(cmd.join("bash.exe"), [])?;
        std::fs::write(bin.join("bash.exe"), [])?;
        assert_eq!(
            program_path(&project, Tool::GitBash, &path)?,
            bin.join("bash.exe")
        );
        assert_eq!(
            program_path(&project, Tool::Pwsh, &path)?,
            bin.join("pwsh.exe")
        );
        for tool in Tool::SHELLS {
            assert!(shell_with_path(&project, tool, None, &extra, &path).is_err());
            shell_with_path(&project, tool, None, &[], &path)?;
        }
        let mut vars = HashMap::from([("DEMO".into(), "test value".into())]);
        vars.insert("HTTP_PROXY".into(), "http://proxy.invalid:8080".into());
        shell_env(Tool::Wsl, &mut vars);
        for name in ["DEMO", "http_proxy", "HTTP_PROXY"] {
            assert_eq!(vars["WSLENV"].split(':').filter(|e| *e == name).count(), 1);
        }
        assert!(!vars["WSLENV"].contains("test value"));
        if cfg!(windows) {
            vars.insert("HTTP_PROXY".into(), "proxy".into());
            vars.insert("http_proxy".into(), "proxy".into());
            assert_eq!(shell_env(Tool::Wsl, &mut vars), ["HTTP_PROXY"]);
            assert!(!vars.contains_key("http_proxy"));
            for name in ["HTTP_PROXY", "http_proxy"] {
                assert!(vars["WSLENV"].split(':').any(|entry| entry == name));
            }
        }
        shell_env(Tool::GitBash, &mut vars);
        assert_eq!(vars["CHERE_INVOKING"], "1");
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn conpty_project_options_reach_only_the_selected_test_shim() -> Result<()> {
        use super::super::{Language, Session, options};
        use std::time::{Duration, Instant};

        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("项目 工作区");
        let bin = tmp.path().join("CLI 工具");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&bin)?;
        let path = env::join_paths([&project, &bin])?;
        std::fs::write(project.join("gemini.cmd"), "@exit /b 50\r\n")?;
        std::fs::write(
            bin.join("gemini.cmd"),
            concat!(
                "@echo off\r\n",
                "if not \"%~1\"==\"--model\" exit /b 11\r\n",
                "if not \"%~2\"==\"alpha beta\" exit /b 12\r\n",
                "if not \"%~3\"==\"\" exit /b 13\r\n",
                "if not \"%FARDOCK_TEST_MODE%\"==\"from-project\" exit /b 14\r\n",
                "exit /b 0\r\n"
            ),
        )?;
        let args = options::parse_args(r#"--model "alpha beta""#, Language::English).unwrap();
        let vars = options::parse_env(r#"{"FARDOCK_TEST_MODE":"from-project"}"#, Language::English)
            .unwrap();
        let shell = shell_with_path(&project, Tool::Gemini, None, &args, &path)?;
        let (session, _) = Session::start(&project, shell, vars)?;
        let until = Instant::now() + Duration::from_secs(10);
        while !session.done() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(session.code(), Some(0));
        Ok(())
    }
}

#[cfg(test)]
mod custom_tests {
    use super::*;

    #[test]
    fn custom_shell_is_a_program_not_a_command_line() {
        assert!(valid_shell_path(Path::new(r"C:\CLI Apps\中文.EXE")));
        for input in [
            r"tool.exe",
            r"C:tool.exe",
            r"\\server\share\tool.exe",
            r"\\?\C:\tool.exe",
            r"C:\test\..\cmd.exe",
            r"C:\tool.exe:alt.exe",
            r"C:\tool.cmd",
            r#"C:\x.exe" --option "y.exe"#,
            "C:\\bad\n.exe",
            "C:/path/./x.exe",
            "C:/x.exe /k echo test",
        ] {
            assert!(!valid_shell_path(Path::new(input)), "{input:?}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn custom_shell_rechecks_location_and_disappearing_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("shell.exe");
        std::fs::write(&file, [])?;
        check_shell_file(None, &file, Language::English)?;
        assert!(check_shell_file(Some(dir.path()), &file, Language::English).is_err());
        std::fs::remove_file(&file)?;
        assert!(check_shell_file(None, &file, Language::English).is_err());
        Ok(())
    }
}
