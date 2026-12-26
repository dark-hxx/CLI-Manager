//! Home 保存父目录而非某个工具的配置文件。仅给新建的本机 CLI 进程覆盖专属变量。
use super::{Language, Tool};
use crate::local_fs::{local_drive_metadata, local_path};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

fn fields(tool: Tool) -> Option<(&'static str, &'static str, &'static str)> {
    match tool {
        Tool::Codex => Some(("CODEX_HOME", ".codex", "sessions")),
        Tool::Claude => Some(("CLAUDE_CONFIG_DIR", ".claude", "projects")),
        _ => None,
    }
}

pub(crate) fn valid_parent(home: &Path) -> bool {
    home.file_name().is_some_and(|part| {
        ![".codex", ".claude", ".grok"]
            .iter()
            .any(|name| part.eq_ignore_ascii_case(name))
    }) && (local_path(home) || crate::wsl::unc(home).is_some())
}

pub(crate) fn config_dir(tool: Tool, home: Option<&Path>) -> Option<PathBuf> {
    let (key, folder, _) = fields(tool)?;
    match home {
        Some(path) => Some(path.join(folder)),
        None => std::env::var_os(key)
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(folder)))
            .filter(|dir| dir.is_absolute()),
    }
}

pub(crate) fn history_dir(tool: Tool, home: Option<&Path>) -> Option<PathBuf> {
    Some(config_dir(tool, home)?.join(fields(tool)?.2))
}

pub(crate) fn readable(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    local_drive_metadata(path).is_some_and(|m| m.is_dir()) && std::fs::read_dir(path).is_ok()
}

pub(crate) fn apply_home(
    tool: Tool,
    home: &Path,
    env: &mut HashMap<String, String>,
    lang: Language,
) -> anyhow::Result<()> {
    let (key, _, _) = fields(tool).ok_or_else(|| anyhow::anyhow!("Unsupported CLI Home"))?;
    let dir = config_dir(tool, Some(home)).ok_or_else(|| anyhow::anyhow!("Missing CLI Home"))?;
    anyhow::ensure!(
        valid_parent(home) && readable(&dir),
        lang.t(
            "CLI Home 不可用，请检查目录或恢复自动解析",
            "CLI Home unavailable. Check the folder or restore automatic mode."
        )
    );
    anyhow::ensure!(
        !env.keys().any(|k| k.eq_ignore_ascii_case(key)),
        lang.t(
            "项目环境已覆盖 CLI Home，请先移除冲突项",
            "Project environment already overrides CLI Home"
        )
    );
    env.insert(key.into(), dir.to_string_lossy().into_owned());
    Ok(())
}

/// 换算到项目所在发行版。其他发行版的 Home 在这里不可见，拒绝而不改用默认目录。
pub(crate) fn wsl_home(
    home: Option<&Path>,
    place: &crate::wsl::Place,
    lang: Language,
) -> anyhow::Result<Option<String>> {
    let Some(home) = home else {
        return Ok(None);
    };
    match place.translate(home) {
        Some(dir) if valid_parent(home) => Ok(Some(dir)),
        _ => anyhow::bail!(lang.t(
            "CLI Home 不在项目所在的 WSL 发行版，请改选或恢复自动解析",
            "CLI Home is outside this project's WSL distribution. Choose another or use automatic mode."
        )),
    }
}

pub(crate) fn apply_wsl_home(
    tool: Tool,
    home: &str,
    env: &mut HashMap<String, String>,
    lang: Language,
) -> anyhow::Result<()> {
    let (key, folder, _) = fields(tool).ok_or_else(|| anyhow::anyhow!("Unsupported CLI Home"))?;
    anyhow::ensure!(
        !env.keys().any(|k| k.eq_ignore_ascii_case(key)),
        lang.t(
            "项目环境已覆盖 CLI Home，请先移除冲突项",
            "Project environment already overrides CLI Home"
        )
    );
    env.insert(
        key.into(),
        format!("{}/{folder}", home.trim_end_matches('/')),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    #[test]
    fn claude_home_never_replaces_project_or_codex_environment() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let config = dir.path().join(".claude");
        std::fs::create_dir_all(config.join("projects"))?;
        let mut env = HashMap::from([("claude_config_dir".into(), "project".into())]);
        assert!(apply_home(Tool::Claude, dir.path(), &mut env, Language::English).is_err());
        assert_eq!(env["claude_config_dir"], "project");
        let mut env = HashMap::from([("CODEX_HOME".into(), "independent".into())]);
        apply_home(Tool::Claude, dir.path(), &mut env, Language::English)?;
        assert_eq!(env["CLAUDE_CONFIG_DIR"], config.to_string_lossy());
        assert_eq!(env["CODEX_HOME"], "independent");
        assert_eq!(
            history_dir(Tool::Claude, Some(dir.path())),
            Some(config.join("projects"))
        );
        Ok(())
    }

    #[test]
    fn selected_home_is_scoped_persisted_and_rechecked_at_launch() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("测试 home");
        let config = root.join(".codex");
        let history = config.join("sessions");
        std::fs::create_dir_all(&history)?;
        let mut prefs = Settings::default();
        prefs
            .session_sources
            .set_home(Tool::Codex, Some(root.clone()));
        let stored = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        let sources = &stored.session_sources;
        assert_eq!(sources.home(Tool::Codex), Some(root.as_path()));
        assert!(sources.home(Tool::Claude).is_none() && sources.get(Tool::Codex).is_none());
        assert!(crate::session_history::native_source(
            Tool::Codex,
            &history,
            sources.home(Tool::Codex)
        ));
        assert!(!crate::session_history::native_source(
            Tool::Claude,
            &history,
            Some(&root)
        ));
        let mut env = HashMap::new();
        apply_home(Tool::Codex, &root, &mut env, Language::English)?;
        assert_eq!(env["CODEX_HOME"], config.to_string_lossy());
        assert_eq!(env.len(), 1);
        assert!(apply_home(Tool::Codex, &root, &mut env, Language::English).is_err());
        assert!(!valid_parent(&config) && !valid_parent(&root.join(".Claude")));
        assert!(!valid_parent(Path::new("../outside")));
        assert!(apply_home(Tool::Claude, &root, &mut env, Language::English).is_err());
        assert!(apply_home(Tool::Cmd, &root, &mut env, Language::English).is_err());
        std::fs::remove_dir(&history)?;
        std::fs::remove_dir(&config)?;
        assert!(apply_home(Tool::Codex, &root, &mut HashMap::new(), Language::English).is_err());
        Ok(())
    }
}
