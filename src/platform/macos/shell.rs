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
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub(crate) fn valid_settings_path(path: &str) -> bool {
    Path::new(path).is_absolute() && !path.starts_with("//")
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
    real.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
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

pub(crate) fn custom_shell(project: &Path, program: &Path, lang: Language) -> Result<tty::Shell> {
    check_shell_file(Some(project), program, lang)?;
    Ok(tty::Shell::new(
        program.to_str().context("Invalid shell path")?.into(),
        vec![],
    ))
}

// Finder may provide only system directories. Keep the original absolute PATH order
// and pass the same search path to shebang interpreters (e.g. npm's /usr/bin/env node).
fn search_path(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut add = |path: PathBuf| {
        if path.is_absolute()
            && !dirs.contains(&path)
            && path.is_dir()
            && path.canonicalize().is_ok_and(|p| !p.starts_with(root))
        {
            dirs.push(path);
        }
    };
    for path in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        add(path);
    }
    if let Some(home) = dirs::home_dir() {
        for part in [".local/bin", ".npm-global/bin", ".cargo/bin", ".volta/bin"] {
            add(home.join(part));
        }
        let nvm = env::var_os("NVM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".nvm"));
        let default = nvm.join("alias/default");
        if nvm.is_absolute()
            && nvm.canonicalize().is_ok_and(|d| !d.starts_with(root))
            && default
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 128)
            && default.canonicalize().is_ok_and(|p| !p.starts_with(root))
            && let Ok(alias) = std::fs::read_to_string(default)
        {
            let version = alias.trim().trim_start_matches('v');
            if !version.is_empty()
                && version
                    .split('.')
                    .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            {
                add(nvm.join(format!("versions/node/v{version}/bin")));
            }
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

fn resolve(tool: Tool, root: &Path, dirs: &[PathBuf]) -> Result<PathBuf> {
    ensure!(
        Tool::SHELLS.contains(&tool) || Tool::CLIS.contains(&tool),
        "Unsupported macOS program"
    );
    dirs.iter()
        .map(|dir| dir.join(tool.command()))
        .find(|p| executable(p, Some(root)))
        .with_context(|| format!("{} not found in PATH", tool.command()))
}

pub(crate) fn available_shells(project: &Path) -> [bool; Tool::SHELLS.len()] {
    let Ok(root) = project.canonicalize() else {
        return [false; Tool::SHELLS.len()];
    };
    let dirs = search_path(&root);
    Tool::SHELLS.map(|tool| resolve(tool, &root, &dirs).is_ok())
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
            Tool::Zsh | Tool::Bash | Tool::Fish => vec!["-l".into(), "-i".into()],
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

pub(crate) fn project_shell(
    project: &Path,
    tool: Tool,
    target: Option<&str>,
    args: &[String],
    vars: &mut HashMap<String, String>,
    _: bool,
) -> Result<tty::Shell> {
    let root = project.canonicalize()?;
    let dirs = search_path(&root);
    let program = resolve(tool, &root, &dirs)?;
    let path = env::join_paths(dirs)?
        .into_string()
        .map_err(|_| anyhow::anyhow!("Invalid PATH"))?;
    vars.insert("PATH".into(), path);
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
    fn unix_argv_has_no_windows_wrappers() -> Result<()> {
        for key in ["ZDOTDIR", "DYLD_INSERT_LIBRARIES", "SSH_AUTH_SOCK"] {
            let env = format!(r#"{{"{key}":"bad"}}"#);
            assert!(crate::terminal::validate_launch("", &env, Language::English).is_err());
        }
        assert_eq!(arguments(Tool::Zsh, None, &[])?, ["-l", "-i"]);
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
        assert!(resolve(Tool::Codex, &root, &[project]).is_err());
        std::os::unix::fs::symlink("/bin/sh", bin.join("codex"))?;
        assert_eq!(
            resolve(Tool::Codex, &root, std::slice::from_ref(&bin))?,
            bin.join("codex")
        );
        Ok(())
    }
}
