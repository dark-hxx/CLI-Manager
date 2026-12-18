use super::{Deserialize, Path, PathBuf, Result, Serialize, Settings, Tool, ensure};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomShell {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
}

fn path_key(path: &Path) -> String {
    if cfg!(target_os = "macos") {
        return path.to_string_lossy().into_owned();
    }
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

impl Settings {
    pub fn custom_shell(&self, tool: Tool) -> Option<&CustomShell> {
        let Tool::CustomShell(id) = tool else {
            return None;
        };
        self.custom_shells.iter().find(|item| item.id == id)
    }

    pub fn tool_label(&self, tool: Tool) -> &str {
        self.custom_shell(tool)
            .map_or(tool.label(), |s| s.name.as_str())
    }

    pub fn all_shells(&self) -> impl Iterator<Item = Tool> + '_ {
        Tool::SHELLS
            .into_iter()
            .chain(self.custom_shells.iter().map(|s| Tool::CustomShell(s.id)))
    }

    pub(super) fn has_shell(&self, tool: Tool) -> bool {
        self.all_shells().any(|s| s == tool)
    }

    pub fn shell_enabled(&self, tool: Tool) -> bool {
        self.has_shell(tool) && !self.disabled_shells.contains(&tool)
    }

    pub fn enabled_shells(&self) -> impl Iterator<Item = Tool> + '_ {
        self.all_shells()
            .filter(|tool| !self.disabled_shells.contains(tool))
    }

    pub fn shell_bound(&self, tool: Tool) -> bool {
        self.shell == tool || self.projects.iter().any(|p| p.shell_or(self.shell) == tool)
    }

    pub fn set_shell_enabled(&mut self, tool: Tool, enabled: bool) -> bool {
        if !self.has_shell(tool)
            || enabled == self.shell_enabled(tool)
            || (!enabled && self.shell_bound(tool))
        {
            return false;
        }
        if enabled {
            self.disabled_shells.retain(|t| *t != tool);
        } else {
            self.disabled_shells.push(tool);
        }
        true
    }

    pub fn remove_shell(&mut self, tool: Tool) -> bool {
        if self.custom_shell(tool).is_none() || self.shell_bound(tool) {
            return false;
        }
        self.custom_shells
            .retain(|s| Tool::CustomShell(s.id) != tool);
        self.disabled_shells.retain(|t| *t != tool);
        self.history.retain(|h| h.tool != tool);
        true
    }

    // 这里只检查格式和身份。磁盘不可用不应导致整个工作区无法打开。
    pub fn check_shell(&self, name: &str, path: &Path) -> Result<(), &'static str> {
        self.check_shell_at(name, path, self.custom_shells.len())
    }

    fn check_shell_at(&self, name: &str, path: &Path, index: usize) -> Result<(), &'static str> {
        let lang = self.lang;
        if index >= 12 {
            return Err(lang.t("最多添加 12 个自定义 Shell", "Up to 12 custom shells"));
        }
        if name.trim() != name
            || name.is_empty()
            || name.chars().count() > 48
            || name.chars().any(char::is_control)
        {
            return Err(lang.t(
                "请输入 1–48 个字符的 Shell 名称",
                "Enter a shell name (1–48 characters)",
            ));
        }
        if !crate::terminal::valid_shell_path(path) {
            return Err(lang.t(
                "请选择本机可执行文件，不带参数或引号",
                "Choose a local executable without arguments or quotes",
            ));
        }
        let key = path_key(path);
        let label = name.to_lowercase();
        // Agent 名单会扩展；旧版已绑定同名自定义 Shell 的工作区仍按稳定 ID 打开。
        let adding = index == self.custom_shells.len();
        if Tool::SHELLS
            .into_iter()
            .chain(Tool::CLIS.into_iter().filter(|_| adding))
            .chain([Tool::Ssh])
            .any(|t| {
                t.label().to_lowercase() == label
                    || t.agent_label().to_lowercase() == label
                    || t.command() == label
            })
            || self.custom_shells[..index]
                .iter()
                .any(|s| s.name.to_lowercase() == label || path_key(&s.path) == key)
        {
            return Err(lang.t(
                "名称或自定义程序路径已存在",
                "Name or custom executable already exists",
            ));
        }
        Ok(())
    }

    pub fn add_custom_shell(&mut self, name: String, path: PathBuf) -> Result<Tool, &'static str> {
        self.check_shell(&name, &path)?;
        let id = self.allocate();
        self.custom_shells.push(CustomShell { id, name, path });
        Ok(Tool::CustomShell(id))
    }

    pub(super) fn validate_shells(&self, ids: &mut HashSet<u64>) -> Result<()> {
        for (index, shell) in self.custom_shells.iter().enumerate() {
            ensure!(shell.id > 0 && ids.insert(shell.id), "invalid shell id");
            self.check_shell_at(&shell.name, &shell.path, index)
                .map_err(anyhow::Error::msg)?;
        }
        for (i, &tool) in self.disabled_shells.iter().enumerate() {
            ensure!(
                self.has_shell(tool) && !self.disabled_shells[..i].contains(&tool),
                "invalid disabled shell"
            );
        }
        ensure!(self.shell_enabled(self.shell), "invalid default shell");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn shell_bindings_use_local_platform_and_reject_foreign_interpreters() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut prefs = Settings::default();
        let id = prefs.select(dir.path().join("sample"));
        let (default, other, foreign) = if cfg!(target_os = "macos") {
            (Tool::Zsh, Tool::Bash, Tool::Cmd)
        } else {
            (Tool::PowerShell, Tool::Cmd, Tool::Zsh)
        };
        assert_eq!(prefs.shell, default);
        assert!(prefs.set_shell_enabled(other, false));
        assert!(!prefs.shell_enabled(other));
        assert!(prefs.set_shell_enabled(other, true));
        prefs.project_mut(id).unwrap().tool = Some(other);
        let saved = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        assert_eq!(saved.project(id).unwrap().shell_or(saved.shell), other);
        prefs.project_mut(id).unwrap().tool = Some(foreign);
        assert!(Settings::from_bytes(&serde_json::to_vec(&prefs)?).is_err());
        Ok(())
    }

    #[test]
    fn v7_upgrade_preserves_original_and_custom_bindings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let v7 = br#"{"version":7,"shell":"Cmd"}"#;
        fs::write(&file, v7)?;
        let mut prefs = Settings::load(&file)?;
        let tool = prefs
            .add_custom_shell("Local".into(), r"C:\Bin\local.exe".into())
            .unwrap();
        prefs.shell = tool;
        assert!(!prefs.set_shell_enabled(tool, false));
        assert!(!prefs.remove_shell(tool));
        let id = prefs.select(dir.path().to_owned());
        prefs.projects[0].shell = Some(tool);
        prefs.shell = Tool::Cmd;
        prefs.record(id, tool);
        assert!(!prefs.set_shell_enabled(tool, false));
        assert!(!prefs.remove_shell(tool));
        prefs.save(&file)?;
        let mut loaded = Settings::load(&file)?;
        assert_eq!(fs::read(dir.path().join("workspace.v7.json"))?, v7);
        assert_eq!(loaded.projects[0].shell_or(loaded.shell), tool);
        assert_eq!(loaded.tool_label(loaded.history[0].tool), "Local");
        loaded.projects[0].shell = None;
        assert!(loaded.set_shell_enabled(tool, false));
        assert!(!loaded.enabled_shells().any(|s| s == tool));
        loaded.save(&file)?;
        let mut loaded = Settings::load(&file)?;
        assert!(!loaded.shell_enabled(tool));
        assert!(loaded.remove_shell(tool));
        assert!(loaded.history.is_empty());
        assert!(!loaded.has_shell(tool));
        loaded.validate()?;
        Ok(())
    }

    #[test]
    fn existing_shell_with_new_agent_name_survives_catalog_upgrade() -> Result<()> {
        let mut prefs = Settings::default();
        let path = Path::new(r"C:\Bin\legacy.exe");
        assert!(prefs.check_shell("qwen", path).is_err());
        let id = prefs.allocate();
        prefs.custom_shells.push(CustomShell {
            id,
            name: "qwen".into(),
            path: path.into(),
        });
        prefs.shell = Tool::CustomShell(id);
        let loaded = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        assert_eq!(loaded.shell, Tool::CustomShell(id));
        assert_eq!(loaded.tool_label(loaded.shell), "qwen");
        Ok(())
    }

    #[test]
    fn reject_duplicate_shells_invalid_ids_and_stale_references() {
        let mut prefs = Settings::default();
        let path = Path::new(r"C:\Bin\some shell.exe");
        assert!(prefs.check_shell("CMD", path).is_err());
        let tool = prefs.add_custom_shell("Local".into(), path.into()).unwrap();
        assert!(
            prefs
                .check_shell("Other", Path::new("c:/bin/SOME SHELL.exe"))
                .is_err()
        );
        assert!(prefs.check_shell("local", Path::new("C:/new.exe")).is_err());
        prefs.disabled_shells = vec![Tool::Cmd, Tool::Cmd];
        assert!(prefs.validate().is_err());
        prefs.disabled_shells = vec![Tool::CustomShell(99)];
        assert!(prefs.validate().is_err());
        prefs.disabled_shells.clear();
        prefs.shell = tool;
        prefs.custom_shells.clear();
        assert!(prefs.validate().is_err());
    }
}
