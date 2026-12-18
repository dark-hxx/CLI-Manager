//! The Unix PTY uses execve-style argv. Never pass Windows quoting or a shell command string.
use crate::{
    model::{Language, Tool},
    terminal::validate_target,
};
use alacritty_terminal::tty;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
};

pub(crate) fn valid_settings_path(path: &str) -> bool {
    valid_shell_path(Path::new(path))
}

pub(crate) fn valid_shell_path(program: &Path) -> bool {
    program.is_absolute()
        && program.file_name().is_some()
        && program.to_str().is_some_and(|s| {
            s.len() <= 4096 && !s.starts_with("//") && !s.chars().any(char::is_control)
        })
        && !program
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
}

fn executable(program: &Path, project: Option<&Path>) -> bool {
    if !valid_shell_path(program) {
        return false;
    }
    let Ok(real) = program.canonicalize() else {
        return false;
    };
    if let Some(root) = project
        && (real.starts_with(root)
            || program
                .parent()
                .and_then(|d| d.canonicalize().ok())
                .is_none_or(|d| d.starts_with(root)))
    {
        return false;
    }
    real.is_file() && rustix::fs::access(&real, rustix::fs::Access::EXEC_OK).is_ok()
}

pub(crate) fn check_shell_file(
    project: Option<&Path>,
    program: &Path,
    lang: Language,
) -> Result<()> {
    let root = project.map(Path::canonicalize).transpose()?;
    ensure!(
        executable(program, root.as_deref()),
        lang.t(
            "请选择项目外的本机可执行文件",
            "Choose an executable outside the project"
        )
    );
    Ok(())
}

pub(crate) fn custom_shell(
    project: &Path,
    program: &Path,
    lang: Language,
    vars: &mut HashMap<String, String>,
) -> Result<tty::Shell> {
    check_shell_file(Some(project), program, lang)?;
    configure_path(search_path(Some(&project.canonicalize()?)), vars)?;
    vars.insert(
        "SHELL".into(),
        program.to_str().context("Invalid shell path")?.into(),
    );
    Ok(tty::Shell::new(
        program.to_str().context("Invalid shell path")?.into(),
        vec![],
    ))
}

// Finder may provide only system directories. Keep the original absolute PATH order
// and pass the same search path to shebang interpreters (e.g. npm's /usr/bin/env node).
fn search_path(root: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut add = |path: PathBuf| {
        if path.is_absolute()
            && path
                .to_str()
                .is_some_and(|s| !s.contains(':') && !s.chars().any(char::is_control))
            && !dirs.contains(&path)
            && path.is_dir()
            && path
                .canonicalize()
                .is_ok_and(|p| root.is_none_or(|r| !p.starts_with(r)))
        {
            dirs.push(path);
        }
    };
    for path in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        add(path);
    }
    if let Some(home) = dirs::home_dir() {
        for var in ["NVM_BIN", "PNPM_HOME"] {
            if let Some(dir) = env::var_os(var) {
                add(dir.into());
            }
        }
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
            add(home.join(part));
        }
        let nvm = env::var_os("NVM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".nvm"));
        if let Some(bin) = nvm_bin(&nvm, root) {
            add(bin);
        }
    }
    for dir in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        add(dir.into());
    }
    dirs
}

// Read NVM's own aliases, not .nvmrc or shell profiles from the project.
// A major/minor selects the latest matching installed patch, never another major.
fn nvm_bin(nvm: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let outside = |path: &Path| {
        path.is_absolute()
            && path
                .canonicalize()
                .is_ok_and(|p| root.is_none_or(|r| !p.starts_with(r)))
    };
    let alias = |name: &str| {
        let path = nvm.join("alias").join(name);
        if !outside(&path) {
            return None;
        }
        let dir = super::cli_config::Directory::open(path.parent()?).ok()?;
        let bytes = dir.read(path.file_name()?, 128).ok()??;
        Some(String::from_utf8(bytes).ok()?.trim().to_owned())
    };
    let mut default = alias("default")?;
    if let Some(lts) = default.strip_prefix("lts/") {
        if lts != "*" && (lts.is_empty() || !lts.bytes().all(|c| c.is_ascii_alphanumeric())) {
            return None;
        }
        default = alias(&default)?;
    }
    let numbers = |s: &str| {
        let s = s.strip_prefix('v').unwrap_or(s);
        s.split('.')
            .map(|part| part.parse::<u32>().ok())
            .collect::<Option<Vec<_>>>()
    };
    let prefix = match default.as_str() {
        "node" | "stable" => Vec::new(),
        s => numbers(s)?,
    };
    let versions = nvm.join("versions/node");
    if prefix.len() > 3 || !outside(&versions) {
        return None;
    }
    std::fs::read_dir(versions)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let version = numbers(entry.file_name().to_str()?)?;
            let bin = entry.path().join("bin");
            (version.len() == 3
                && version.starts_with(&prefix)
                && executable(&bin.join("node"), root))
            .then_some((version, bin))
        })
        .max()
        .map(|(_, bin)| bin)
}

fn resolve(tool: Tool, root: Option<&Path>, dirs: &[PathBuf]) -> Result<PathBuf> {
    ensure!(
        Tool::SHELLS.contains(&tool) || Tool::CLIS.contains(&tool),
        "Unsupported macOS program"
    );
    dirs.iter()
        .map(|dir| dir.join(tool.command()))
        .find(|p| executable(p, root))
        .with_context(|| format!("{} not found in PATH", tool.command()))
}

pub(crate) fn available_shells(project: Option<&Path>) -> Option<[bool; Tool::SHELLS.len()]> {
    let root = project.map(Path::canonicalize).transpose().ok()?;
    let dirs = search_path(root.as_deref());
    Some(Tool::SHELLS.map(|tool| resolve(tool, root.as_deref(), &dirs).is_ok()))
}

pub(crate) fn argument_words(raw: &str, lang: Language) -> Result<Vec<String>, String> {
    shlex::split(raw).ok_or_else(|| {
        lang.t(
            "启动参数的引号或转义未闭合",
            "Unclosed quote or escape in arguments",
        )
        .to_owned()
    })
}

fn arguments(tool: Tool, target: Option<&str>, extra: &[String]) -> Result<Vec<String>> {
    if tool.is_shell() {
        ensure!(
            target.is_none() && extra.is_empty(),
            "Unexpected shell arguments"
        );
        return Ok(match tool {
            Tool::Pwsh => vec!["-NoLogo".into()],
            Tool::Sh => vec!["-i".into()],
            Tool::Zsh => vec!["-l".into()],
            Tool::Bash => vec!["--login".into(), "-i".into()],
            Tool::Fish => vec!["-l".into(), "-i".into()],
            _ => anyhow::bail!("Unsupported shell"),
        });
    }
    let mut args = Vec::new();
    if let Some(value) = target {
        validate_target(tool, value)?;
        let flag = if tool == Tool::Codex {
            "--profile"
        } else {
            ensure!(
                Path::new(value).is_file(),
                "Claude Code settings file not found"
            );
            "--settings"
        };
        ensure!(
            !extra.iter().any(|s| s.split('=').next() == Some(flag)
                || (tool == Tool::Codex && s.starts_with("-p"))),
            "Launch arguments conflict with the selected provider"
        );
        args.extend([flag.to_owned(), value.to_owned()]);
    }
    args.extend_from_slice(extra);
    Ok(args)
}

pub(crate) fn resolve_program(
    project: &Path,
    tool: Tool,
    vars: &mut HashMap<String, String>,
) -> Result<PathBuf> {
    let root = project.canonicalize()?;
    let dirs = search_path(Some(&root));
    let program = resolve(tool, Some(&root), &dirs)?;
    configure_path(dirs, vars)?;
    Ok(program)
}

fn configure_path(dirs: Vec<PathBuf>, vars: &mut HashMap<String, String>) -> Result<()> {
    let path = env::join_paths(dirs)?
        .into_string()
        .map_err(|_| anyhow::anyhow!("Invalid PATH"))?;
    vars.insert("PATH".into(), path);
    if ["LANG", "LC_CTYPE", "LC_ALL"]
        .iter()
        .all(|k| !vars.contains_key(*k) && env::var_os(k).is_none_or(|v| v.is_empty()))
    {
        vars.insert("LANG".into(), "en_US.UTF-8".into());
    }
    Ok(())
}

pub(crate) fn project_shell(
    program: &Path,
    tool: Tool,
    target: Option<&str>,
    args: &[String],
    vars: &mut HashMap<String, String>,
    _: bool,
) -> Result<tty::Shell> {
    let name = program.to_str().context("Invalid program path")?.to_owned();
    if tool.is_shell() {
        vars.insert("SHELL".into(), name.clone());
    }
    Ok(tty::Shell::new(name, arguments(tool, target, args)?))
}

pub(crate) fn ssh(args: Vec<String>) -> Result<tty::Shell> {
    ensure!(
        executable(Path::new("/usr/bin/ssh"), None),
        "System OpenSSH not found"
    );
    Ok(tty::Shell::new("/usr/bin/ssh".into(), args))
}

pub(crate) fn remote_command(command: String) -> String {
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_scan_and_nvm_respect_project_and_version_boundaries() -> Result<()> {
        assert!(available_shells(None).unwrap()[0]); // /bin/zsh without a selected project
        let dir = tempfile::tempdir()?;
        let nvm = dir.path();
        for version in ["v20.9.0", "v20.11.0", "v22.3.0"] {
            let bin = nvm.join("versions/node").join(version).join("bin");
            std::fs::create_dir_all(&bin)?;
            std::os::unix::fs::symlink("/bin/sh", bin.join("node"))?;
        }
        std::fs::create_dir_all(nvm.join("alias/lts"))?;
        let default = nvm.join("alias/default");
        std::fs::write(nvm.join("alias/lts/*"), "v20.9.0\n")?;
        for (value, version) in [
            ("20", "v20.11.0"),
            ("lts/*", "v20.9.0"),
            ("node", "v22.3.0"),
        ] {
            std::fs::write(&default, value)?;
            assert_eq!(
                nvm_bin(nvm, None),
                Some(nvm.join("versions/node").join(version).join("bin"))
            );
            assert!(nvm_bin(nvm, Some(&nvm.canonicalize()?)).is_none());
        }
        for value in ["lts/../../other", "21", "20;echo"] {
            std::fs::write(&default, value)?;
            assert!(nvm_bin(nvm, None).is_none());
        }
        Ok(())
    }

    #[test]
    fn custom_interpreter_round_trips_and_is_rechecked() -> Result<()> {
        use crate::model::Settings;
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let project = dir.join("项目");
        std::fs::create_dir(&project)?;
        let path = dir.join("local shell");
        std::os::unix::fs::symlink("/bin/sh", &path)?;
        let mut settings = Settings::default();
        let id = settings.select(project.clone());
        let tool = settings
            .add_custom_shell("Local".into(), path.clone())
            .unwrap();
        settings.project_mut(id).unwrap().shell = Some(tool);
        let reloaded = Settings::from_bytes(&serde_json::to_vec(&settings)?)?;
        let exe = &reloaded.custom_shell(tool).unwrap().path;
        let mut vars = HashMap::new();
        custom_shell(&project, exe, Language::English, &mut vars)?;
        assert_eq!(vars["SHELL"], path.to_str().unwrap());
        assert!(env::split_paths(&vars["PATH"]).any(|p| p == Path::new("/bin")));
        std::fs::remove_file(&path)?;
        assert!(custom_shell(&project, exe, Language::English, &mut vars).is_err());
        Ok(())
    }

    #[test]
    fn unix_argv_has_no_windows_wrappers() -> Result<()> {
        for key in ["ZDOTDIR", "DYLD_INSERT_LIBRARIES", "SSH_AUTH_SOCK"] {
            let env = format!(r#"{{"{key}":"bad"}}"#);
            assert!(crate::terminal::validate_launch("", &env, Language::English).is_err());
        }
        assert_eq!(arguments(Tool::Zsh, None, &[])?, ["-l"]);
        assert_eq!(arguments(Tool::Bash, None, &[])?, ["--login", "-i"]);
        assert_eq!(
            arguments(Tool::Codex, Some("work"), &["a b".into()])?,
            ["--profile", "work", "a b"]
        );
        assert!(arguments(Tool::Codex, Some("work"), &["--profile=other".into()]).is_err());
        assert!(arguments(Tool::Cmd, None, &[]).is_err());
        assert_eq!(remote_command("echo test".into()), "echo test");
        assert!(ssh(vec!["example.invalid".into()]).is_ok());
        Ok(())
    }

    #[test]
    fn rejects_project_programs_and_resolves_executable_symlinks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("项目");
        let bin = dir.path().join("tools bin");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&bin)?;
        let root = project.canonicalize()?;
        let file = project.join("codex");
        std::os::unix::fs::symlink("/bin/sh", &file)?;
        assert!(resolve(Tool::Codex, Some(&root), &[project]).is_err());
        std::os::unix::fs::symlink("/bin/sh", bin.join("codex"))?;
        assert_eq!(
            resolve(Tool::Codex, Some(&root), std::slice::from_ref(&bin))?,
            bin.join("codex")
        );
        Ok(())
    }
}
