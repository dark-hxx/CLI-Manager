//! 只读解析旧版 CLI-Manager 的 SQLite 数据，并生成可预览、可重复执行的工作区合并计划。
mod ui;

pub(crate) use ui::State;

use crate::{
    extensions::{local_drive_metadata, local_path},
    files::is_link,
    model::{Language, Project, Settings, Tool},
    sqlite::Connection,
    templates::Template,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::CString,
    fs, io,
    path::{Path, PathBuf},
};

const DB_FILE: &str = "cli-manager.db";
const DEFAULT_DIR_NAME: &str = ".cli-manager";
const MAX_DB_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ROWS: usize = 20_000;
const MAX_SQLITE_LENGTH: i32 = 2 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 160;
const MAX_OLD_ENV_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Issue {
    Location,
    DefaultLocation,
    HomeUnavailable,
    Database,
    TooLarge,
    Write,
}

/// 旧版安装版的默认数据根，与上游 `default_data_dir` 的主目录规则一致。
pub(crate) fn default_directory() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .or_else(dirs::home_dir)?;
    Some(default_directory_for_home(&home))
}

fn default_directory_for_home(home: &Path) -> PathBuf {
    home.join(DEFAULT_DIR_NAME)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Summary {
    pub projects_added: usize,
    pub projects_existing: usize,
    pub folders_added: usize,
    pub folders_existing: usize,
    pub templates_added: usize,
    pub templates_existing: usize,
    pub skipped_ssh: usize,
    pub skipped_invalid: usize,
    pub skipped_settings: usize,
    pub skipped_templates: usize,
    pub limited: bool,
}

impl Summary {
    pub(crate) fn skipped_total(&self) -> usize {
        self.skipped_ssh + self.skipped_invalid + self.skipped_settings + self.skipped_templates
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum FolderKey {
    Group(String),
    Name(String),
}

#[derive(Clone, Debug)]
struct ImportFolder {
    key: FolderKey,
    name: String,
    parent: Option<FolderKey>,
}

#[derive(Clone, Debug)]
struct ImportProject {
    old_id: Option<String>,
    name: String,
    path: PathBuf,
    folder: Option<FolderKey>,
    tool: Option<Tool>,
    shell: Option<Tool>,
    args: String,
    startup_cmd: String,
    env: String,
}

#[derive(Clone, Debug)]
struct ImportTemplate {
    project: Option<String>,
    name: String,
    command: String,
    description: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    folders: Vec<ImportFolder>,
    projects: Vec<ImportProject>,
    templates: Vec<ImportTemplate>,
    skipped: Summary,
}

impl Plan {
    pub(crate) fn preview(&self, current: &Settings) -> Result<Summary, Issue> {
        self.apply(current).map(|(_, summary)| summary)
    }

    pub(crate) fn apply(&self, current: &Settings) -> Result<(Settings, Summary), Issue> {
        let mut merged = current.clone();
        let summary = self.merge_into(&mut merged);
        merged.validate().map_err(|_| Issue::Database)?;
        Ok((merged, summary))
    }

    fn merge_into(&self, settings: &mut Settings) -> Summary {
        let mut summary = self.skipped.clone();
        let mut folders = HashMap::new();
        for folder in &self.folders {
            let parent = folder
                .parent
                .as_ref()
                .and_then(|key| folders.get(key).copied());
            let existing = settings
                .folders
                .iter()
                .find(|item| item.parent == parent && item.name == folder.name)
                .map(|item| item.id);
            let id = if let Some(id) = existing {
                summary.folders_existing += 1;
                id
            } else {
                let id = settings.allocate();
                settings.folders.push(crate::model::Folder {
                    id,
                    name: folder.name.clone(),
                    parent,
                    collapsed: false,
                    icon: None,
                    color: None,
                });
                settings.order.push(id);
                summary.folders_added += 1;
                id
            };
            folders.insert(folder.key.clone(), id);
        }

        let mut projects = HashMap::new();
        for project in &self.projects {
            if let Some(existing) = settings
                .projects
                .iter()
                .find(|item| same_path(&item.path, &project.path))
            {
                if let Some(old_id) = project.old_id.as_ref() {
                    projects.insert(old_id.clone(), existing.id);
                }
                summary.projects_existing += 1;
                continue;
            }
            let parent = project
                .folder
                .as_ref()
                .and_then(|key| folders.get(key).copied());
            let shell = project.shell.filter(|shell| settings.shell_enabled(*shell));
            let shell_dropped = project.shell.is_some() && shell.is_none();
            if shell_dropped {
                summary.skipped_settings += 1;
            }
            let mut startup_cmd = project.startup_cmd.clone();
            if shell_dropped && !startup_cmd.is_empty() {
                summary.skipped_settings += 1;
                startup_cmd.clear();
            }
            let id = settings.allocate();
            settings.projects.push(Project {
                id,
                name: project.name.clone(),
                path: project.path.clone(),
                parent,
                icon: None,
                color: None,
                pinned: false,
                tool: project.tool,
                shell,
                ssh: None,
                proxy: Default::default(),
                args: project.args.clone(),
                startup_cmd,
                env: project.env.clone(),
                codex: None,
                claude: None,
            });
            if let Some(old_id) = project.old_id.as_ref() {
                projects.insert(old_id.clone(), id);
            }
            settings.order.push(id);
            summary.projects_added += 1;
        }

        for template in &self.templates {
            let project_id = match &template.project {
                Some(old) => match projects.get(old).copied() {
                    Some(id) => Some(id),
                    None => {
                        summary.skipped_templates += 1;
                        continue;
                    }
                },
                None => None,
            };
            if settings.templates.iter().any(|item| {
                item.project == project_id
                    && item.name == template.name
                    && item.command == template.command
            }) {
                summary.templates_existing += 1;
                continue;
            }
            let id = settings.allocate();
            settings.templates.push(Template {
                id,
                project: project_id,
                name: template.name.clone(),
                command: template.command.clone(),
                description: template.description.clone(),
            });
            summary.templates_added += 1;
        }
        summary
    }
}

pub(crate) fn load_plan(directory: &Path) -> Result<Plan, Issue> {
    validate_location(directory)?;
    let db_path = directory.join(DB_FILE);
    let metadata = local_drive_metadata(&db_path).ok_or(Issue::Location)?;
    if !metadata.is_file() || is_link(&fs::symlink_metadata(&db_path).map_err(|_| Issue::Location)?)
    {
        return Err(Issue::Location);
    }
    if metadata.len() > MAX_DB_BYTES {
        return Err(Issue::TooLarge);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sibling = db_path.as_os_str().to_owned();
        sibling.push(suffix);
        let path = PathBuf::from(sibling);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && !is_link(&meta) && local_path(&path) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(Issue::Location),
        }
    }
    let db = Connection::open_readonly(&db_path, MAX_SQLITE_LENGTH).map_err(|_| Issue::Database)?;
    let groups = read_table(
        &db,
        "groups",
        &["id", "name", "parent_id", "sort_order", "bound_path"],
    )
    .map_err(|_| Issue::Database)?;
    let projects = read_table(
        &db,
        "projects",
        &[
            "id",
            "name",
            "path",
            "path_mode",
            "group_id",
            "group_name",
            "sort_order",
            "cli_tool",
            "cli_args",
            "startup_cmd",
            "env_vars",
            "shell",
            "environment_type",
            "ssh_host_id",
            "remote_path",
        ],
    )
    .map_err(|_| Issue::Database)?;
    if !projects.has_required(&["id", "name", "path"]) {
        return Err(Issue::Database);
    }
    let templates = read_table(
        &db,
        "command_templates",
        &[
            "id",
            "project_id",
            "name",
            "command",
            "description",
            "sort_order",
        ],
    )
    .map_err(|_| Issue::Database)?;
    let mut plan = parse_plan(&groups, &projects, &templates);
    plan.skipped.limited |= groups.limited || projects.limited || templates.limited;
    Ok(plan)
}

fn validate_location(directory: &Path) -> Result<(), Issue> {
    let meta = local_drive_metadata(directory).ok_or(Issue::Location)?;
    if !meta.is_dir() || is_link(&fs::symlink_metadata(directory).map_err(|_| Issue::Location)?) {
        return Err(Issue::Location);
    }
    Ok(())
}

struct Table {
    columns: HashSet<String>,
    rows: Vec<Vec<String>>,
    limited: bool,
}

impl Table {
    fn has(&self, name: &str) -> bool {
        self.columns.contains(&name.to_ascii_lowercase())
    }

    fn has_required(&self, required: &[&str]) -> bool {
        required.iter().all(|name| self.has(name))
    }
}

fn read_table(connection: &Connection, table: &str, requested: &[&str]) -> io::Result<Table> {
    let pragma = CString::new(format!("PRAGMA table_info(\"{table}\")"))
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut columns = HashSet::new();
    connection.query(&pragma, None, &|| true, |row| {
        let name = row.text(1).to_ascii_lowercase();
        if !name.is_empty() {
            columns.insert(name);
        }
        Ok(true)
    })?;
    if columns.is_empty() {
        return Ok(Table {
            columns,
            rows: Vec::new(),
            limited: false,
        });
    }
    let expressions = requested
        .iter()
        .map(|name| {
            if columns.contains(*name) {
                format!("\"{name}\"")
            } else {
                "NULL".to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let query = CString::new(format!(
        "SELECT {expressions} FROM \"{table}\" LIMIT {}",
        MAX_ROWS + 1
    ))
    .map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut rows = Vec::new();
    connection.query(&query, None, &|| true, |row| {
        rows.push(
            (0..requested.len())
                .map(|index| row.text(index as i32))
                .collect(),
        );
        Ok(true)
    })?;
    let limited = rows.len() > MAX_ROWS;
    rows.truncate(MAX_ROWS);
    Ok(Table {
        columns,
        rows,
        limited,
    })
}

#[derive(Clone)]
struct RawGroup {
    id: String,
    name: String,
    parent: Option<String>,
    bound_path: String,
    sort: i64,
}

fn parse_plan(groups_table: &Table, projects_table: &Table, templates_table: &Table) -> Plan {
    let mut skipped = Summary::default();
    let mut raw_groups = HashMap::<String, RawGroup>::new();
    if groups_table.has_required(&["id", "name"]) {
        for row in &groups_table.rows {
            let id = row[0].trim();
            let name = row[1].trim();
            if id.is_empty() || raw_groups.contains_key(id) || !valid_folder_name(name) {
                skipped.skipped_invalid += 1;
                continue;
            }
            raw_groups.insert(
                id.to_owned(),
                RawGroup {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    parent: nonempty(&row[2]).map(str::to_owned),
                    bound_path: row[4].trim().to_owned(),
                    sort: row[3].parse().unwrap_or_default(),
                },
            );
        }
    }

    let mut folder_parents = HashMap::<String, Option<String>>::new();
    for group in raw_groups.values() {
        let requested = group
            .parent
            .as_ref()
            .filter(|parent| raw_groups.contains_key(*parent));
        let invalid_parent = group.parent.is_some() && requested.is_none()
            || requested.is_some_and(|parent| creates_cycle(&group.id, parent, &raw_groups));
        let parent = if invalid_parent {
            skipped.skipped_invalid += 1;
            None
        } else {
            requested.cloned()
        };
        folder_parents.insert(group.id.clone(), parent);
    }
    let depth = |id: &str| {
        let mut depth = 0;
        let mut current = Some(id.to_owned());
        let mut visited = HashSet::new();
        while let Some(id) = current {
            if !visited.insert(id.clone()) {
                break;
            }
            current = folder_parents.get(&id).cloned().flatten();
            depth += 1;
        }
        depth
    };
    let mut groups = raw_groups.values().cloned().collect::<Vec<_>>();
    groups.sort_by(|a, b| (depth(&a.id), a.sort, &a.name).cmp(&(depth(&b.id), b.sort, &b.name)));
    let mut folders = Vec::with_capacity(groups.len());
    let mut valid_group_ids = HashSet::new();
    let mut root_by_name = HashMap::<String, String>::new();
    for group in groups {
        let parent = folder_parents
            .get(&group.id)
            .cloned()
            .flatten()
            .map(FolderKey::Group);
        folders.push(ImportFolder {
            key: FolderKey::Group(group.id.clone()),
            name: group.name.clone(),
            parent,
        });
        valid_group_ids.insert(group.id.clone());
        if folder_parents.get(&group.id).is_some_and(Option::is_none) {
            root_by_name.entry(group.name).or_insert(group.id);
        }
    }

    let mut synthetic = BTreeMap::<String, FolderKey>::new();
    let mut project_rows = projects_table.rows.iter().collect::<Vec<_>>();
    project_rows.sort_by_key(|row| {
        (
            row[6].parse::<i64>().unwrap_or_default(),
            row[1].to_lowercase(),
        )
    });
    let mut projects = Vec::new();
    for row in project_rows {
        if is_ssh_project(row) {
            skipped.skipped_ssh += 1;
            continue;
        }
        let Some(name) = safe_name(&row[1]) else {
            skipped.skipped_invalid += 1;
            continue;
        };
        let group_id = nonempty(&row[4]);
        let group_name = nonempty(&row[5]);
        let path = effective_project_path(row, &raw_groups, group_id, group_name);
        let Some(path) = path.and_then(|path| normalize_project_path(&path)) else {
            skipped.skipped_invalid += 1;
            continue;
        };
        let folder = if let Some(id) = group_id.filter(|id| valid_group_ids.contains(*id)) {
            Some(FolderKey::Group(id.to_owned()))
        } else if let Some(group_name) = group_name {
            if let Some(id) = root_by_name.get(group_name) {
                Some(FolderKey::Group(id.clone()))
            } else if valid_folder_name(group_name) {
                let key = synthetic
                    .entry(group_name.to_owned())
                    .or_insert_with(|| FolderKey::Name(group_name.to_owned()))
                    .clone();
                Some(key)
            } else {
                None
            }
        } else {
            None
        };

        let had_cli = nonempty(&row[7]).is_some();
        let tool = import_tool(&row[7], ToolKind::Cli, &mut skipped);
        let had_shell = nonempty(&row[11]).is_some();
        let shell = import_tool(&row[11], ToolKind::Shell, &mut skipped);
        let local_shell = !had_cli && (!had_shell || shell.is_some());
        let args = filter_args(&row[8], tool.is_some(), &mut skipped);
        let startup_cmd = filter_startup(&row[9], local_shell, &mut skipped);
        let env = filter_env(&row[10], &mut skipped);
        projects.push(ImportProject {
            old_id: nonempty(&row[0]).map(str::to_owned),
            name,
            path,
            folder,
            tool,
            shell,
            args,
            startup_cmd,
            env,
        });
    }
    for (name, key) in synthetic {
        folders.push(ImportFolder {
            key,
            name,
            parent: None,
        });
    }

    let mut template_rows = templates_table.rows.iter().collect::<Vec<_>>();
    template_rows.sort_by_key(|row| {
        (
            row[5].parse::<i64>().unwrap_or_default(),
            row[2].to_lowercase(),
        )
    });
    let mut templates = Vec::new();
    for row in template_rows {
        let name = row[2].trim();
        let command = row[3].trim();
        let description = row[4].trim();
        let candidate = Template {
            id: 1,
            project: None,
            name: name.to_owned(),
            command: command.to_owned(),
            description: description.to_owned(),
        };
        if !candidate.valid() {
            skipped.skipped_invalid += 1;
            continue;
        }
        templates.push(ImportTemplate {
            project: nonempty(&row[1]).map(str::to_owned),
            name: name.to_owned(),
            command: command.to_owned(),
            description: description.to_owned(),
        });
    }

    Plan {
        folders,
        projects,
        templates,
        skipped,
    }
}

fn creates_cycle(target: &str, parent: &str, groups: &HashMap<String, RawGroup>) -> bool {
    let mut current = Some(parent);
    let mut visited = HashSet::new();
    while let Some(id) = current {
        if id == target {
            return true;
        }
        if !visited.insert(id.to_owned()) {
            return true;
        }
        current = groups.get(id).and_then(|group| group.parent.as_deref());
    }
    false
}

fn effective_project_path(
    row: &[String],
    groups: &HashMap<String, RawGroup>,
    group_id: Option<&str>,
    _group_name: Option<&str>,
) -> Option<String> {
    let raw = row[2].trim();
    if row[3].trim().eq_ignore_ascii_case("inherit")
        && let Some(group_id) = group_id
    {
        let mut current = Some(group_id);
        let mut visited = HashSet::new();
        while let Some(id) = current {
            if !visited.insert(id) {
                break;
            }
            let Some(group) = groups.get(id) else {
                break;
            };
            if !group.bound_path.is_empty() {
                return Some(group.bound_path.clone());
            }
            current = group.parent.as_deref();
        }
    }
    (!raw.is_empty()).then(|| raw.to_owned())
}

fn is_ssh_project(row: &[String]) -> bool {
    row[12].trim().eq_ignore_ascii_case("ssh")
        || !row[13].trim().is_empty()
        || (row[2].trim().is_empty() && !row[14].trim().is_empty())
}

fn valid_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

fn safe_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    (!name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control))
    .then(|| name.to_owned())
}

fn nonempty(raw: &str) -> Option<&str> {
    let value = raw.trim();
    (!value.is_empty()).then_some(value)
}

fn normalize_project_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() || raw.len() > 4096 {
        return None;
    }
    let path = strip_windows_verbatim(PathBuf::from(raw))?;
    if !local_path(&path) {
        return None;
    }
    let path = std::path::absolute(path)
        .ok()?
        .components()
        .collect::<PathBuf>();
    if !local_path(&path) || !local_drive_metadata(&path).is_some_and(|meta| meta.is_dir()) {
        return None;
    }
    Some(path)
}

fn strip_windows_verbatim(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        match components.next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(_) => Some(path),
                Prefix::VerbatimDisk(letter) => {
                    let mut cleaned = PathBuf::from(format!("{}:\\", letter as char));
                    for component in
                        components.skip_while(|part| matches!(part, Component::RootDir))
                    {
                        cleaned.push(component.as_os_str());
                    }
                    Some(cleaned)
                }
                _ => None,
            },
            _ => Some(path),
        }
    }
    #[cfg(not(windows))]
    {
        Some(path)
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right || cfg!(windows) && left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolKind {
    Cli,
    Shell,
}

fn import_tool(raw: &str, kind: ToolKind, skipped: &mut Summary) -> Option<Tool> {
    if raw.trim().is_empty() {
        return None;
    }
    match mapped_tool(raw, kind) {
        Ok((Some(tool), false)) => Some(tool),
        Ok(_) | Err(()) => {
            skipped.skipped_settings += 1;
            None
        }
    }
}

fn mapped_tool(raw: &str, kind: ToolKind) -> Result<(Option<Tool>, bool), ()> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok((None, false));
    }
    let (program, has_extra) = first_program(raw);
    let Some(name) = program_name(program) else {
        return Err(());
    };
    let tool = match (kind, name.as_str()) {
        (ToolKind::Cli, "claude" | "claude-code") => Some(Tool::Claude),
        (ToolKind::Cli, "code" | "codex") => Some(Tool::Codex),
        (ToolKind::Cli, "pi") => Some(Tool::Pi),
        (ToolKind::Cli, "agy" | "antigravity") => Some(Tool::Agy),
        (ToolKind::Cli, "grok" | "grok-build") => Some(Tool::Grok),
        (
            ToolKind::Cli,
            "deepseek-harness" | "deepseek-harness-tui" | "dsh-tui" | "dsh" | "dst",
        ) => Some(Tool::DeepSeek),
        (ToolKind::Cli, "opencode") => Some(Tool::OpenCode),
        (ToolKind::Cli, "kimi" | "kimi-code") => Some(Tool::Kimi),
        (ToolKind::Cli, "qwen") => Some(Tool::Qwen),
        (ToolKind::Cli, "gemini") => Some(Tool::Gemini),
        (ToolKind::Cli, "copilot") => Some(Tool::Copilot),
        (ToolKind::Cli, "cline") => Some(Tool::Cline),
        (ToolKind::Cli, "omp") => Some(Tool::Omp),
        (ToolKind::Cli, "zcode") => Some(Tool::ZCode),
        (ToolKind::Shell, "powershell") => Some(Tool::PowerShell),
        (ToolKind::Shell, "pwsh") => Some(Tool::Pwsh),
        (ToolKind::Shell, "cmd") => Some(Tool::Cmd),
        (ToolKind::Shell, "wsl") => Some(Tool::Wsl),
        (ToolKind::Shell, "git-bash" | "gitbash") => Some(Tool::GitBash),
        (ToolKind::Shell, "bash") => Some(Tool::Bash),
        (ToolKind::Shell, "zsh") => Some(Tool::Zsh),
        (ToolKind::Shell, "fish") => Some(Tool::Fish),
        (ToolKind::Shell, "sh") => Some(Tool::Sh),
        _ => return Err(()),
    };
    Ok((tool, has_extra))
}

fn first_program(raw: &str) -> (&str, bool) {
    let mut raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('&')
        && rest.starts_with(char::is_whitespace)
    {
        raw = rest.trim_start();
    }
    for quote in ['"', '\''] {
        if let Some(rest) = raw.strip_prefix(quote)
            && let Some(end) = rest.find(quote)
        {
            return (&rest[..end], !rest[end + 1..].trim().is_empty());
        }
    }
    let mut parts = raw.splitn(2, char::is_whitespace);
    let program = parts
        .next()
        .unwrap_or_default()
        .trim_matches(|ch| ch == '"' || ch == '\'');
    (
        program,
        parts.next().is_some_and(|tail| !tail.trim().is_empty()),
    )
}

fn program_name(program: &str) -> Option<String> {
    let base = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())?
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .to_ascii_lowercase();
    let base = ["exe", "cmd", "bat", "ps1", "sh"]
        .iter()
        .find_map(|ext| base.strip_suffix(&format!(".{ext}")).map(str::to_owned))
        .unwrap_or(base);
    (!base.is_empty()).then_some(base)
}

fn filter_args(raw: &str, has_cli: bool, skipped: &mut Summary) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if !has_cli || crate::terminal::validate_launch(raw, "", Language::English).is_err() {
        skipped.skipped_settings += 1;
        return String::new();
    }
    raw.to_owned()
}

fn filter_startup(raw: &str, local_shell: bool, skipped: &mut Summary) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if !local_shell || crate::terminal::startup::validate(raw, Language::English).is_err() {
        skipped.skipped_settings += 1;
        return String::new();
    }
    raw.to_owned()
}

fn filter_env(raw: &str, skipped: &mut Summary) -> String {
    let raw = raw.trim();
    if raw.is_empty() || raw == "{}" {
        return String::new();
    }
    let dropped = |skipped: &mut Summary| {
        skipped.skipped_settings += 1;
        String::new()
    };
    if raw.len() > MAX_OLD_ENV_BYTES {
        return dropped(skipped);
    }
    let Ok(serde_json::Value::Object(values)) = serde_json::from_str::<serde_json::Value>(raw)
    else {
        return dropped(skipped);
    };
    let mut safe = serde_json::Map::new();
    let mut seen = HashSet::new();
    let mut removed = false;
    for (key, value) in values {
        let Some(value) = value.as_str() else {
            removed = true;
            continue;
        };
        let upper = key.to_ascii_uppercase();
        if !seen.insert(upper) {
            removed = true;
            continue;
        }
        let single = serde_json::Map::from_iter([(
            key.clone(),
            serde_json::Value::String(value.to_owned()),
        )]);
        if crate::terminal::parse_env(
            &serde_json::Value::Object(single).to_string(),
            Language::English,
        )
        .is_ok()
        {
            safe.insert(key, serde_json::Value::String(value.to_owned()));
        } else {
            removed = true;
        }
    }
    if removed {
        skipped.skipped_settings += 1;
    }
    if safe.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&safe).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Folder;

    fn create_fixture(dir: &Path, sql: &str) -> PathBuf {
        let data = dir.join("old-data");
        fs::create_dir_all(&data).unwrap();
        crate::sqlite::execute_batch_for_test(&data.join(DB_FILE), sql).unwrap();
        data
    }

    fn full_schema() -> &'static str {
        "CREATE TABLE groups(id TEXT, name TEXT, parent_id TEXT, sort_order INTEGER, bound_path TEXT);
         CREATE TABLE projects(id TEXT, name TEXT, path TEXT, path_mode TEXT, group_id TEXT,
             group_name TEXT, sort_order INTEGER, cli_tool TEXT, cli_args TEXT, startup_cmd TEXT,
             env_vars TEXT, shell TEXT, environment_type TEXT, ssh_host_id TEXT, remote_path TEXT);
         CREATE TABLE command_templates(id TEXT, project_id TEXT, name TEXT, command TEXT,
             description TEXT, sort_order INTEGER);"
    }

    #[test]
    fn default_directory_matches_legacy_installed_location() {
        let home = Path::new(r"C:\Users\test");
        assert_eq!(
            default_directory_for_home(home),
            Path::new(r"C:\Users\test\.cli-manager")
        );
        assert_eq!(
            default_directory_for_home(Path::new("/home/test")),
            Path::new("/home/test/.cli-manager")
        );
    }

    #[test]
    fn imports_tree_templates_and_safe_launch_settings_idempotently() {
        let temp = tempfile::tempdir().unwrap();
        let bound = temp.path().join("bound");
        let project = bound.join("repo");
        let existing_path = temp.path().join("existing");
        for path in [&bound, &project, &existing_path] {
            fs::create_dir_all(path).unwrap();
        }
        let escaped = |path: &Path| path.to_string_lossy().replace('\'', "''");
        let sql = format!(
            "{}
             INSERT INTO groups VALUES ('root','工作','',0,'{}'),('child','子组','root',0,'');
             INSERT INTO projects VALUES
               ('p1','继承项目','ignored','inherit','child','',0,'claude','--safe','','{{\"SAFE\":\"yes\",\"OPENAI_API_KEY\":\"no\"}}','pwsh','local','',''),
               ('p2','已有项目','{}','custom','', '',0,'codex','--api-key=secret','echo no','{{}}','cmd','local','',''),
               ('p3','远端','','custom','', '',0,'codex','','','{{}}','','ssh','host','/remote');
             INSERT INTO command_templates VALUES
               ('t1','p1','构建','npm run build','',0),('t2','p3','远端命令','x','',1);",
            full_schema(),
            escaped(&bound),
            escaped(&existing_path)
        );
        let data = create_fixture(temp.path(), &sql);
        let before = fs::read(data.join(DB_FILE)).unwrap();
        let mut current = Settings::default();
        let existing_id = current.allocate();
        current.order.push(existing_id);
        current.projects.push(Project {
            id: existing_id,
            name: "已有".into(),
            path: existing_path,
            parent: None,
            icon: None,
            color: None,
            pinned: false,
            tool: Some(Tool::Codex),
            shell: None,
            ssh: None,
            proxy: Default::default(),
            args: String::new(),
            startup_cmd: String::new(),
            env: String::new(),
            codex: None,
            claude: None,
        });

        let plan = load_plan(&data).unwrap();
        let preview = plan.preview(&current).unwrap();
        assert_eq!(preview.folders_added, 2);
        assert_eq!(preview.projects_added, 1);
        assert_eq!(preview.projects_existing, 1);
        assert_eq!(preview.templates_added, 1);
        assert_eq!(preview.skipped_ssh, 1);
        assert_eq!(preview.skipped_templates, 1);
        assert!(preview.skipped_settings >= 3);

        let (merged, summary) = plan.apply(&current).unwrap();
        assert_eq!(summary.projects_added, 1);
        let imported = merged
            .projects
            .iter()
            .find(|p| p.name == "继承项目")
            .unwrap();
        assert_eq!(imported.path, bound);
        assert_eq!(imported.tool, Some(Tool::Claude));
        assert_eq!(imported.shell, Some(Tool::Pwsh));
        assert_eq!(imported.args, "--safe");
        assert!(imported.env.contains("SAFE"));
        assert!(!imported.env.contains("OPENAI"));
        let parent = merged.folder(imported.parent.unwrap()).unwrap();
        assert_eq!(parent.name, "子组");
        let root = merged.folder(parent.parent.unwrap()).unwrap();
        assert_eq!(root.name, "工作");
        let template = merged.templates.iter().find(|t| t.name == "构建").unwrap();
        assert_eq!(template.project, Some(imported.id));
        assert_eq!(fs::read(data.join(DB_FILE)).unwrap(), before);

        let (again, second) = plan.apply(&merged).unwrap();
        assert_eq!(second.projects_added, 0);
        assert_eq!(second.folders_added, 0);
        assert_eq!(second.templates_added, 0);
        assert_eq!(again.projects.len(), merged.projects.len());
        assert_eq!(again.templates.len(), merged.templates.len());
        assert_eq!(merged.history.len(), current.history.len());
    }

    #[test]
    fn accepts_old_columns_and_synthesizes_group_name_folder() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("legacy");
        fs::create_dir_all(&project).unwrap();
        let sql = format!(
            "CREATE TABLE projects(id TEXT, name TEXT, path TEXT, group_name TEXT,
                 sort_order INTEGER, cli_tool TEXT, startup_cmd TEXT, env_vars TEXT);
             INSERT INTO projects VALUES ('p','旧项目','{}','旧分组',0,'','echo ok','{{}}');",
            project.to_string_lossy().replace('\'', "''")
        );
        let data = create_fixture(temp.path(), &sql);
        let plan = load_plan(&data).unwrap();
        let (merged, summary) = plan.apply(&Settings::default()).unwrap();
        assert_eq!(summary.projects_added, 1);
        assert_eq!(summary.folders_added, 1);
        assert_eq!(merged.folders[0].name, "旧分组");
        assert_eq!(merged.projects[0].parent, Some(merged.folders[0].id));
        assert_eq!(merged.projects[0].startup_cmd, "echo ok");
    }

    #[test]
    fn maps_known_cli_aliases_and_drops_unsafe_launch_mappings() {
        assert!(matches!(
            mapped_tool("code", ToolKind::Cli),
            Ok((Some(Tool::Codex), false))
        ));
        assert!(matches!(
            mapped_tool("dst.exe", ToolKind::Cli),
            Ok((Some(Tool::DeepSeek), false))
        ));
        assert!(matches!(
            mapped_tool("& \"C:/Program Files/Antigravity/agy.exe\"", ToolKind::Cli),
            Ok((Some(Tool::Agy), false))
        ));
        assert!(matches!(
            mapped_tool("\"C:/Program Files/Claude/claude.cmd\"", ToolKind::Cli),
            Ok((Some(Tool::Claude), false))
        ));
        assert!(matches!(
            mapped_tool("codex --profile custom", ToolKind::Cli),
            Ok((Some(Tool::Codex), true))
        ));
        assert!(mapped_tool("custom-agent", ToolKind::Cli).is_err());
        assert!(matches!(
            mapped_tool("git-bash", ToolKind::Shell),
            Ok((Some(Tool::GitBash), false))
        ));

        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("legacy");
        fs::create_dir_all(&project).unwrap();
        let sql = format!(
            "CREATE TABLE projects(id TEXT, name TEXT, path TEXT, cli_tool TEXT, cli_args TEXT,
                 startup_cmd TEXT, env_vars TEXT, shell TEXT);
             INSERT INTO projects VALUES
               ('p','旧项目','{}','custom-agent','--flag','echo unsafe','{{}}','custom-shell');",
            project.to_string_lossy().replace('\'', "''")
        );
        let data = create_fixture(temp.path(), &sql);
        let (merged, summary) = load_plan(&data)
            .unwrap()
            .apply(&Settings::default())
            .unwrap();
        let imported = &merged.projects[0];
        assert!(imported.tool.is_none());
        assert!(imported.shell.is_none());
        assert!(imported.args.is_empty());
        assert!(imported.startup_cmd.is_empty());
        assert!(summary.skipped_settings >= 4);
    }

    #[test]
    fn rejects_bad_paths_and_corrupt_databases() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(load_plan(temp.path()).unwrap_err(), Issue::Location);
        let data = temp.path().join("bad");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join(DB_FILE), b"not sqlite").unwrap();
        assert_eq!(load_plan(&data).unwrap_err(), Issue::Database);
    }

    #[test]
    fn reuses_existing_folder_and_keeps_invalid_cycle_as_root() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("repo");
        fs::create_dir_all(&project).unwrap();
        let sql = format!(
            "{}
             INSERT INTO groups VALUES ('a','循环','b',0,''),('b','循环二','a',0,''),('c','根组','',0,'');
             INSERT INTO projects VALUES ('p','项目','{}','custom','b','',0,'','','','{{}}','','local','','');",
            full_schema(),
            project.to_string_lossy().replace('\'', "''")
        );
        let data = create_fixture(temp.path(), &sql);
        let mut current = Settings::default();
        let id = current.allocate();
        current.folders.push(Folder {
            id,
            name: "根组".into(),
            parent: None,
            collapsed: false,
            icon: None,
            color: None,
        });
        current.order.push(id);
        let (merged, summary) = load_plan(&data).unwrap().apply(&current).unwrap();
        assert_eq!(summary.folders_existing, 1);
        let imported = merged.projects.iter().find(|p| p.name == "项目").unwrap();
        assert!(merged.folder(imported.parent.unwrap()).is_some());
    }
}
