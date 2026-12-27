use crate::{
    model::{Language, Tool},
    terminal::{safe_argument, validate_target},
    wsl::{Place, quote},
};
use alacritty_terminal::tty;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

// 程序名仅来自固定选项。项目路径只传工作目录字段，不把用户路径拼入命令行。
pub(crate) fn system_program(name: &str) -> String {
    let system = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .filter(|root| root.is_absolute())
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("System32");
    format!("\"{}\"", system.join(name).display())
}

// 和启动时使用同一套 System32 / PATH 规则。只探测程序，不启动进程或 WSL 发行版。
pub(crate) fn available_shells(project: Option<&Path>) -> Option<[bool; Tool::SHELLS.len()]> {
    let project = project
        .map(Path::to_owned)
        .or_else(|| env::current_dir().ok())?;
    Some(Tool::SHELLS.map(|tool| {
        let system = match tool {
            Tool::PowerShell => "WindowsPowerShell\\v1.0\\powershell.exe",
            Tool::Cmd => "cmd.exe",
            Tool::Wsl => "wsl.exe",
            _ => return shell(&project, tool, None, &[]).is_ok(),
        };
        Path::new(system_program(system).trim_matches('"')).is_file()
    }))
}

pub(crate) fn project_shell(
    path: &Path,
    tool: Tool,
    target: Option<&str>,
    args: &[String],
    env: &mut HashMap<String, String>,
    cmd_init: bool,
) -> Result<tty::Shell> {
    let aliases = shell_env(tool, env);
    let program = if tool == Tool::GitBash && !aliases.is_empty() {
        ensure!(
            args.is_empty() && target.is_none(),
            "Unexpected shell arguments"
        );
        git_bash_with_proxy(path, &aliases)?
    } else if tool == Tool::Cmd && cmd_init {
        ensure!(
            args.is_empty() && target.is_none(),
            "Unexpected CMD arguments"
        );
        tty::Shell::new(system_program("cmd.exe"), vec!["/Q".into()])
    } else {
        shell(path, tool, target, args)?
    };
    Ok(program)
}

pub(crate) fn shell_env(tool: Tool, vars: &mut HashMap<String, String>) -> Vec<&'static str> {
    if tool == Tool::GitBash {
        // Git for Windows 的登录脚本默认会跳回 HOME。
        vars.insert("CHERE_INVOKING".into(), "1".into());
    } else if tool == Tool::Wsl && !vars.is_empty() {
        // ConPTY 的 Windows 环境块不允许大小写重复。由 WSLENV 将同一代理值传给 Linux 的两种名称。
        // 启动流程可能已写入 Hook 通道和方向标记，继续合并而不是丢弃。
        let previous = vars
            .remove("WSLENV")
            .unwrap_or_else(|| env::var("WSLENV").unwrap_or_default());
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

fn wsl_location(place: &Place) -> Vec<String> {
    let mut args = Vec::new();
    // 盘符项目沿用 CreateProcess 工作目录，由 wsl.exe 按发行版的挂载配置换算。
    if let Some(distro) = &place.distro {
        for part in ["--distribution", distro, "--cd", &place.dir] {
            args.push(quote(part));
        }
    }
    args
}

pub(crate) fn wsl_shell(place: &Place, vars: &mut HashMap<String, String>) -> tty::Shell {
    shell_env(Tool::Wsl, vars);
    tty::Shell::new(system_program("wsl.exe"), wsl_location(place))
}

/// 在项目所在的发行版内启动 CLI。`target` 已换算为发行版可见的路径或名称。
pub(crate) fn wsl_cli(
    place: &Place,
    tool: Tool,
    target: Option<&str>,
    extra: &[String],
    vars: &mut HashMap<String, String>,
) -> Result<tty::Shell> {
    ensure!(Tool::CLIS.contains(&tool), "Unsupported WSL program");
    let mut args = Vec::new();
    if let Some(value) = target {
        let flag = provider_flag(tool, extra)?;
        args.extend([flag.to_owned(), value.to_owned()]);
    }
    args.extend(extra.iter().cloned());
    let mut names: Vec<_> = vars.keys().filter(|k| *k != "WSLENV").cloned().collect();
    for key in crate::connections::PROXY_KEYS {
        if names.iter().any(|name| name == key) {
            names.push(key.to_ascii_lowercase());
        }
    }
    shell_env(Tool::Wsl, vars);
    let forwarded = vars.entry("WSLENV".into()).or_default();
    if !forwarded
        .split(':')
        .any(|v| v.split('/').next() == Some("COLORTERM"))
    {
        if !forwarded.is_empty() {
            forwarded.push(':');
        }
        forwarded.push_str("COLORTERM");
    }
    let mut command = wsl_location(place);
    command.push("--exec".into());
    command.extend(
        crate::wsl::login_command(&names, tool.command(), &args)
            .iter()
            .map(|arg| quote(arg)),
    );
    ensure!(
        command
            .iter()
            .map(|s| s.encode_utf16().count() + 1)
            .sum::<usize>()
            < 30000,
        "CLI command too long"
    );
    Ok(tty::Shell::new(system_program("wsl.exe"), command))
}

fn git_bash_with_proxy(project: &Path, aliases: &[&str]) -> Result<tty::Shell> {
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

fn shell(project: &Path, tool: Tool, target: Option<&str>, args: &[String]) -> Result<tty::Shell> {
    let path = env::var_os("PATH").unwrap_or_default();
    shell_with_path(project, tool, target, args, &path)
}

pub(crate) fn shell_with_path(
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
        return cli_shell(project, &program, tool, target, args, path);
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

pub(crate) fn program_path(project: &Path, tool: Tool, path: &OsStr) -> Result<PathBuf> {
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
            && crate::local_fs::local_drive_metadata(program).is_some_and(|m| m.is_file()),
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

pub(crate) fn custom_shell(
    project: &Path,
    program: &Path,
    lang: Language,
    _: &mut HashMap<String, String>,
) -> Result<tty::Shell> {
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

pub(crate) fn quoted_program(path: &Path) -> Result<String> {
    let file = path.to_str().context("Invalid program path")?;
    ensure!(safe_argument(file), "Unsupported program path");
    Ok(format!("\"{file}\""))
}

fn quote_arg(value: &str) -> String {
    // ConPTY 按原样拼接。结束引号前的反斜线在 Windows argv 解析时会折半。
    let suffix = &value[value.trim_end_matches('\\').len()..];
    format!("\"{value}{suffix}\"")
}

fn provider_flag(tool: Tool, extra: &[String]) -> Result<&'static str> {
    let flag = match tool {
        Tool::Codex => "--profile",
        Tool::Claude => "--settings",
        _ => bail!("This tool does not accept a provider"),
    };
    ensure!(
        !extra.iter().any(|arg| arg.split('=').next() == Some(flag)
            || tool == Tool::Codex && arg.starts_with("-p")),
        "Launch arguments conflict with the selected provider"
    );
    Ok(flag)
}

pub(crate) fn cli_shell(
    project: &Path,
    bin: &Path,
    tool: Tool,
    target: Option<&str>,
    extra: &[String],
    path: &OsStr,
) -> Result<tty::Shell> {
    let program = quoted_program(bin)?;
    let mut args = Vec::new();
    if let Some(value) = target {
        ensure!(
            tool != Tool::Claude || Path::new(value).is_file(),
            "Claude Code settings file not found"
        );
        let flag = provider_flag(tool, extra)?;
        args.extend([flag.to_owned(), quote_arg(value)]);
    }
    args.extend(extra.iter().map(|arg| quote_arg(arg)));
    let keep_open = matches!(tool, Tool::Claude | Tool::Codex);
    if !keep_open && bin.extension() != Some(OsStr::new("cmd")) {
        return Ok(tty::Shell::new(program, args));
    }
    let command = std::iter::once(if bin.extension() == Some(OsStr::new("cmd")) {
        format!("call {program}")
    } else {
        program
    })
    .chain(args)
    .collect::<Vec<_>>()
    .join(" ");
    ensure!(
        command.encode_utf16().count() < 8100,
        "CLI command too long"
    );
    if keep_open {
        let host = program_path(project, Tool::Pwsh, path)
            .map(|bin| quoted_program(&bin))
            .unwrap_or_else(|_| Ok(system_program("WindowsPowerShell\\v1.0\\powershell.exe")))?;
        // 正常加载 Profile（含 Starship），CLI 结束后留在同一 PowerShell。
        // 内层 CMD /C 保留原有 exe/npm shim 的 argv 规则；--% 禁止 PowerShell 二次解释。
        let cwd = project
            .to_str()
            .context("Invalid project path")?
            .replace('\'', "''");
        let cmd = system_program("cmd.exe")
            .trim_matches('"')
            .replace('\'', "''");
        let script = format!(
            "Set-Location -LiteralPath '{cwd}'; & '{cmd}' --% /D /V:OFF /S /C \"{command}\""
        );
        let encoded = STANDARD.encode(
            script
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        ensure!(encoded.len() < 30000, "CLI command too long");
        return Ok(tty::Shell::new(
            host,
            vec![
                "-NoLogo".into(),
                "-NoExit".into(),
                "-EncodedCommand".into(),
                encoded,
            ],
        ));
    }
    // 其他 .cmd CLI 继续沿用 /C，避免改变原有生命周期。
    let mut options = vec!["/D".into(), "/V:OFF".into(), "/S".into(), "/C".into()];
    options.push(format!("\"{command}\""));
    Ok(tty::Shell::new(system_program("cmd.exe"), options))
}

pub(crate) fn argument_words(raw: &str, lang: Language) -> Result<Vec<String>, String> {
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
        return Err(lang
            .t("启动参数的引号未闭合", "Unclosed quote in arguments")
            .into());
    }
    if started {
        args.push(word);
    }
    if args.iter().any(|arg| !safe_argument(arg)) {
        return Err(lang
            .t(
                "启动参数不能包含命令控制符",
                "Arguments cannot contain shell metacharacters",
            )
            .into());
    }
    Ok(args)
}

pub(crate) fn valid_settings_path(target: &str) -> bool {
    let bytes = target.as_bytes();
    safe_argument(target)
        && bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
        && !target[2..].contains([':', '?', '*'])
}
