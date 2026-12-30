use super::Tool;
use anyhow::{Result, bail, ensure};
use std::path::Path;
#[cfg(all(test, windows))]
use {
    super::{Language, tty},
    crate::platform::shell::{
        check_shell_file, cli_shell, program_path, quoted_program, shell_env, shell_with_path,
        valid_shell_path,
    },
    std::{collections::HashMap, env},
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
            crate::platform::shell::valid_settings_path(target)
                && Path::new(target)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
            "Invalid Claude Code settings path"
        ),
        _ => bail!("This tool does not accept a provider"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn saved_proxy_reaches_new_terminals_and_status_only_reaches_codex() -> Result<()> {
        use super::super::{Runtime, Session};
        use super::keep_open_tests::finish;
        use crate::model::Settings;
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
            wsl: false,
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
        runtime.configure(Tool::Cmd, &mut args, &mut env, None)?;
        assert_eq!(env["HTTP_PROXY"], "http://127.0.0.1:7788");
        assert!(args.is_empty());
        env.clear();
        let config_dir = tmp.path().join(".codex");
        std::fs::create_dir(&config_dir)?;
        let runtime = Runtime {
            wsl: false,
            home: Some(tmp.path().to_owned()),
            ..runtime
        };
        runtime.configure(Tool::Codex, &mut args, &mut env, None)?;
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
                "if not \"%~3\"==\"--no-alt-screen\" exit /b 15\r\n",
                "exit /b 0\r\n"
            ),
        )?;
        let program = cli_shell(
            &dir,
            &bin,
            Tool::Codex,
            None,
            &args,
            &env::var_os("PATH").unwrap_or_default(),
        )?;
        let (session, _) =
            Session::start_with_snapshot(&dir, program, env, None, runtime.history, false)?;
        assert!(!session.done());
        finish(&session);
        assert!(
            runtime
                .configure(Tool::Codex, &mut args, &mut HashMap::new(), None)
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
        let command = |args: Vec<String>| {
            let command = std::iter::once(program.clone())
                .chain(args)
                .collect::<Vec<_>>()
                .join(" ");
            super::keep_open_tests::expected_shell(&project, &path, &command)
        };
        assert_eq!(
            shell_with_path(&project, Tool::Codex, Some("team-2"), &[], &path)?,
            command(vec!["--profile".into(), "\"team-2\"".into()])
        );
        assert_eq!(
            shell_with_path(&project, Tool::Codex, None, &[], &path)?,
            command(vec![])
        );
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn conpty_forwards_each_target_as_one_argument_to_local_test_shims() -> Result<()> {
        use super::super::Session;
        use super::keep_open_tests::{finish, wait_for};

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
                    "@echo off\r\n{check}\r\nif not \"%~3\"==\"\" exit /b 13\r\necho ARG=%~1\r\necho CLI-EXIT\r\nexit /b 0\r\n"
                ),
            )?;
            let shell = shell_with_path(&project, tool, Some(value), &[], &path)?;
            let (session, _) = Session::start(&project, shell, HashMap::new())?;
            wait_for(&session, "ARG=");
            wait_for(&session, "CLI-EXIT");
            assert!(!session.done());
            let flag = if tool == Tool::Codex {
                "--profile"
            } else {
                "--settings"
            };
            assert!(session.text().contains(&format!("ARG={flag}")));
            finish(&session);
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
            if matches!(tool, Tool::Claude | Tool::Codex) {
                let args = [
                    quoted_program(&exe)?,
                    "\"--model\"".into(),
                    "\"alpha beta\"".into(),
                    "\"C:\\with space\\\\\"".into(),
                ];
                let command = args.join(" ");
                assert_eq!(
                    shell,
                    super::keep_open_tests::expected_shell(&project, &path, &command)
                );
            } else {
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
                "if not \"%CLI_MANAGER_TEST_MODE%\"==\"from-project\" exit /b 14\r\n",
                "exit /b 0\r\n"
            ),
        )?;
        let args = options::parse_args(r#"--model "alpha beta""#, Language::English).unwrap();
        let vars = options::parse_env(r#"{"CLI_MANAGER_TEST_MODE":"from-project"}"#, Language::English)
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

#[cfg(all(test, windows))]
mod keep_open_tests {
    use super::super::Session;
    use super::*;
    use std::time::{Duration, Instant};

    pub(super) fn expected_shell(
        project: &Path,
        path: &std::ffi::OsStr,
        command: &str,
    ) -> tty::Shell {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let host = program_path(project, Tool::Pwsh, path)
            .map(|bin| quoted_program(&bin).unwrap())
            .unwrap_or_else(|_| {
                super::super::system_program("WindowsPowerShell\\v1.0\\powershell.exe")
            });
        let cwd = project.to_str().unwrap().replace('\'', "''");
        let cmd = super::super::system_program("cmd.exe");
        let cmd = cmd.trim_matches('"').replace('\'', "''");
        let script = format!(
            "Set-Location -LiteralPath '{cwd}'; & '{cmd}' --% /D /V:OFF /S /C \"{command}\""
        );
        tty::Shell::new(
            host,
            vec![
                "-NoLogo".into(),
                "-NoExit".into(),
                "-EncodedCommand".into(),
                STANDARD.encode(
                    script
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>(),
                ),
            ],
        )
    }

    pub(super) fn wait_for(session: &Session, marker: &str) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !session.text().contains(marker) {
            assert!(
                !session.done() && Instant::now() < deadline,
                "{}",
                session.text()
            );
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    pub(super) fn finish(session: &Session) {
        assert!(session.input(b"exit 7\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(session.done(), "{}", session.text());
        assert_eq!(session.code(), Some(7));
    }

    #[test]
    fn cmd_cli_exit_keeps_the_same_pty_writable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("项目 工作区");
        let bin = tmp.path().join("CLI 工具");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&bin)?;
        for tool in [Tool::Claude, Tool::Codex] {
            let script = bin.join(format!("{}.cmd", tool.command()));
            std::fs::write(
                &script,
                format!(
                    "@echo CLI-STARTED-{}>>launch-count.txt\r\n@echo CLI-DONE\r\n@exit /b 9\r\n",
                    tool.command()
                ),
            )?;
            let shell = cli_shell(
                &project,
                &script,
                tool,
                None,
                &[],
                &env::var_os("PATH").unwrap_or_default(),
            )?;
            let (session, _) = Session::start(&project, shell, HashMap::new())?;
            wait_for(&session, "CLI-DONE");
            assert!(session.input(b"[IO.File]::WriteAllText((Join-Path $PWD 'after.txt'), ('shell-ok:' + $LASTEXITCODE + ':' + $PSVersionTable.PSVersion.Major))\r".to_vec()));
            let deadline = Instant::now() + Duration::from_secs(10);
            while std::fs::read_to_string(project.join("after.txt"))
                .ok()
                .is_none_or(|text| !text.starts_with("shell-ok:9:"))
            {
                assert!(
                    !session.done() && Instant::now() < deadline,
                    "{}",
                    session.text()
                );
                std::thread::sleep(Duration::from_millis(40));
            }
            let version = if program_path(
                &project,
                Tool::Pwsh,
                &env::var_os("PATH").unwrap_or_default(),
            )
            .is_ok()
            {
                7
            } else {
                5
            };
            assert_eq!(
                std::fs::read_to_string(project.join("after.txt"))?.trim(),
                format!("shell-ok:9:{version}")
            );
            assert_eq!(
                std::fs::read_to_string(project.join("launch-count.txt"))?
                    .lines()
                    .count(),
                1
            );
            assert!(session.input(b"echo SHELL-READY\r".to_vec()));
            wait_for(&session, "SHELL-READY");
            finish(&session);
            std::fs::remove_file(project.join("after.txt"))?;
            std::fs::remove_file(project.join("launch-count.txt"))?;
        }
        Ok(())
    }

    #[test]
    fn native_cli_ctrl_c_returns_to_shell_without_restarting() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let bin = std::path::PathBuf::from(
            crate::platform::shell::system_program("WindowsPowerShell\\v1.0\\powershell.exe")
                .trim_matches('"'),
        );
        for tool in [Tool::Claude, Tool::Codex] {
            let args = [
                "-NoLogo", "-NoProfile", "-Command",
                "[Console]::TreatControlCAsInput=$true; [Console]::WriteLine('CLI-READY'); do { $key=[Console]::ReadKey($true) } until ($key.KeyChar -eq [char]3); [Console]::WriteLine('CLI-STOPPED'); exit 9",
            ].map(String::from);
            let shell = cli_shell(
                tmp.path(),
                &bin,
                tool,
                None,
                &args,
                &env::var_os("PATH").unwrap_or_default(),
            )?;
            let (session, _) = Session::start(tmp.path(), shell, HashMap::new())?;
            wait_for(&session, "CLI-READY");
            assert!(session.input(vec![3]));
            wait_for(&session, "CLI-STOPPED");
            assert!(session.input(b"echo SHELL-CONTINUES\r".to_vec()));
            wait_for(&session, "SHELL-CONTINUES");
            assert!(!session.done());
            assert_eq!(session.text().matches("CLI-READY").count(), 1);
            finish(&session);
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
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
