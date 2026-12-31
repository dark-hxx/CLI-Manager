//! 只读解析旧版 CLI-Manager 的 SQLite 数据，并生成可预览、可重复执行的工作区合并计划。
mod preferences;
mod providers;
mod ui;

pub(crate) use providers::{cc_provider, cc_rows};
pub(crate) use ui::State;

use crate::{
    files::is_link,
    local_fs::{local_drive_metadata, local_path},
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
const SETTINGS_FILE: &str = "settings.json";
const DEFAULT_DIR_NAME: &str = ".cli-manager";
const MAX_DB_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SETTINGS_BYTES: u64 = 4 * 1024 * 1024;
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

/// 只检查默认安装目录和数据库元数据，不打开数据库、不产生写入。
pub(crate) fn default_database() -> Option<PathBuf> {
    let directory = default_directory()?;
    let database = directory.join(DB_FILE);
    let dir_meta = local_drive_metadata(&directory)?;
    let db_meta = local_drive_metadata(&database)?;
    if !dir_meta.is_dir()
        || is_link(&fs::symlink_metadata(&directory).ok()?)
        || !db_meta.is_file()
        || is_link(&fs::symlink_metadata(&database).ok()?)
        || db_meta.len() > MAX_DB_BYTES
    {
        return None;
    }
    Some(directory)
}

fn default_directory_for_home(home: &Path) -> PathBuf {
    home.join(DEFAULT_DIR_NAME)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Summary {
    pub projects_added: usize,
    pub projects_existing: usize,
    pub paths_restored: usize,
    pub folders_added: usize,
    pub folders_existing: usize,
    pub templates_added: usize,
    pub templates_existing: usize,
    pub preferences_imported: bool,
    pub auto_naming: bool,
    pub prices_added: usize,
    pub prices_existing: usize,
    pub providers_added: usize,
    pub providers_existing: usize,
    pub keys_added: usize,
    pub ignored_added: usize,
    pub skipped_preferences: usize,
    pub skipped_providers: usize,
    pub settings_invalid: bool,
    pub skipped_ssh: usize,
    pub skipped_invalid: usize,
    /// 无法确定所属发行版的 WSL 项目。
    pub skipped_wsl: usize,
    pub skipped_settings: usize,
    pub skipped_templates: usize,
    pub limited: bool,
}

impl Summary {
    pub(crate) fn skipped_total(&self) -> usize {
        self.skipped_ssh
            + self.skipped_wsl
            + self.skipped_invalid
            + self.skipped_settings
            + self.skipped_templates
            + self.skipped_preferences
            + self.skipped_providers
            + usize::from(self.settings_invalid)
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
    icon: Option<String>,
    color: Option<u32>,
    collapsed: bool,
    sort: i64,
    row: usize,
}

#[derive(Clone, Debug)]
struct ImportProject {
    old_id: Option<String>,
    extra: ProjectExtras,
    name: String,
    path: PathBuf,
    folder: Option<FolderKey>,
    icon: Option<String>,
    color: Option<u32>,
    pinned: bool,
    tool: Option<Tool>,
    shell: Option<Tool>,
    args: String,
    startup_cmd: String,
    env: String,
    sort: i64,
    row: usize,
}

#[derive(Clone, Debug, Default)]
struct ImportAppearance {
    light: Option<bool>,
    follow_system: Option<bool>,
    light_palette: Option<usize>,
    dark_palette: Option<usize>,
    dense: Option<bool>,
    classic: Option<bool>,
    ui_size: Option<u8>,
    ui_face: Option<String>,
    sidebar_filter: Option<bool>,
    left_width: Option<u16>,
}

impl ImportAppearance {
    fn has_any(&self) -> bool {
        self.light.is_some()
            || self.follow_system.is_some()
            || self.light_palette.is_some()
            || self.dark_palette.is_some()
            || self.dense.is_some()
            || self.classic.is_some()
            || self.ui_size.is_some()
            || self.ui_face.is_some()
            || self.sidebar_filter.is_some()
            || self.left_width.is_some()
    }

    fn apply(&self, settings: &mut Settings) {
        if let Some(light) = self.light {
            settings.light = light;
        }
        if let Some(follow) = self.follow_system {
            settings.appearance.general.follow = follow;
        }
        settings
            .appearance
            .general
            .set_palettes(self.light_palette, self.dark_palette);
        if let Some(dense) = self.dense {
            settings.appearance.dense = dense;
        }
        if let Some(classic) = self.classic {
            settings.appearance.general.classic = classic;
        }
        if let Some(size) = self.ui_size.filter(|s| (11..=18).contains(s)) {
            settings.appearance.general.size = size;
        }
        if self.ui_face.is_some() {
            settings.appearance.general.set_face(self.ui_face.clone());
        }
        if let Some(filter) = self.sidebar_filter {
            settings.appearance.sidebar.filter = filter;
        }
        if let Some(width) = self.left_width {
            settings.left_width = width.clamp(crate::model::SIDEBAR_MIN, crate::model::SIDEBAR_MAX);
        }
    }
}

#[derive(Clone, Default)]
struct LegacyUiState {
    preferences: preferences::Preferences,
    collapsed_groups: HashSet<String>,
    pinned_projects: HashSet<String>,
    appearance: ImportAppearance,
}

#[derive(Clone, Debug)]
enum ImportNode {
    Folder(FolderKey),
    Project(usize),
}

#[derive(Clone, Debug)]
struct ImportTemplate {
    project: Option<String>,
    name: String,
    command: String,
    description: String,
}

#[derive(Clone, Debug, Default)]
struct ProjectExtras {
    custom_shell: Option<PathBuf>,
    proxy: crate::connections::ProjectProxy,
    bindings: Vec<(Tool, String)>,
}

#[derive(Clone, Default)]
pub(crate) struct Plan {
    preferences: preferences::Preferences,
    prices: Vec<Vec<String>>,
    providers: providers::Catalog,
    folders: Vec<ImportFolder>,
    projects: Vec<ImportProject>,
    nodes: Vec<ImportNode>,
    templates: Vec<ImportTemplate>,
    appearance: ImportAppearance,
    skipped: Summary,
}

impl Plan {
    fn match_projects(
        &self,
        settings: &Settings,
        folders: &HashMap<FolderKey, u64>,
    ) -> Vec<Option<u64>> {
        let mut matches = vec![None; self.projects.len()];
        let mut claimed = HashSet::new();
        let mut by_path = HashMap::<PathBuf, Vec<&Project>>::new();
        let key = |path: &Path| {
            let mut key = path.to_owned();
            if cfg!(windows) {
                key.as_mut_os_string().make_ascii_lowercase();
            }
            key
        };
        for item in settings.projects.iter().filter(|item| item.ssh.is_none()) {
            by_path.entry(key(&item.path)).or_default().push(item);
        }
        let mut counts = HashMap::new();
        for (i, project) in self.projects.iter().enumerate() {
            let path = key(&project.path);
            *counts.entry(path.clone()).or_insert(0) += 1;
            if let Some(old) = &project.old_id
                && let Some(items) = by_path.get(&path)
                && let Some(item) = items.iter().find(|p| {
                    settings.legacy_project_ids.get(&p.id) == Some(old) && !claimed.contains(&p.id)
                })
            {
                matches[i] = Some(item.id);
                claimed.insert(item.id);
            }
        }
        // 先按名称、分组和启动配置匹配，避免同名的另一条记录提前占用。
        for exact in [true, false] {
            for (i, project) in self.projects.iter().enumerate() {
                let path = key(&project.path);
                let Some(items) = by_path.get(&path) else {
                    continue;
                };
                if matches[i].is_some() {
                    continue;
                }
                let parent = project
                    .folder
                    .as_ref()
                    .and_then(|key| folders.get(key).copied());
                let found = items.iter().find(|p| {
                    if claimed.contains(&p.id) || settings.legacy_project_ids.contains_key(&p.id) {
                        return false;
                    }
                    if exact {
                        p.name == project.name
                            && p.parent == parent
                            && p.tool == project.tool
                            && p.shell == project.shell
                            && p.args == project.args
                            && p.env == project.env
                            && p.startup_cmd == project.startup_cmd
                    } else {
                        p.name == project.name && p.parent == parent && p.tool == project.tool
                            || counts[&path] == 1 && items.len() == 1 && p.tool == project.tool
                    }
                });
                if let Some(item) = found {
                    matches[i] = Some(item.id);
                    claimed.insert(item.id);
                }
            }
        }
        matches
    }

    fn has_preferences(&self) -> bool {
        self.appearance.has_any() || self.preferences.has_any() || self.providers.has_preferences()
    }

    fn apply(
        &self,
        current: &Settings,
        sync_preferences: bool,
    ) -> Result<(Settings, Summary), Issue> {
        let mut merged = current.clone();
        let summary = self.merge_into(&mut merged, sync_preferences);
        merged.validate().map_err(|_| Issue::Database)?;
        Ok((merged, summary))
    }

    fn merge_into(&self, settings: &mut Settings, sync_preferences: bool) -> Summary {
        let mut summary = self.skipped.clone();
        if sync_preferences && self.has_preferences() {
            self.appearance.apply(settings);
            self.preferences.apply(settings, &mut summary);
            summary.preferences_imported = true;
        }
        for row in &self.prices {
            match settings.pricing.merge_legacy_price(&row[0], &row[1..]) {
                Some(true) => summary.prices_added += 1,
                Some(false) => summary.prices_existing += 1,
                None => summary.skipped_invalid += 1,
            }
        }
        let provider_ids = self
            .providers
            .merge(settings, sync_preferences, &mut summary);
        if sync_preferences {
            self.preferences
                .import_naming(settings, &provider_ids, &mut summary);
        }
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
                    collapsed: folder.collapsed,
                    icon: folder.icon.clone(),
                    color: folder.color,
                });
                summary.folders_added += 1;
                id
            };
            folders.insert(folder.key.clone(), id);
        }

        let mut projects = HashMap::new();
        // 先按旧 ID、完整项目配置和路径匹配；同目录项目按名称分别认领，兼容早期漏导。
        let mut project_ids = self.match_projects(settings, &folders);
        for (index, project) in self.projects.iter().enumerate() {
            if let Some(id) = project_ids[index]
                && let Some(existing) = settings.project_mut(id)
                && existing.name == project.name
                && let Some(env) = restore_path(&existing.env, &project.env)
            {
                existing.env = env;
                summary.paths_restored += 1;
            }
            let parent = project
                .folder
                .as_ref()
                .and_then(|key| folders.get(key).copied());
            let shell = project
                .extra
                .custom_shell
                .as_deref()
                .and_then(|path| preferences::custom_tool(settings, path))
                .or(project.shell)
                .filter(|shell| settings.shell_enabled(*shell));
            if let Some(id) = project_ids[index] {
                summary.projects_existing += 1;
                if sync_preferences
                    && let Some(existing) = settings.project_mut(id)
                    && existing.name == project.name
                    && existing.parent == parent
                    && existing.tool == project.tool
                {
                    if existing.proxy == crate::connections::ProjectProxy::Follow {
                        existing.proxy = project.extra.proxy.clone();
                    }
                    if project.extra.custom_shell.is_some() && existing.shell.is_none() {
                        existing.shell = shell;
                    }
                }
                continue;
            }
            let shell_dropped = (project.shell.is_some() || project.extra.custom_shell.is_some())
                && shell.is_none();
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
                icon: project.icon.clone(),
                color: project.color,
                pinned: project.pinned,
                tool: project.tool,
                shell,
                ssh: None,
                proxy: project.extra.proxy.clone(),
                args: project.args.clone(),
                startup_cmd,
                env: project.env.clone(),
                codex: None,
                claude: None,
            });
            project_ids[index] = Some(id);
            summary.projects_added += 1;
        }
        for (project, id) in self.projects.iter().zip(&project_ids) {
            let Some(id) = *id else { continue };
            if let Some(old) = &project.old_id {
                projects.insert(old.clone(), id);
                settings.legacy_project_ids.insert(id, old.clone());
                if let Some(paths) = self.preferences.ignored[old].as_array() {
                    summary.ignored_added += settings.file_ignored.import_paths(id, paths);
                }
            }
            for (tool, key) in &project.extra.bindings {
                if settings
                    .project(id)
                    .is_some_and(|p| p.provider(*tool).is_some())
                {
                    continue;
                }
                if !provider_ids
                    .get(&(tool.command(), key.clone()))
                    .is_some_and(|provider| settings.bind(id, *tool, Some(*provider)))
                {
                    summary.skipped_providers += 1;
                }
            }
        }

        // 只把新节点按旧库的混排顺序追加。已有节点的位置是用户当前工作区的权威状态，不能因重复导入重排。
        for node in &self.nodes {
            let id = match node {
                ImportNode::Folder(key) => folders.get(key).copied(),
                ImportNode::Project(index) => project_ids.get(*index).copied().flatten(),
            };
            if let Some(id) = id
                && !settings.order.contains(&id)
            {
                settings.order.push(id);
            }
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
                category: String::new(),
                pinned: false,
            });
            summary.templates_added += 1;
        }
        summary
    }
}

fn open_db(db_path: &Path) -> Result<Connection, Issue> {
    let metadata = local_drive_metadata(db_path).ok_or(Issue::Location)?;
    if !metadata.is_file() || is_link(&fs::symlink_metadata(db_path).map_err(|_| Issue::Location)?)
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
    Connection::open_readonly(db_path, MAX_SQLITE_LENGTH).map_err(|_| Issue::Database)
}

pub(crate) fn load_plan(directory: &Path) -> Result<Plan, Issue> {
    validate_location(directory)?;
    let db = open_db(&directory.join(DB_FILE))?;
    let groups = read_table(
        &db,
        "groups",
        &[
            "id",
            "name",
            "parent_id",
            "sort_order",
            "bound_path",
            "icon",
            "color",
        ],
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
            "icon",
            "color",
            "proxy_config",
            "provider_overrides",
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
    let ui_state = read_legacy_settings(directory);
    let mut plan = parse_plan(&groups, &projects, &templates, &ui_state);
    plan.skipped.settings_invalid = ui_state.preferences.invalid;
    plan.preferences = ui_state.preferences;
    plan.providers = providers::load(directory, &mut plan.skipped);
    match read_table(
        &db,
        "model_prices",
        &[
            "model",
            "input_per_1m",
            "output_per_1m",
            "cache_read_per_1m",
            "cache_creation_per_1m",
        ],
    ) {
        Ok(prices) => {
            plan.skipped.limited |= prices.limited;
            plan.prices = prices.rows;
        }
        Err(_) => plan.skipped.skipped_invalid += 1,
    }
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
    icon: Option<String>,
    color: Option<u32>,
    sort: i64,
    row: usize,
}

fn parse_plan(
    groups_table: &Table,
    projects_table: &Table,
    templates_table: &Table,
    ui_state: &LegacyUiState,
) -> Plan {
    let mut skipped = Summary::default();
    let mut raw_groups = HashMap::<String, RawGroup>::new();
    if groups_table.has_required(&["id", "name"]) {
        for (row_index, row) in groups_table.rows.iter().enumerate() {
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
                    icon: import_node_icon(row.get(5).map(String::as_str).unwrap_or("")),
                    color: import_node_color(row.get(6).map(String::as_str).unwrap_or("")),
                    sort: row[3].parse().unwrap_or_default(),
                    row: row_index,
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
    groups.sort_by_key(|group| (depth(&group.id), group.sort, group.row));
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
            icon: group.icon,
            color: group.color,
            collapsed: ui_state.collapsed_groups.contains(&group.id),
            sort: group.sort,
            row: group.row,
        });
        valid_group_ids.insert(group.id.clone());
        if folder_parents.get(&group.id).is_some_and(Option::is_none) {
            root_by_name.entry(group.name).or_insert(group.id);
        }
    }

    let mut synthetic = BTreeMap::<String, FolderKey>::new();
    let mut project_rows = projects_table.rows.iter().enumerate().collect::<Vec<_>>();
    project_rows
        .sort_by_key(|(row_index, row)| (row[6].parse::<i64>().unwrap_or_default(), *row_index));
    let mut projects = Vec::new();
    let mut seen_ids = HashSet::new();
    for (row_index, row) in project_rows {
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
        let linux = path.as_deref().and_then(linux_path);
        let resolved = match &linux {
            Some(path) => wsl_project_path(path, crate::wsl::default_distro),
            None => path.and_then(|path| normalize_project_path(&path)),
        };
        let Some(path) = resolved else {
            if linux.is_some() {
                skipped.skipped_wsl += 1;
            } else {
                skipped.skipped_invalid += 1;
            }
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
        let custom_shell = ui_state.preferences.custom_path(&row[11]);
        let shell = if custom_shell.is_some() {
            None
        } else {
            import_tool(&row[11], ToolKind::Shell, &mut skipped)
        };
        let local_shell = !had_cli && (!had_shell || shell.is_some() || custom_shell.is_some());
        let mut extra = ProjectExtras {
            custom_shell,
            ..Default::default()
        };
        if let Some(raw) = nonempty(&row[17]).filter(|raw| *raw != "{}") {
            if let Some(proxy) = serde_json::from_str(raw)
                .ok()
                .as_ref()
                .and_then(crate::connections::ProjectProxy::from_legacy)
            {
                extra.proxy = proxy;
            } else {
                skipped.skipped_settings += 1;
            }
        }
        extra.bindings = providers::bindings(&row[18], &mut skipped);
        let args = filter_args(&row[8], tool.is_some(), &mut skipped);
        let startup_cmd = filter_startup(&row[9], local_shell, &mut skipped);
        let env = filter_env(&row[10], &mut skipped);
        let old_id = safe_name(&row[0]);
        if let Some(id) = &old_id
            && !seen_ids.insert(id.clone())
        {
            skipped.skipped_invalid += 1;
            continue;
        }
        let pinned = old_id
            .as_deref()
            .is_some_and(|id| ui_state.pinned_projects.contains(id));
        projects.push(ImportProject {
            old_id,
            extra,
            name,
            path,
            folder,
            icon: import_node_icon(row.get(15).map(String::as_str).unwrap_or("")),
            color: import_node_color(row.get(16).map(String::as_str).unwrap_or("")),
            pinned,
            tool,
            shell,
            args,
            startup_cmd,
            env,
            sort: row[6].parse().unwrap_or_default(),
            row: row_index,
        });
    }
    for (name, key) in synthetic {
        folders.push(ImportFolder {
            key,
            name,
            parent: None,
            icon: None,
            color: None,
            collapsed: false,
            sort: i64::MAX,
            row: usize::MAX,
        });
    }

    let mut nodes = folders
        .iter()
        .map(|folder| ImportNode::Folder(folder.key.clone()))
        .chain((0..projects.len()).map(ImportNode::Project))
        .collect::<Vec<_>>();
    let folder_by_key = folders
        .iter()
        .map(|folder| (&folder.key, folder))
        .collect::<HashMap<_, _>>();
    let depth = |key: Option<&FolderKey>| {
        let mut depth = 0;
        let mut current = key;
        let mut visited = HashSet::new();
        while let Some(key) = current {
            if !visited.insert(key) {
                break;
            }
            depth += 1;
            current = folder_by_key
                .get(key)
                .and_then(|folder| folder.parent.as_ref());
        }
        depth
    };
    nodes.sort_by_key(|node| match node {
        ImportNode::Folder(key) => folder_by_key
            .get(key)
            .map(|folder| {
                (
                    depth(folder.parent.as_ref()),
                    folder.sort,
                    folder.row,
                    0usize,
                )
            })
            .unwrap_or((0, 0, 0, 0)),
        ImportNode::Project(index) => projects
            .get(*index)
            .map(|project| (depth(project.folder.as_ref()), project.sort, project.row, 1))
            .unwrap_or((0, 0, 0, 1)),
    });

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
            category: String::new(),
            pinned: false,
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
        nodes,
        templates,
        appearance: ui_state.appearance.clone(),
        skipped,
        ..Default::default()
    }
}

/// 设置文件损坏不阻止项目恢复，预览单独提示。
fn read_legacy_settings(directory: &Path) -> LegacyUiState {
    let path = directory.join(SETTINGS_FILE);
    let Some(meta) = local_drive_metadata(&path) else {
        return if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
            LegacyUiState::default()
        } else {
            invalid_settings()
        };
    };
    if !meta.is_file()
        || fs::symlink_metadata(&path).is_ok_and(|raw| is_link(&raw))
        || meta.len() > MAX_SETTINGS_BYTES
    {
        return invalid_settings();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return invalid_settings();
    };
    parse_legacy_settings(&raw)
}

fn invalid_settings() -> LegacyUiState {
    let mut state = LegacyUiState::default();
    state.preferences.invalid = true;
    state
}

fn parse_legacy_settings(raw: &str) -> LegacyUiState {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return invalid_settings();
    };
    let mut state = LegacyUiState::default();
    if let Some(items) = map.get("collapsedGroupIds").and_then(|v| v.as_array()) {
        for item in items.iter().take(MAX_ROWS) {
            if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                state.collapsed_groups.insert(id.to_owned());
            }
        }
    }
    if let Some(items) = map.get("pinnedProjectIds").and_then(|v| v.as_array()) {
        for item in items.iter().take(MAX_ROWS) {
            if let Some(id) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                state.pinned_projects.insert(id.to_owned());
            }
        }
    }
    if let Some(theme) = map.get("theme").and_then(|v| v.as_str()) {
        match theme.trim().to_ascii_lowercase().as_str() {
            "light" => {
                state.appearance.light = Some(true);
                state.appearance.follow_system = Some(false);
            }
            "dark" => {
                state.appearance.light = Some(false);
                state.appearance.follow_system = Some(false);
            }
            "system" => {
                state.appearance.follow_system = Some(true);
            }
            _ => {}
        }
    }
    if let Some(slug) = map.get("lightThemePalette").and_then(|v| v.as_str()) {
        state.appearance.light_palette = map_light_palette(slug);
    }
    if let Some(slug) = map.get("darkThemePalette").and_then(|v| v.as_str()) {
        state.appearance.dark_palette = map_dark_palette(slug);
    }
    if let Some(density) = map.get("sidebarDensity").and_then(|v| v.as_str()) {
        match density.trim().to_ascii_lowercase().as_str() {
            "compact" => state.appearance.dense = Some(true),
            "comfortable" => state.appearance.dense = Some(false),
            _ => {}
        }
    }
    if let Some(icon_style) = map.get("settingsIconStyle").and_then(|v| v.as_str()) {
        match icon_style.trim().to_ascii_lowercase().as_str() {
            "classic" => state.appearance.classic = Some(true),
            "refined" => state.appearance.classic = Some(false),
            _ => {}
        }
    }
    if let Some(size) = map.get("uiFontSize").and_then(|v| v.as_u64())
        && (11..=18).contains(&size)
    {
        state.appearance.ui_size = Some(size as u8);
    }
    if let Some(stack) = map.get("uiFontFamily").and_then(|v| v.as_str()) {
        state.appearance.ui_face = extract_legacy_ui_font(stack);
    }
    if let Some(visible) = map
        .get("sidebarProjectFilterVisible")
        .and_then(|v| v.as_bool())
    {
        state.appearance.sidebar_filter = Some(visible);
    }
    if let Some(width) = map.get("sidebarWidth").and_then(|v| v.as_u64())
        && (u64::from(crate::model::SIDEBAR_MIN)..=u64::from(crate::model::SIDEBAR_MAX))
            .contains(&width)
    {
        state.appearance.left_width = Some(width as u16);
    }
    state.preferences = preferences::Preferences::read(map);
    state
}

fn map_light_palette(slug: &str) -> Option<usize> {
    match slug.trim().to_ascii_lowercase().as_str() {
        "code-daylight" => Some(0),
        "nord-snow" => Some(1),
        "rose-dawn" => Some(2),
        "warm-paper" => Some(3),
        "cream-green" => Some(4),
        "ink-red" => Some(5),
        "emerald-mist" => Some(6),
        "saas-analytics-dashboard" => Some(7),
        "apple-pure" => Some(8),
        "apple-mist" => Some(9),
        "apple-warm" => Some(10),
        "apple-mono" => Some(11),
        _ => None,
    }
}

fn map_dark_palette(slug: &str) -> Option<usize> {
    match slug.trim().to_ascii_lowercase().as_str() {
        "code-midnight" => Some(0),
        "nord-frost" => Some(1),
        "rose-moon" => Some(2),
        "night-indigo" => Some(3),
        "forest-night" => Some(4),
        "graphite-red" => Some(5),
        "investment-platform" => Some(6),
        "github-dark" => Some(7),
        "catppuccin-mocha" => Some(8),
        "terminal-green" => Some(9),
        "dracula-purple" => Some(10),
        "carbon-black" => Some(11),
        _ => None,
    }
}

fn extract_legacy_ui_font(stack: &str) -> Option<String> {
    let first = stack
        .split(',')
        .map(|part| part.trim().trim_matches(|ch| ch == '"' || ch == '\''))
        .find(|name| !name.is_empty())?;
    let lower = first.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "sans-serif"
            | "serif"
            | "monospace"
            | "system-ui"
            | "-apple-system"
            | "blinkmacsystemfont"
            | "segoe ui variable"
            | "segoe ui"
    ) {
        return None;
    }
    if first.len() <= 256 && !first.starts_with('@') && !first.chars().any(char::is_control) {
        Some(first.to_owned())
    } else {
        None
    }
}

fn import_node_color(raw: &str) -> Option<u32> {
    let value = raw.trim().to_ascii_lowercase();
    match value.as_str() {
        "p1" => Some(0xe76860),
        "p2" => Some(0xe39143),
        "p3" => Some(0xd7ad38),
        "p4" => Some(0x3cb37f),
        "p5" => Some(0x28aaa9),
        "p6" => Some(0x4794ed),
        "p7" | "p8" => Some(0x846fee),
        "p9" => Some(0xc666bc),
        "p10" => Some(0x7c8798),
        _ => value
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .filter(|&rgb| rgb <= 0xffffff),
    }
}

fn import_node_icon(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if crate::artwork::node_asset(value).is_some() || crate::tree::is_single_mark(value) {
        return Some(value.to_owned());
    }
    match value.to_ascii_lowercase().as_str() {
        "claude" => Some("claude-code".into()),
        "gemini" => Some("gemini-cli".into()),
        "deepseek" => Some("deepseek-harness".into()),
        "agy" => Some("antigravity".into()),
        _ => None,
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

/// 旧版允许把发行版内的目录直接写成 Linux 路径。
fn linux_path(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches('"');
    (cfg!(windows) && raw.starts_with('/') && !raw.starts_with("//")).then(|| raw.to_owned())
}

/// 旧版在默认发行版中打开 Linux 路径。这里写明发行版，以后更改默认值也不会换环境。
fn wsl_project_path(raw: &str, distro: impl FnOnce() -> Option<String>) -> Option<PathBuf> {
    let name = distro()?;
    match crate::wsl::mounts::windows(Some(&name), raw) {
        Some(path) => normalize_project_path(path.to_str()?),
        None => crate::wsl::to_unc(&name, raw),
    }
}

fn normalize_project_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() || raw.len() > 4096 {
        return None;
    }
    // 不为预览逐个启动发行版；目录在打开终端时于发行版内核对，失败会说明原因。
    if let Some((distro, dir)) = crate::wsl::unc(Path::new(raw)) {
        return crate::wsl::to_unc(&distro, &dir);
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

/// 早期导入会丢弃 PATH。只补缺失的这一项，不覆盖用户现有的值。
fn restore_path(current: &str, legacy: &str) -> Option<String> {
    let parse = |raw: &str| -> Option<serde_json::Map<String, serde_json::Value>> {
        if raw.trim().is_empty() {
            return Some(Default::default());
        }
        serde_json::from_str(raw).ok()
    };
    let (key, value) = parse(legacy)?
        .into_iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))?;
    let mut env = parse(current)?;
    if env.keys().any(|key| key.eq_ignore_ascii_case("PATH")) {
        return None;
    }
    env.insert(key, value);
    let env = serde_json::to_string(&env).ok()?;
    crate::terminal::parse_env(&env, Language::English).ok()?;
    Some(env)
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
mod migration_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Folder;

    pub(super) fn create_fixture(dir: &Path, sql: &str) -> PathBuf {
        let data = dir.join("old-data");
        fs::create_dir_all(&data).unwrap();
        crate::sqlite::execute_batch_for_test(&data.join(DB_FILE), sql).unwrap();
        data
    }

    pub(super) fn full_schema() -> &'static str {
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

    #[cfg(windows)]
    #[test]
    fn wsl_projects_keep_their_distribution() {
        let inside = r"\\wsl.localhost\Debian\srv\app";
        for raw in [
            inside,
            r"\\wsl$\Debian\srv\app",
            r"\\?\UNC\wsl$\Debian\srv\app\",
        ] {
            assert_eq!(normalize_project_path(raw), Some(inside.into()), "{raw}");
        }
        assert_eq!(normalize_project_path(r"\\server\share\app"), None);
        let raw = linux_path(" \"/srv/app\" ").unwrap();
        assert_eq!(
            wsl_project_path(&raw, || Some("Debian".into())),
            Some(inside.into())
        );
        assert_eq!(wsl_project_path(&raw, || None), None);
        assert!(linux_path("//server/share").is_none() && linux_path(r"D:\a").is_none());
        // 导入预览不启动发行版。没有挂载证据时保留为发行版路径。
        assert_eq!(
            wsl_project_path("/mnt/c/Windows", || Some("Unprobed".into())),
            crate::wsl::to_unc("Unprobed", "/mnt/c/Windows")
        );
        crate::wsl::mounts::fixture();
        assert_eq!(
            wsl_project_path("/mnt/c/cli-manager-missing-folder", || Some(
                "Debian".into()
            )),
            None
        );
        assert!(wsl_project_path("/mnt/c/Windows", || Some("Debian".into())).is_some());
    }

    #[test]
    fn preserves_mixed_legacy_order_and_existing_positions() {
        let mut current = Settings::default();
        let existing = current.allocate();
        current.projects.push(Project {
            id: existing,
            name: "当前项目".into(),
            path: PathBuf::from(r"C:\current"),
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
        current.order.push(existing);
        let folder = FolderKey::Group("folder".into());
        let plan = Plan {
            folders: vec![ImportFolder {
                key: folder.clone(),
                name: "旧目录".into(),
                parent: None,
                icon: None,
                color: None,
                collapsed: false,
                sort: 0,
                row: 0,
            }],
            projects: vec![
                ImportProject {
                    old_id: Some("first".into()),
                    extra: Default::default(),
                    name: "第一".into(),
                    path: PathBuf::from(r"C:\first"),
                    folder: Some(folder.clone()),
                    icon: None,
                    color: None,
                    pinned: false,
                    tool: None,
                    shell: None,
                    args: String::new(),
                    startup_cmd: String::new(),
                    env: String::new(),
                    sort: 1,
                    row: 0,
                },
                ImportProject {
                    old_id: Some("second".into()),
                    extra: Default::default(),
                    name: "第二".into(),
                    path: PathBuf::from(r"C:\second"),
                    folder: None,
                    icon: None,
                    color: None,
                    pinned: false,
                    tool: None,
                    shell: None,
                    args: String::new(),
                    startup_cmd: String::new(),
                    env: String::new(),
                    sort: 1,
                    row: 1,
                },
            ],
            nodes: vec![
                ImportNode::Folder(folder),
                ImportNode::Project(0),
                ImportNode::Project(1),
            ],
            templates: vec![],
            appearance: ImportAppearance::default(),
            skipped: Summary::default(),
            ..Default::default()
        };
        let (merged, summary) = plan.apply(&current, true).unwrap();
        assert_eq!(summary.projects_added, 2);
        assert_eq!(merged.order[0], existing);
        let names: Vec<_> = merged
            .order
            .iter()
            .skip(1)
            .map(|id| {
                merged
                    .folder(*id)
                    .map(|folder| folder.name.as_str())
                    .or_else(|| merged.project(*id).map(|project| project.name.as_str()))
                    .unwrap()
            })
            .collect();
        assert_eq!(names, ["旧目录", "第一", "第二"]);
        let (again, second) = plan.apply(&merged, true).unwrap();
        assert_eq!(second.projects_added, 0);
        assert_eq!(second.folders_added, 0);
        assert_eq!(again.order, merged.order);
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
               ('p1','继承项目','ignored','inherit','child','',0,'claude','--safe','','{{\"SAFE\":\"yes\",\"PATH\":\"tools;${{env:PATH}}\",\"OPENAI_API_KEY\":\"no\"}}','pwsh','local','',''),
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
        let (_, preview) = plan.apply(&current, true).unwrap();
        assert_eq!(preview.folders_added, 2);
        assert_eq!(preview.projects_added, 1);
        assert_eq!(preview.projects_existing, 1);
        assert_eq!(preview.templates_added, 1);
        assert_eq!(preview.skipped_ssh, 1);
        assert_eq!(preview.skipped_templates, 1);
        assert!(preview.skipped_settings >= 3);

        let (merged, summary) = plan.apply(&current, true).unwrap();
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
        assert!(imported.env.contains("tools;${env:PATH}"));
        assert!(!imported.env.contains("OPENAI"));
        let parent = merged.folder(imported.parent.unwrap()).unwrap();
        assert_eq!(parent.name, "子组");
        let root = merged.folder(parent.parent.unwrap()).unwrap();
        assert_eq!(root.name, "工作");
        let template = merged.templates.iter().find(|t| t.name == "构建").unwrap();
        assert_eq!(template.project, Some(imported.id));
        assert_eq!(fs::read(data.join(DB_FILE)).unwrap(), before);

        let (again, second) = plan.apply(&merged, true).unwrap();
        assert_eq!(second.projects_added, 0);
        assert_eq!(second.folders_added, 0);
        assert_eq!(second.templates_added, 0);
        assert_eq!(again.projects.len(), merged.projects.len());
        assert_eq!(again.templates.len(), merged.templates.len());
    }

    #[test]
    fn shared_directory_projects_stay_separate_and_recover_missing_path() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("shared");
        fs::create_dir_all(&project).unwrap();
        let dir = project.to_string_lossy().replace('\'', "''");
        let sql = format!(
            "{}
             INSERT INTO projects VALUES
               ('a','energy','{dir}','custom','','',0,'','','','{{\"DEMO\":\"1\",\"PATH\":\"energy-bin\"}}','','local','',''),
               ('b','message','{dir}','custom','','',1,'','','','{{\"PATH\":\"message-bin\"}}','','local','',''),
               ('c','plain','{dir}','custom','','',2,'','','','{{}}','','local','','');",
            full_schema()
        );
        let plan = load_plan(&create_fixture(temp.path(), &sql)).unwrap();
        let (mut merged, first) = plan.apply(&Settings::default(), true).unwrap();
        assert_eq!((first.projects_added, first.paths_restored), (3, 0));

        // 模拟早期导入结果：PATH 已丢失，其中一项又被用户改过。
        merged.projects[0].env = r#"{"DEMO":"edited"}"#.into();
        merged.projects[1].env = r#"{"Path":"mine"}"#.into();
        let (fixed, second) = plan.apply(&merged, true).unwrap();
        assert_eq!((second.projects_added, second.projects_existing), (0, 3));
        assert_eq!(second.paths_restored, 1);
        let env: serde_json::Value = serde_json::from_str(&fixed.projects[0].env).unwrap();
        assert_eq!(
            env,
            serde_json::json!({"DEMO": "edited", "PATH": "energy-bin"})
        );
        assert_eq!(fixed.projects[1].env, r#"{"Path":"mine"}"#);
        assert_eq!(fixed.projects[2].env, merged.projects[2].env);
        assert_eq!(plan.apply(&fixed, true).unwrap().1.paths_restored, 0);

        // 改过名的同目录项目不猜测对应关系。
        merged.projects[0].name = "renamed".into();
        assert_eq!(plan.apply(&merged, true).unwrap().1.paths_restored, 0);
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
        let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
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
            .apply(&Settings::default(), true)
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
        assert!(matches!(load_plan(temp.path()), Err(Issue::Location)));
        let data = temp.path().join("bad");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join(DB_FILE), b"not sqlite").unwrap();
        assert!(matches!(load_plan(&data), Err(Issue::Database)));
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
        let (merged, summary) = load_plan(&data).unwrap().apply(&current, true).unwrap();
        assert_eq!(summary.folders_existing, 1);
        let imported = merged.projects.iter().find(|p| p.name == "项目").unwrap();
        assert!(merged.folder(imported.parent.unwrap()).is_some());
    }

    #[test]
    fn imports_node_appearance_collapse_pin_and_ui_settings() {
        let temp = tempfile::tempdir().unwrap();
        let repo_a = temp.path().join("repo-a");
        let repo_b = temp.path().join("repo-b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        let sql = format!(
            "CREATE TABLE groups(id TEXT, name TEXT, parent_id TEXT, sort_order INTEGER, bound_path TEXT, icon TEXT, color TEXT);
             CREATE TABLE projects(id TEXT, name TEXT, path TEXT, path_mode TEXT, group_id TEXT,
                 group_name TEXT, sort_order INTEGER, cli_tool TEXT, cli_args TEXT, startup_cmd TEXT,
                 env_vars TEXT, shell TEXT, environment_type TEXT, ssh_host_id TEXT, remote_path TEXT,
                 icon TEXT, color TEXT);
             CREATE TABLE command_templates(id TEXT, project_id TEXT, name TEXT, command TEXT,
                 description TEXT, sort_order INTEGER);
             INSERT INTO groups VALUES
               ('g1','cnas-agent','',0,'','','p1'),
               ('g2','tavlo','',1,'','🚀','p10');
             INSERT INTO projects VALUES
               ('p1','项目A','{}','custom','g1','',0,'claude','','','{{}}','','local','','','claude-code','#3cb37f'),
               ('p2','项目B','{}','custom','g2','',1,'codex','','','{{}}','','local','','','invalid-icon','bad');",
            repo_a.to_string_lossy().replace('\'', "''"),
            repo_b.to_string_lossy().replace('\'', "''"),
        );
        let data = create_fixture(temp.path(), &sql);
        fs::write(
            data.join(SETTINGS_FILE),
            r#"{
                "collapsedGroupIds": ["g1"],
                "pinnedProjectIds": ["p1"],
                "theme": "light",
                "lightThemePalette": "apple-pure",
                "darkThemePalette": "github-dark",
                "sidebarDensity": "compact",
                "settingsIconStyle": "classic",
                "uiFontSize": 13,
                "uiFontFamily": "\"Microsoft YaHei UI\", \"Segoe UI\", sans-serif",
                "sidebarProjectFilterVisible": true,
                "sidebarWidth": 264
            }"#,
        )
        .unwrap();

        let plan = load_plan(&data).unwrap();
        let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
        assert!(summary.preferences_imported);
        let g1 = merged
            .folders
            .iter()
            .find(|f| f.name == "cnas-agent")
            .unwrap();
        let g2 = merged.folders.iter().find(|f| f.name == "tavlo").unwrap();
        assert_eq!(g1.color, Some(0xe76860));
        assert!(g1.collapsed);
        assert_eq!(g2.color, Some(0x7c8798));
        assert_eq!(g2.icon.as_deref(), Some("🚀"));
        assert!(!g2.collapsed);

        let p1 = merged.projects.iter().find(|p| p.name == "项目A").unwrap();
        let p2 = merged.projects.iter().find(|p| p.name == "项目B").unwrap();
        assert!(p1.pinned);
        assert_eq!(p1.icon.as_deref(), Some("claude-code"));
        assert_eq!(p1.color, Some(0x3cb37f));
        assert!(!p2.pinned);
        assert_eq!(p2.icon, None);
        assert_eq!(p2.color, None);

        assert!(merged.light);
        assert!(!merged.appearance.general.follow);
        assert_eq!(merged.appearance.general.palettes(), (8, 7));
        assert!(merged.appearance.dense);
        assert!(merged.appearance.general.classic);
        assert_eq!(merged.appearance.general.size, 13);
        assert_eq!(
            merged.appearance.general.face.as_deref(),
            Some("Microsoft YaHei UI")
        );
        assert!(merged.appearance.sidebar.filter);
        assert_eq!(merged.left_width, 264);

        // 选择保留当前偏好后，仍然补入缺少的项目。
        let mut custom = Settings::default();
        custom.appearance.general.size = 15;
        let existing = custom.allocate();
        custom.order.push(existing);
        custom.projects.push(Project {
            id: existing,
            name: "现有".into(),
            path: repo_a.clone(),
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
        let before_size = custom.appearance.general.size;
        let (merged_non_empty, non_empty_summary) = plan.apply(&custom, false).unwrap();
        assert!(!non_empty_summary.preferences_imported);
        assert_eq!(merged_non_empty.appearance.general.size, before_size);
    }

    #[test]
    fn ignores_corrupt_legacy_settings_json() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let sql = format!(
            "{}
             INSERT INTO projects VALUES ('p1','项目','{}','custom','','',0,'','','','{{}}','','local','','');",
            full_schema(),
            repo.to_string_lossy().replace('\'', "''")
        );
        let data = create_fixture(temp.path(), &sql);
        fs::write(data.join(SETTINGS_FILE), "{ broken json").unwrap();
        let plan = load_plan(&data).unwrap();
        let (merged, summary) = plan.apply(&Settings::default(), true).unwrap();
        assert_eq!(summary.projects_added, 1);
        assert!(!summary.preferences_imported);
        assert!(summary.settings_invalid);
        assert_eq!(merged.projects.len(), 1);
    }
}
