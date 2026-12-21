use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub(crate) mod cli_home;
mod shells;
mod tree;

pub(crate) const VERSION: u8 = 11;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Language {
    #[default]
    Chinese,
    English,
}

impl Language {
    pub fn t(self, zh: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::Chinese => zh,
            Self::English => en,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Tool {
    #[cfg_attr(not(target_os = "macos"), default)]
    PowerShell,
    #[cfg_attr(target_os = "macos", default)]
    Zsh,
    Bash,
    Fish,
    Sh,
    Cmd,
    GitBash,
    Pwsh,
    Wsl,
    CustomShell(u64),
    Codex,
    Claude,
    Pi,
    Agy,
    Grok,
    DeepSeek,
    OpenCode,
    Kimi,
    Qwen,
    Gemini,
    Copilot,
    Cline,
    Omp,
    ZCode,
    // SSH lives only in an open tab, never as a persisted CLI or shell.
    #[serde(skip)]
    Ssh,
}

impl Tool {
    #[cfg(target_os = "macos")]
    pub const SHELLS: [Self; 5] = [Self::Zsh, Self::Bash, Self::Fish, Self::Sh, Self::Pwsh];
    #[cfg(not(target_os = "macos"))]
    pub const SHELLS: [Self; 5] = [
        Self::Cmd,
        Self::GitBash,
        Self::PowerShell,
        Self::Pwsh,
        Self::Wsl,
    ];
    pub const CLIS: [Self; 14] = [
        Self::Claude,
        Self::Codex,
        Self::Pi,
        Self::Agy,
        Self::Grok,
        Self::DeepSeek,
        Self::OpenCode,
        Self::Kimi,
        Self::Qwen,
        Self::Gemini,
        Self::Copilot,
        Self::Cline,
        Self::Omp,
        Self::ZCode,
    ];

    pub fn is_shell(self) -> bool {
        !Self::CLIS.contains(&self) && self != Self::Ssh
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Cmd => "cmd",
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::Sh => "sh",
            Self::GitBash => "bash",
            Self::PowerShell => "powershell",
            Self::Pwsh => "pwsh",
            Self::Wsl => "wsl",
            Self::CustomShell(_) => "custom-shell",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::Agy => "agy",
            Self::Grok => "grok",
            Self::DeepSeek => "dsh-tui",
            Self::OpenCode => "opencode",
            Self::Kimi => "kimi",
            Self::Qwen => "qwen",
            Self::Gemini => "gemini",
            Self::Copilot => "copilot",
            Self::Cline => "cline",
            Self::Omp => "omp",
            Self::ZCode => "zcode",
            Self::Ssh => "ssh",
        }
    }

    // Agent 配置使用稳定 ID，不跟随 DeepSeek 的启动器名称或别名。
    pub(crate) fn proxy_id(self) -> &'static str {
        match self {
            Self::DeepSeek => "deepseek-harness",
            _ => self.command(),
        }
    }

    pub(crate) fn agent_label(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Kimi => "Kimi",
            _ => self.label(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PowerShell => "PowerShell",
            Self::Zsh => "Zsh",
            Self::Bash => "Bash",
            Self::Fish => "Fish",
            Self::Sh => "Sh",
            Self::Cmd => "CMD",
            Self::GitBash => "Git Bash",
            Self::Pwsh => "PowerShell 7",
            Self::Wsl => "WSL",
            Self::CustomShell(_) => "Shell",
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Pi => "Pi Coding Agent",
            Self::Agy => "Antigravity CLI",
            Self::Grok => "Grok Build",
            Self::DeepSeek => "DeepSeek Harness TUI",
            Self::OpenCode => "OpenCode",
            Self::Kimi => "Kimi Code",
            Self::Qwen => "Qwen Code",
            Self::Gemini => "Gemini CLI",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Cline => "Cline CLI",
            Self::Omp => "Oh My Pi",
            Self::ZCode => "ZCode",
            Self::Ssh => "SSH",
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Folder {
    pub id: u64,
    pub name: String,
    pub parent: Option<u64>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub parent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub pinned: bool,
    pub tool: Option<Tool>,
    #[serde(default)]
    pub shell: Option<Tool>,
    #[serde(default)]
    pub ssh: Option<String>,
    #[serde(default)]
    pub proxy: crate::connections::ProjectProxy,
    #[serde(default)]
    pub args: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub startup_cmd: String,
    #[serde(default)]
    pub env: String,
    pub codex: Option<u64>,
    pub claude: Option<u64>,
}

impl Project {
    pub fn default_app(&self) -> Option<Tool> {
        if self.ssh.is_some() {
            Some(Tool::Ssh)
        } else {
            self.tool.filter(|tool| Tool::CLIS.contains(tool))
        }
    }

    pub fn shell_or(&self, default: Tool) -> Tool {
        // v3 中 tool 同时表示默认 CLI 或 Shell，不能让旧项目悄悄切换解释器。
        self.shell
            .or_else(|| self.tool.filter(|tool| tool.is_shell()))
            .unwrap_or(default)
    }

    pub fn provider(&self, tool: Tool) -> Option<u64> {
        match tool {
            Tool::Codex => self.codex,
            Tool::Claude => self.claude,
            _ => None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Provider {
    pub id: u64,
    pub name: String,
    pub tool: Tool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<crate::provider::Managed>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Panel {
    Stats,
    Files,
    Git,
    Providers,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PanelWidths {
    pub files: u16,
    pub git: u16,
    pub stats: u16,
    pub resources: u16,
    pub timeline: u16,
    pub providers: u16,
}

impl Default for PanelWidths {
    fn default() -> Self {
        Self {
            files: 220,
            git: 196,
            stats: 203,
            resources: 300,
            timeline: 300,
            providers: 320,
        }
    }
}

impl PanelWidths {
    pub(crate) fn get(mut self, panel: Panel, view: crate::settings::SideView) -> u16 {
        *self.slot(panel, view)
    }

    pub(crate) fn slot(&mut self, panel: Panel, view: crate::settings::SideView) -> &mut u16 {
        use crate::settings::SideView;
        match panel {
            Panel::Files => &mut self.files,
            Panel::Git => &mut self.git,
            Panel::Providers => &mut self.providers,
            Panel::Stats => match view {
                SideView::Stats => &mut self.stats,
                SideView::Resources => &mut self.resources,
                SideView::Timeline => &mut self.timeline,
            },
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Launch {
    pub project: u64,
    pub tool: Tool,
    pub when: String,
}

pub(crate) const SIDEBAR_MIN: u16 = 168;
pub(crate) const SIDEBAR_MAX: u16 = 500;

// Missing values restore the original left sidebar, right tools and top tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WorkspaceLayout {
    pub sidebar_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_collapsed: Option<bool>,
    pub sidebar_right: bool,
    pub panel_hidden: bool,
    pub panel_left: bool,
    pub tabs_hidden: bool,
    pub tabs_bottom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    version: u8,
    pub lang: Language,
    pub light: bool,
    pub font_size: u8,
    pub appearance: crate::settings::Appearance,
    pub connections: crate::connections::Connections,
    pub session_sources: crate::session_history::Sources,
    #[serde(default)]
    pub history_naming: crate::session_history::naming::Config,
    pub history_descending: u16,
    pub history_width: u16,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub history_notes: std::collections::BTreeMap<u64, crate::session_history::Note>,
    pub pricing: crate::pricing::Pricing,
    // Distinguish a pre-catalog workspace from a deliberately emptied price list.
    pricing_initialized: bool,
    pub shell: Tool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_shells: Vec<shells::CustomShell>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    disabled_shells: Vec<Tool>,
    pub projects: Vec<Project>,
    pub folders: Vec<Folder>,
    pub order: Vec<u64>,
    pub last: Option<u64>,
    pub providers: Vec<Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) codex_default: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) claude_default: Option<u64>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    disabled_providers: BTreeSet<u64>,
    pub codex_common: String,
    pub claude_common: String,
    pub templates: Vec<crate::templates::Template>,
    pub extensions: crate::extensions::Library,
    pub panel: Option<Panel>,
    pub(crate) workspace_layout: WorkspaceLayout,
    #[serde(skip_serializing_if = "crate::files::ignore::Ignored::is_empty")]
    pub(crate) file_ignored: crate::files::ignore::Ignored,
    pub left_width: u16,
    // Keep the existing serialized key for the merged frame only.
    pub right_width: u16,
    pub(crate) panel_widths: PanelWidths,
    sequence: u64,
    pub history: Vec<Launch>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            lang: Language::default(),
            light: false,
            font_size: 15,
            appearance: Default::default(),
            connections: Default::default(),
            session_sources: Default::default(),
            history_naming: Default::default(),
            history_descending: 0,
            history_width: 276,
            history_notes: Default::default(),
            pricing: Default::default(),
            pricing_initialized: false,
            shell: Tool::default(),
            custom_shells: vec![],
            disabled_shells: vec![],
            projects: vec![],
            folders: vec![],
            order: vec![],
            sequence: 0,
            providers: vec![],
            codex_default: None,
            claude_default: None,
            disabled_providers: BTreeSet::new(),
            codex_common: String::new(),
            claude_common: String::new(),
            templates: vec![],
            extensions: Default::default(),
            panel: None,
            workspace_layout: Default::default(),
            file_ignored: Default::default(),
            left_width: 248,
            right_width: 300,
            panel_widths: Default::default(),
            last: None,
            history: vec![],
        }
    }
}

pub(crate) use crate::platform::paths::default_data_dir;

fn storage_root(custom: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(dir) = custom {
        ensure!(dir.is_absolute(), "FARDOCK_HOME: expected an absolute path");
        return Ok(dir);
    }
    default_data_dir()
}

pub(crate) fn data_dir() -> Result<PathBuf> {
    storage_root(std::env::var_os("FARDOCK_HOME").map(PathBuf::from))
}

pub fn config_file() -> Result<PathBuf> {
    Ok(data_dir()?.join("workspace.json"))
}

#[test]
fn storage_override_must_be_absolute_and_wins_over_default() -> Result<()> {
    let root = std::env::current_dir()?.join("应用 测试");
    assert_eq!(storage_root(None)?, default_data_dir()?);
    assert_eq!(storage_root(Some(root.clone()))?, root);
    assert!(storage_root(Some("relative".into())).is_err());
    assert!(storage_root(Some(PathBuf::new())).is_err());
    Ok(())
}

// Atomic replacement changes the JSON file's identity. Lock a stable sibling instead.
pub fn claim_writer(file: &Path) -> Result<fs::File> {
    let lock = file.with_extension("lock");
    if let Some(dir) = lock.parent() {
        fs::create_dir_all(dir)?;
    }
    let handle = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)?;
    handle.try_lock()?;
    Ok(handle)
}

pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn project_path(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    ensure!(fs::metadata(&path)?.is_dir(), "{}", path.display());
    Ok(path)
}

impl Settings {
    pub fn load(file: &Path) -> Result<Self> {
        let bytes = match fs::read(file) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut initial = Self::default();
                initial.appearance.general.auto_language = true;
                initial.initialize_prices();
                return Ok(initial);
            }
            Err(e) => return Err(e.into()),
        };
        Self::from_bytes(&bytes)
    }

    fn initialize_prices(&mut self) {
        if !self.pricing_initialized {
            self.pricing.seed_if_empty();
            self.pricing_initialized = true;
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut raw: serde_json::Value = serde_json::from_slice(bytes)?;
        let format = version(&raw)?;
        crate::provider::upgrade_keys(&mut raw, format)?;
        if format <= 10 {
            crate::connections::upgrade_proxy(&mut raw)?;
        }
        let mut state: Self = match format {
            1 => from_legacy(raw)?,
            2 => Self::from_grouped(raw)?,
            3.. if format <= u64::from(VERSION) => serde_json::from_value(raw)?,
            v => anyhow::bail!("workspace.json v{v}"),
        };
        state.version = VERSION;
        state.font_size = state.font_size.clamp(8, 32);
        state.left_width = state.left_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        // Old workspaces shared one width up to 820, often widened to read code.
        // Do not carry an oversized preview into the new navigation pane.
        if state.right_width > 500 {
            state.right_width = 300;
        }
        state.right_width = state.right_width.max(300);
        state.history_width = state.history_width.clamp(240, 540);
        state.sequence = state.validate()?;
        state.initialize_prices();
        state.history.truncate(50);
        if state.last.and_then(|id| state.project(id)).is_none() {
            state.last = state.projects.first().map(|p| p.id);
        }
        Ok(state)
    }

    pub(crate) fn validate(&self) -> Result<u64> {
        ensure!(self.version == VERSION, "invalid workspace version");
        ensure!(self.session_sources.valid(), "invalid session sources");
        ensure!(self.pricing.valid(), "invalid pricing");
        ensure!(self.connections.valid(), "invalid connections");
        ensure!(self.appearance.valid(), "invalid appearance");
        for tool in [Tool::Codex, Tool::Claude] {
            if !self.common(tool).is_empty()
                && !self
                    .providers
                    .iter()
                    .any(|m| m.tool == tool && m.managed.is_some())
            {
                self.check_common(tool, self.common(tool), None)
                    .map_err(anyhow::Error::msg)?;
            }
        }
        ensure!(self.extensions.valid(), "invalid extension library");
        let mut ids = std::collections::HashSet::new();
        for profile in &self.providers {
            ensure!(
                ids.insert(profile.id)
                    && profile.id > 0
                    && matches!(profile.tool, Tool::Claude | Tool::Codex)
                    && !profile.name.trim().is_empty()
                    && profile.valid_for_storage(self),
                "invalid provider"
            );
        }
        ensure!(
            self.disabled_providers.iter().all(|id| ids.contains(id)),
            "unknown disabled provider"
        );
        for tool in [Tool::Claude, Tool::Codex] {
            if let Some(id) = self.default_provider(tool) {
                ensure!(
                    self.can_route(tool, id),
                    "invalid workspace provider default"
                );
            }
        }
        self.validate_shells(&mut ids)?;
        for project in &self.projects {
            ensure!(
                project.path.is_absolute()
                    && project.proxy.valid()
                    && !project.name.trim().is_empty()
                    && project.color.is_none_or(|rgb| rgb <= 0xffffff)
                    && project
                        .ssh
                        .as_deref()
                        .is_none_or(|name| self.connections.host(name).is_some())
                    && !matches!(project.tool, Some(Tool::CustomShell(_)))
                    && self.shell_enabled(project.shell_or(self.shell))
                    && ids.insert(project.id)
                    && project.id > 0,
                "invalid project"
            );
            crate::terminal::validate_launch(&project.args, &project.env, self.lang)
                .map_err(anyhow::Error::msg)?;
            crate::terminal::startup::validate(&project.startup_cmd, self.lang)
                .map_err(anyhow::Error::msg)?;
            ensure!(
                project.startup_cmd.is_empty() || (project.tool.is_none() && project.ssh.is_none()),
                "Startup command requires a local shell project"
            );
            for tool in [Tool::Codex, Tool::Claude] {
                if project.provider(tool).is_some() {
                    ensure!(
                        self.provider(project, tool).is_some(),
                        "missing or disabled provider"
                    );
                }
            }
        }
        for template in &self.templates {
            ensure!(
                ids.insert(template.id)
                    && template.valid()
                    && template.project.is_none_or(|id| self.project(id).is_some()),
                "invalid template"
            );
        }
        self.validate_tree(&mut ids)?;
        let sequence = self.sequence.max(ids.into_iter().max().unwrap_or(0));
        ensure!(sequence < u64::MAX - 1_000_000, "invalid id");
        ensure!(
            self.history
                .iter()
                .all(|l| self.project(l.project).is_some()
                    && (!l.tool.is_shell() || self.has_shell(l.tool))),
            "invalid history"
        );
        Ok(sequence)
    }

    // 只写显式项目配置与启动元数据，不收集终端输入、输出或继承环境。
    pub fn save(&self, file: &Path) -> Result<()> {
        self.validate()?;
        let dir = file
            .parent()
            .ok_or_else(|| anyhow::anyhow!("workspace.json"))?;
        fs::create_dir_all(dir)?;
        // 每个旧版仅在首次写回时备份原始字节，冲突时保留原文件及已有备份。
        if file.try_exists()? {
            let original = fs::read(file)?;
            let current = version(&serde_json::from_slice(&original)?)?;
            ensure!(
                (1..=u64::from(VERSION)).contains(&current),
                "workspace.json v{current}"
            );
            if current < u64::from(VERSION) {
                let backup = file.with_extension(format!("v{current}.json"));
                if backup.try_exists()? {
                    ensure!(
                        fs::read(&backup)? == original,
                        "workspace.v{current}.json: backup conflict"
                    );
                } else {
                    let mut copy = tempfile::NamedTempFile::new_in(dir)?;
                    copy.write_all(&original)?;
                    copy.as_file().sync_all()?;
                    copy.persist_noclobber(backup)?;
                }
            }
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&serde_json::to_vec_pretty(self)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(file)?;
        Ok(())
    }

    pub fn project(&self, id: u64) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }
    pub fn project_mut(&mut self, id: u64) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    pub(crate) fn default_provider(&self, tool: Tool) -> Option<u64> {
        match tool {
            Tool::Codex => self.codex_default,
            Tool::Claude => self.claude_default,
            _ => None,
        }
    }

    pub(crate) fn can_route(&self, tool: Tool, id: u64) -> bool {
        self.provider_enabled(id)
            && self
                .providers
                .iter()
                .any(|p| p.tool == tool && p.id == id && p.ready(self.common(tool)))
    }

    pub(crate) fn set_default_provider(&mut self, tool: Tool, provider: Option<u64>) -> bool {
        if provider.is_some_and(|id| !self.can_route(tool, id)) {
            return false;
        }
        match tool {
            Tool::Codex => self.codex_default = provider,
            Tool::Claude => self.claude_default = provider,
            _ => return false,
        }
        true
    }

    pub fn provider(&self, project: &Project, tool: Tool) -> Option<&Provider> {
        // 显式项目配置始终优先。无覆盖时才允许采用当前工具的工作区默认。
        let id = project
            .provider(tool)
            .or_else(|| self.default_provider(tool))?;
        self.providers
            .iter()
            .find(|p| p.id == id && p.tool == tool && self.provider_enabled(id))
    }
    pub fn bind(&mut self, project: u64, tool: Tool, provider: Option<u64>) -> bool {
        if provider.is_some_and(|id| !self.can_route(tool, id)) {
            return false;
        }
        let Some(item) = self.project_mut(project) else {
            return false;
        };
        match tool {
            Tool::Codex => item.codex = provider,
            Tool::Claude => item.claude = provider,
            _ => return false,
        }
        true
    }
    pub fn provider_in_use(&self, id: u64) -> bool {
        self.codex_default == Some(id)
            || self.history_naming.provider == Some(id)
            || self.claude_default == Some(id)
            || self
                .projects
                .iter()
                .any(|p| p.codex == Some(id) || p.claude == Some(id))
    }

    // 目录中未显式禁用的项默认启用，包括旧版本保存的配置。启用不等于配置就绪。
    pub(crate) fn provider_enabled(&self, id: u64) -> bool {
        !self.disabled_providers.contains(&id)
    }

    pub(crate) fn set_provider_enabled(&mut self, id: u64, enabled: bool) -> bool {
        if !self.providers.iter().any(|p| p.id == id) || (!enabled && self.provider_in_use(id)) {
            return false;
        }
        if enabled {
            self.disabled_providers.remove(&id);
        } else {
            self.disabled_providers.insert(id);
        }
        true
    }

    pub fn remove_provider(&mut self, id: u64) -> bool {
        if self.provider_in_use(id) {
            return false;
        }
        let count = self.providers.len();
        self.providers.retain(|p| p.id != id);
        self.disabled_providers.remove(&id);
        self.providers.len() != count
    }

    pub(crate) fn next_id(&self) -> u64 {
        // 加载时通用配置可能先于序号校验，损坏的最大序号应由 validate 拒绝。
        self.sequence.saturating_add(1)
    }

    pub fn allocate(&mut self) -> u64 {
        self.sequence = self.next_id();
        self.sequence
    }

    // Folder picking reuses an existing project. Explicit clones keep distinct identities.
    pub fn select(&mut self, path: PathBuf) -> u64 {
        let matches = |p: &Project| {
            p.path == path
                || cfg!(windows) && p.path.as_os_str().eq_ignore_ascii_case(path.as_os_str())
        };
        let existing = self
            .last
            .and_then(|id| self.project(id))
            .filter(|p| matches(p))
            .or_else(|| self.projects.iter().find(|p| matches(p)));
        let id = if let Some(existing) = existing {
            existing.id
        } else {
            let id = self.allocate();
            self.projects.push(Project {
                id,
                name: folder_name(&path),
                path,
                parent: None,
                icon: None,
                color: None,
                pinned: false,
                tool: None,
                shell: None,
                ssh: None,
                proxy: Default::default(),
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                codex: None,
                claude: None,
            });
            self.order.push(id);
            id
        };
        self.last = Some(id);
        id
    }

    pub fn remove(&mut self, id: u64) {
        if self.project(id).is_none() {
            return;
        }
        self.projects.retain(|p| p.id != id);
        self.order.retain(|&item| item != id);
        self.history.retain(|entry| entry.project != id);
        self.templates.retain(|t| t.project != Some(id));
        self.file_ignored.remove(id);
        if self.last == Some(id) {
            self.last = self.projects.first().map(|p| p.id);
        }
    }

    pub fn record(&mut self, project: u64, tool: Tool) {
        self.history.insert(
            0,
            Launch {
                project,
                tool,
                when: jiff::Zoned::now().strftime("%Y-%m-%d  %H:%M").to_string(),
            },
        );
        self.history.truncate(50);
    }
}

fn version(raw: &serde_json::Value) -> Result<u64> {
    ensure!(raw.is_object(), "workspace.json");
    match raw.get("version") {
        None => Ok(1),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("workspace.json version")),
    }
}

fn from_legacy(raw: serde_json::Value) -> Result<Settings> {
    #[derive(Deserialize)]
    struct OldLaunch {
        path: PathBuf,
        tool: Tool,
        when: String,
    }
    #[derive(Deserialize)]
    struct OldWorkspace {
        #[serde(default)]
        projects: Vec<PathBuf>,
        last: Option<PathBuf>,
        #[serde(default)]
        history: Vec<OldLaunch>,
        #[serde(flatten)]
        settings: Settings,
    }
    let old: OldWorkspace = serde_json::from_value(raw)?;
    let mut state = old.settings;
    state.sequence = 0;
    for path in old.projects {
        state.select(path);
    }
    let last = old
        .last
        .and_then(|path| state.projects.iter().find(|p| p.path == path).map(|p| p.id));
    for item in old.history.into_iter().take(50) {
        let project = state.select(item.path);
        state.history.push(Launch {
            project,
            tool: item.tool,
            when: item.when,
        });
    }
    state.last = last;
    Ok(state)
}

#[derive(Default, Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Layout {
    pub vertical: bool,
    pub split_percent: Option<u8>,
    pub left: Option<u64>,
    pub right: Option<u64>,
    pub focus: Option<u64>,
}

impl Layout {
    pub fn visible(&self, id: u64) -> bool {
        self.left == Some(id) || self.right == Some(id)
    }

    pub fn activate(&mut self, id: u64) {
        if !self.visible(id) {
            if self.right.is_some() && self.focus == self.right {
                self.right = Some(id);
            } else {
                self.left = Some(id);
            }
        }
        self.focus = Some(id);
    }

    pub fn collapse(&mut self) {
        self.left = self.focus;
        self.right = None;
    }

    pub fn replace(&mut self, previous: u64, next: u64) {
        for slot in [&mut self.left, &mut self.right, &mut self.focus] {
            if *slot == Some(previous) {
                *slot = Some(next);
            }
        }
    }

    // 关闭分屏一侧后保留另一侧，不关闭任何其余进程。
    pub fn remove(&mut self, id: u64, fallback: Option<u64>) {
        if !self.visible(id) {
            return;
        }
        if self.left == Some(id) {
            self.left = self.right.or(fallback);
        }
        self.right = None;
        self.focus = self.left;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_and_proxy_agents_have_stable_ids_and_commands() -> Result<()> {
        assert_eq!(
            Tool::CLIS.map(Tool::command),
            [
                "claude", "codex", "pi", "agy", "grok", "dsh-tui", "opencode", "kimi", "qwen",
                "gemini", "copilot", "cline", "omp", "zcode",
            ]
        );
        let mut ids = BTreeSet::new();
        let mut prefs = Settings::default();
        let dir = tempfile::tempdir()?;
        let id = prefs.select(dir.path().to_owned());
        for tool in Tool::CLIS {
            assert!(ids.insert(tool.proxy_id()));
            assert!(!tool.is_shell());
            prefs.project_mut(id).unwrap().tool = Some(tool);
            let loaded = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
            assert_eq!(loaded.project(id).unwrap().default_app(), Some(tool));
        }
        assert!(ids.contains("deepseek-harness"));
        assert!(!ids.contains("dsh-tui"));
        Ok(())
    }

    #[test]
    fn split_and_switch_do_not_redirect_to_closed_tab() {
        let mut layout = Layout::default();
        layout.activate(1);
        layout.right = Some(2);
        layout.activate(2);
        layout.activate(3);
        assert_eq!(
            (layout.left, layout.right, layout.focus),
            (Some(1), Some(3), Some(3))
        );
        layout.remove(2, None);
        assert!(layout.visible(3));
        layout.remove(1, None);
        assert_eq!(layout.focus, Some(3));
        layout.remove(3, None);
        assert_eq!(layout.focus, None);
    }

    #[test]
    fn relaunch_replaces_only_one_pane() {
        let mut layout = Layout {
            vertical: false,
            split_percent: None,
            left: Some(3),
            right: Some(4),
            focus: Some(4),
        };
        layout.replace(3, 5);
        layout.activate(5);
        assert_eq!(
            (layout.left, layout.right, layout.focus),
            (Some(5), Some(4), Some(5))
        );
        layout.replace(4, 6);
        layout.activate(6);
        assert_eq!(
            (layout.left, layout.right, layout.focus),
            (Some(5), Some(6), Some(6))
        );
    }

    #[test]
    fn workspace_lock_survives_atomic_saves_and_releases_on_exit() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("workspace.json");
        let writer = claim_writer(&file)?;
        Settings::default().save(&file)?;
        assert!(claim_writer(&file).is_err());
        drop(writer);
        claim_writer(&file)?;
        Ok(())
    }

    #[test]
    fn project_roundtrip_and_remove_do_not_delete_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("state.json");
        let dir = temp.path().join("中文 project");
        fs::create_dir(&dir)?;
        let mut prefs = Settings::load(&file)?;
        let id = prefs.select(dir.clone());
        prefs.select(dir.clone());
        prefs.lang = Language::English;
        prefs.save(&file)?;
        prefs.record(id, Tool::Codex);
        prefs.save(&file)?;
        let mut prefs = Settings::load(&file)?;
        assert_eq!(prefs.projects.len(), 1);
        assert_eq!(prefs.history.len(), 1);
        assert_eq!(prefs.lang, Language::English);
        prefs.remove(id);
        assert!(dir.is_dir() && prefs.last.is_none() && prefs.history.is_empty());
        assert!(project_path(&file).is_err());
        Ok(())
    }

    #[test]
    fn legacy_state_migrates_without_overwriting_original_or_losing_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let paths = [dir.path().join("一"), dir.path().join("二")];
        let raw = serde_json::to_vec(&serde_json::json!({
            "version":1,"projects":paths, "last":paths[1],"lang":"English","shell":"Cmd","font_size":17,
            "history":[{"path":paths[0],"tool":"Claude","when":"2026-12-10 13:46"}]
        }))?;
        fs::write(&file, &raw)?;
        let prefs = Settings::load(&file)?;
        assert_eq!(prefs.last, Some(prefs.projects[1].id));
        assert_eq!(prefs.history[0].project, prefs.projects[0].id);
        assert_eq!(prefs.shell, Tool::Cmd);
        assert_eq!(prefs.font_size, 17);
        assert_eq!(prefs.lang, Language::English);
        assert_eq!(fs::read(&file)?, raw);
        prefs.save(&file)?;
        Settings::load(&file)?.save(&file)?;
        assert_eq!(fs::read(file.with_extension("v1.json"))?, raw);
        assert_eq!(Settings::load(&file)?.version, VERSION);
        Ok(())
    }

    #[test]
    fn migration_refuses_conflicting_backup_then_retries_and_rolls_back() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let backup = file.with_extension("v1.json");
        let original = br#"{"version":1,"shell":"Cmd"}"#;
        fs::write(&file, original)?;
        let prefs = Settings::load(&file)?;
        fs::write(&backup, b"unrelated")?;
        assert!(prefs.save(&file).is_err());
        assert_eq!(fs::read(&file)?, original);
        assert_eq!(fs::read(&backup)?, b"unrelated");
        fs::rename(&backup, dir.path().join("previous-backup.json"))?;
        prefs.save(&file)?;
        assert_eq!(fs::read(&backup)?, original);
        fs::copy(&backup, &file)?;
        assert_eq!(Settings::load(&file)?.shell, Tool::Cmd);
        prefs.save(&file)?;
        Ok(())
    }

    #[test]
    fn v3_shell_choice_and_tree_survive_independent_cli_settings_and_rollback() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let backup = file.with_extension("v3.json");
        let original = serde_json::to_vec(&serde_json::json!({
            "version": 3, "shell": "PowerShell", "last": 7,
            "projects": [
                {"id": 7, "name":"shell", "path":dir.path(), "parent": 9, "tool":"Cmd"},
                {"id": 8, "name":"cli", "path":dir.path(), "tool":"Claude"}
            ],
            "folders": [{"id":9, "name":"group", "collapsed":true}],
            "order":[9, 7, 8]
        }))?;
        fs::write(&file, &original)?;
        let mut prefs = Settings::load(&file)?;
        assert_eq!(prefs.version, VERSION);
        assert_eq!(prefs.project(7).unwrap().shell_or(prefs.shell), Tool::Cmd);
        assert_eq!(
            prefs.project(8).unwrap().shell_or(prefs.shell),
            Tool::PowerShell
        );
        assert!(prefs.templates.is_empty() && !backup.try_exists()?);
        let project = prefs.project_mut(7).unwrap();
        assert!(project.shell.is_none() && project.args.is_empty() && project.env.is_empty());
        project.shell = Some(Tool::GitBash);
        project.tool = Some(Tool::Gemini);
        project.args = "--model local".into();
        project.env = r#"{"DEMO":"test"}"#.into();
        fs::write(&backup, b"different")?;
        assert!(prefs.save(&file).is_err());
        assert_eq!(fs::read(&file)?, original);
        assert_eq!(fs::read(&backup)?, b"different");
        fs::rename(&backup, dir.path().join("previous.json"))?;
        prefs.save(&file)?;
        let mut reopened = Settings::load(&file)?;
        assert!(reopened.folder(9).unwrap().collapsed);
        assert_eq!(reopened.project_ids_in(9), [7]);
        let project = reopened.project(7).unwrap();
        assert_eq!(project.shell_or(reopened.shell), Tool::GitBash);
        assert_eq!(project.tool, Some(Tool::Gemini));
        assert_eq!(project.args, "--model local");
        assert_eq!(project.env, r#"{"DEMO":"test"}"#);
        reopened.save(&file)?;
        assert_eq!(fs::read(&backup)?, original);
        let saved = fs::read(&file)?;
        reopened.project_mut(7).unwrap().env = r#"{"API_KEY":"hidden"}"#.into();
        assert!(reopened.save(&file).is_err());
        assert_eq!(fs::read(&file)?, saved);
        fs::copy(&backup, &file)?;
        assert_eq!(
            Settings::load(&file)?.project(7).unwrap().tool,
            Some(Tool::Cmd)
        );
        Ok(())
    }

    #[test]
    fn removing_a_project_only_removes_its_own_templates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("workspace.json");
        let mut settings = Settings::default();
        let first = settings.select(dir.path().into());
        let second = settings.select(dir.path().join("other"));
        for project in [None, Some(first), Some(second)] {
            let id = settings.allocate();
            settings.templates.push(crate::templates::Template {
                id,
                project,
                name: "Build".into(),
                command: "cargo check".into(),
                description: String::new(),
            });
        }
        settings.remove(first);
        settings.save(&file)?;
        let mut prefs = Settings::load(&file)?;
        assert_eq!(prefs.templates.len(), 2);
        assert_eq!(prefs.templates[0].project, None);
        assert_eq!(prefs.templates[1].project, Some(second));
        prefs.templates[1].project = Some(first);
        assert!(prefs.save(&file).is_err());
        prefs.templates[1].project = Some(second);
        prefs.templates[1].id = second;
        assert!(prefs.save(&file).is_err());
        Ok(())
    }

    #[test]
    fn upgrade_v8_backs_up_before_persisting_shell_startup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("workspace.json");
        let mut state = Settings::default();
        let project = state.select(tmp.path().to_owned());
        let mut old = serde_json::to_value(state)?;
        old["version"] = 8.into();
        let original = serde_json::to_vec(&old)?;
        fs::write(&file, &original)?;
        let mut loaded = Settings::load(&file)?;
        let item = loaded.project_mut(project).unwrap();
        assert!(item.startup_cmd.is_empty());
        item.startup_cmd = "echo ready && ^\necho done".into();
        loaded.save(&file)?;
        assert_eq!(fs::read(file.with_extension("v8.json"))?, original);
        let mut saved = Settings::load(&file)?;
        assert_eq!(
            saved.project(project).unwrap().startup_cmd,
            "echo ready && ^\necho done"
        );
        saved.project_mut(project).unwrap().tool = Some(Tool::Codex);
        assert!(saved.validate().is_err());
        Ok(())
    }

    #[test]
    fn same_folder_distinct_projects_keep_profiles_and_history_isolated() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut settings = Settings::default();
        let first = settings.select(dir.path().into());
        let mut second = settings.project(first).unwrap().clone();
        let id = settings.allocate();
        second.id = id;
        settings.projects.push(second);
        settings.order.push(id);
        let profile = settings.allocate();
        settings.providers.push(Provider {
            id: profile,
            name: "test".into(),
            tool: Tool::Codex,
            target: "testing".into(),
            managed: None,
        });
        assert!(!settings.bind(id, Tool::Claude, Some(profile)));
        assert!(settings.bind(id, Tool::Codex, Some(profile)));
        assert!(
            settings
                .provider(settings.project(first).unwrap(), Tool::Codex)
                .is_none()
        );
        settings.record(first, Tool::Cmd);
        settings.record(id, Tool::Codex);
        settings.remove(first);
        let file = dir.path().join("workspace.json");
        settings.save(&file)?;
        let mut settings = Settings::load(&file)?;
        assert_eq!(settings.history.len(), 1);
        assert_eq!(settings.history[0].project, id);
        assert_eq!(
            settings
                .provider(settings.project(id).unwrap(), Tool::Codex)
                .unwrap()
                .target,
            "testing"
        );
        assert!(!settings.remove_provider(profile));
        assert_eq!(settings.project(id).unwrap().codex, Some(profile));
        assert!(settings.bind(id, Tool::Codex, None));
        assert!(settings.remove_provider(profile));
        assert!(settings.project(id).unwrap().codex.is_none());
        Ok(())
    }

    #[test]
    fn damaged_and_future_settings_are_not_defaults() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("state.json");
        for bytes in ["{", r#"{"version":12}"#] {
            fs::write(&file, bytes)?;
            assert!(Settings::load(&file).is_err());
            assert_eq!(fs::read_to_string(&file)?, bytes);
        }
        Ok(())
    }
}
