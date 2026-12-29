use super::*;
use crate::{
    model::Provider,
    provider::{ClaudeRole, Managed},
};
use serde_json::Value;

pub(super) type Ids = HashMap<(&'static str, String), u64>;

pub(crate) struct SwitchRows {
    pub providers: Vec<Vec<String>>,
    pub keys: Vec<Vec<String>>,
    pub settings: Vec<Vec<String>>,
}

/// CC Switch 与旧版目录共享同一原生配置结构，但不读取项目、偏好或 Home。
pub(crate) fn cc_rows(path: &Path) -> io::Result<SwitchRows> {
    let invalid = io::ErrorKind::InvalidData;
    let db = open_db(path).map_err(|_| invalid)?;
    db.query(c"PRAGMA trusted_schema=OFF", None, &|| true, |_| Ok(true))?;
    db.query(c"BEGIN", None, &|| true, |_| Ok(true))?;
    let mut has_settings = false;
    // 不接受同名视图或虚拟表；所有表在同一个只读事务内取样，包括 WAL。
    db.query(
        c"SELECT type, sql, lower(name) FROM sqlite_master WHERE lower(name) IN ('providers','provider_api_keys','settings')",
        None,
        &|| true,
        |r| {
            if r.text(0) != "table" || !r.text(1).to_ascii_lowercase().starts_with("create table ") {
                return Err(invalid.into());
            }
            has_settings |= r.text(2) == "settings";
            Ok(true)
        },
    )?;
    let mut settings = Vec::new();
    if has_settings {
        db.query(
            c"SELECT key, value FROM settings WHERE key IN ('common_config_codex','common_config_claude','common_config_claude-code')",
            None, &|| true, |row| {
                if settings.len() == 3 {
                    return Err(invalid.into());
                }
                settings.push(vec![row.text(0), row.text(1)]);
                Ok(true)
            }
        )?;
    }
    let mut budget = 32 * 1024 * 1024;
    let mut table =
        |name: &str, fields: &[&str], required: &[&str]| -> io::Result<Vec<Vec<String>>> {
            let data = read_table(&db, name, fields)?;
            if data.limited
                || (!data.columns.is_empty() || name == "providers") && !data.has_required(required)
            {
                return Err(invalid.into());
            }
            let bytes = data.rows.iter().flatten().map(String::len).sum::<usize>();
            if bytes > budget {
                return Err(invalid.into());
            }
            budget -= bytes;
            Ok(data.rows)
        };
    Ok(SwitchRows {
        providers: table(
            "providers",
            &[
                "id",
                "app_type",
                "name",
                "settings_config",
                "website_url",
                "category",
                "notes",
                "meta",
                "sort_index",
            ],
            &["id", "app_type", "name", "settings_config"],
        )?,
        keys: table(
            "provider_api_keys",
            &[
                "provider_id",
                "app_type",
                "label",
                "api_key",
                "enabled",
                "is_active",
                "sort_index",
            ],
            &["provider_id", "app_type", "api_key"],
        )?,
        settings,
    })
}

/// 仅转换已拆出凭据的文档；选中项由 CC Switch 导入流程单独加密。
pub(crate) fn cc_provider(row: &[String]) -> Option<(Provider, bool)> {
    if row.len() != 9 {
        return None;
    }
    let entry = parse_entry(row, &[], &mut Summary::default())?;
    Some((entry.provider, entry.enabled))
}

#[derive(Clone, Default)]
pub(super) struct Catalog {
    entries: Vec<Entry>,
    common: Vec<(Tool, String)>,
    home: Option<PathBuf>,
}

#[derive(Clone)]
struct Entry {
    source: String,
    provider: Provider,
    enabled: bool,
}

pub(super) fn bindings(raw: &str, summary: &mut Summary) -> Vec<(Tool, String)> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        summary.skipped_providers += 1;
        return Vec::new();
    };
    let mut refs = Vec::new();
    for tool in [Tool::Codex, Tool::Claude] {
        let key = tool.command();
        let entry = if root["appType"] == key {
            &root
        } else {
            &root[key]
        };
        if entry.is_null() || entry.as_object().is_some_and(|m| m.is_empty()) {
            continue;
        }
        if entry["schemaVersion"] == 2
            && entry["source"] == "cli-manager"
            && entry["appType"] == key
            && let Some(id) = entry["providerId"].as_str().and_then(nonempty)
        {
            refs.push((tool, id.into()));
        } else {
            summary.skipped_providers += 1;
        }
    }
    refs
}

pub(super) fn load(directory: &Path, summary: &mut Summary) -> Catalog {
    let path = directory.join("providers.db");
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Catalog::default();
    }
    let result =
        open_db(&path).and_then(|db| read_catalog(&db, summary).map_err(|_| Issue::Database));
    result.unwrap_or_else(|_| {
        summary.skipped_providers += 1;
        Catalog::default()
    })
}

fn read_catalog(db: &Connection, summary: &mut Summary) -> io::Result<Catalog> {
    let mut catalog = Catalog::default();
    let mut providers = read_table(
        db,
        "providers",
        &[
            "id",
            "app_type",
            "name",
            "settings_config",
            "website_url",
            "category",
            "notes",
            "meta",
            "sort_index",
        ],
    )?;
    if !providers.has_required(&["id", "app_type", "name", "settings_config"]) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut keys = read_table(
        db,
        "provider_api_keys",
        &[
            "provider_id",
            "app_type",
            "label",
            "api_key",
            "enabled",
            "is_active",
            "sort_index",
        ],
    )?;
    summary.limited |= providers.limited || keys.limited;
    providers
        .rows
        .sort_by_key(|row| row[8].parse::<i64>().unwrap_or_default());
    keys.rows
        .sort_by_key(|row| row[6].parse::<i64>().unwrap_or_default());
    let mut pools = HashMap::<(String, String), Vec<Vec<String>>>::new();
    for row in keys.rows {
        pools
            .entry((row[0].clone(), row[1].clone()))
            .or_default()
            .push(row);
    }
    for row in providers.rows {
        let pool = pools
            .remove(&(row[0].clone(), row[1].clone()))
            .unwrap_or_default();
        if let Some(entry) = parse_entry(&row, &pool, summary) {
            catalog.entries.push(entry);
        } else {
            summary.skipped_providers += 1;
        }
    }
    for row in read_table(db, "settings", &["key", "value"])?.rows {
        let tool = match row[0].as_str() {
            "common_config_codex" => Tool::Codex,
            "common_config_claude" => Tool::Claude,
            _ => continue,
        };
        if let Some(value) = nonempty(&row[1]) {
            catalog.common.push((tool, value.to_owned()));
        }
    }
    for row in read_table(
        db,
        "provider_home_preferences",
        &["environment_kind", "mode", "home_path"],
    )?
    .rows
    {
        if row[0] == "local" && row[1] == "manual" {
            catalog.home =
                normalize_project_path(&row[2]).filter(|p| crate::model::cli_home::valid_parent(p));
            if catalog.home.is_none() {
                summary.skipped_providers += 1;
            }
        }
    }
    Ok(catalog)
}

fn parse_entry(row: &[String], pool: &[Vec<String>], summary: &mut Summary) -> Option<Entry> {
    let tool = match row[1].as_str() {
        "codex" => Tool::Codex,
        "claude" => Tool::Claude,
        _ => return None,
    };
    let mut config: Value = serde_json::from_str(&row[3]).ok()?;
    if !config.is_object() {
        return None;
    }
    let meta: Value = serde_json::from_str(&row[7]).unwrap_or_default();
    let protocol = config["api_format"].as_str().unwrap_or_default();
    let mut managed = Managed::new(tool);
    managed.use_common = meta["commonConfigEnabled"] != false;
    managed.website = row[4].clone();
    managed.category = row[5].clone();
    managed.notes = row[6].clone();
    let fallback;
    if tool == Tool::Claude {
        if !matches!(protocol, "" | "anthropic" | "anthropic_messages") {
            return None;
        }
        managed.full_url = meta["claudeIsFullUrl"] == true;
        if let Some(env) = config["env"].as_object_mut() {
            let token = env.remove("ANTHROPIC_AUTH_TOKEN").unwrap_or_default();
            let key = env.remove("ANTHROPIC_API_KEY").unwrap_or_default();
            managed.claude_token = token.as_str().and_then(nonempty).is_some() || key.is_null();
            fallback = if managed.claude_token { token } else { key };
            for role in ClaudeRole::ALL {
                for name in std::iter::once(role.key().to_string()).chain(role.label_key()) {
                    if let Some(Value::String(value)) = env.remove(&name)
                        && !value.is_empty()
                    {
                        managed.claude_roles.insert(name, value);
                    }
                }
            }
        } else {
            fallback = Value::Null;
        }
        managed.base_url = config["env"]["ANTHROPIC_BASE_URL"]
            .as_str()
            .or_else(|| config["base_url"].as_str())
            .unwrap_or_default()
            .trim()
            .into();
        managed.model = config["env"]["ANTHROPIC_MODEL"]
            .as_str()
            .or_else(|| config["model"].as_str())
            .unwrap_or_default()
            .trim()
            .into();
        if let Some(obj) = config.as_object_mut() {
            obj.remove("api_format");
        }
        managed.document = serde_json::to_string_pretty(&config).ok()?;
    } else {
        if !matches!(protocol, "" | "responses" | "openai_responses") {
            return None;
        }
        let auth = match &config["auth"] {
            Value::String(raw) => serde_json::from_str(raw).ok()?,
            value => value.clone(),
        };
        fallback = auth["OPENAI_API_KEY"].clone();
        managed.document = config["config"].as_str().unwrap_or_default().into();
        let doc: Value = toml::from_str(&managed.document).unwrap_or_default();
        let tables = doc["model_providers"].as_object();
        let selected = doc["model_provider"]
            .as_str()
            .and_then(|id| tables?.get(id))
            .or_else(|| tables.filter(|m| m.len() == 1)?.values().next());
        managed.base_url = config["base_url"]
            .as_str()
            .or_else(|| selected?["base_url"].as_str())
            .unwrap_or_default()
            .trim()
            .into();
        managed.model = config["model"]
            .as_str()
            .or_else(|| doc["model"].as_str())
            .unwrap_or_default()
            .trim()
            .into();
    }
    if pool.is_empty() {
        if let Some(raw) = fallback.as_str().and_then(nonempty)
            && !managed.import_key(tool, "Key 1", raw, true, true)
        {
            summary.skipped_providers += 1;
        }
    } else {
        for key in pool {
            if !managed.import_key(
                tool,
                key[2].trim(),
                key[3].trim(),
                key[4] != "0",
                key[5] == "1",
            ) {
                summary.skipped_providers += 1;
            }
        }
        if managed.active_key().is_none() {
            summary.skipped_providers += managed.keys.len();
            managed.keys.clear();
        }
    }
    Some(Entry {
        source: safe_name(&row[0])?,
        provider: Provider {
            id: 0,
            name: safe_name(&row[2])?,
            tool,
            target: String::new(),
            managed: Some(managed),
        },
        enabled: meta["enabled"] != false,
    })
}

impl Catalog {
    pub(super) fn has_preferences(&self) -> bool {
        self.home.is_some() || !self.common.is_empty()
    }

    pub(super) fn merge(
        &self,
        settings: &mut Settings,
        preferences: bool,
        summary: &mut Summary,
    ) -> Ids {
        if preferences && let Some(home) = &self.home {
            for tool in [Tool::Claude, Tool::Codex] {
                settings.session_sources.set_home(tool, Some(home.clone()));
            }
        }
        for (tool, common) in &self.common {
            if preferences
                && settings.common(*tool).is_empty()
                && settings.update_common(*tool, common.clone()).is_err()
            {
                summary.skipped_providers += 1;
            }
        }
        let mut ids = Ids::new();
        for entry in &self.entries {
            let mut item = entry.provider.clone();
            let tool = item.tool;
            let Some(managed) = item.managed.as_ref() else {
                continue;
            };
            let id = if let Some(existing) = settings
                .providers
                .iter()
                .find(|p| p.tool == tool && p.name.eq_ignore_ascii_case(&item.name))
            {
                summary.providers_existing += 1;
                if !existing
                    .managed
                    .as_ref()
                    .is_some_and(|m| m.base_url == managed.base_url && m.model == managed.model)
                {
                    summary.skipped_providers += 1;
                    continue;
                }
                existing.id
            } else {
                item.id = settings.next_id();
                if !item.valid_for_storage(settings) {
                    summary.skipped_providers += 1;
                    continue;
                }
                let id = settings.allocate();
                summary.keys_added += managed.keys.len();
                settings.providers.push(item);
                settings.set_provider_enabled(id, entry.enabled);
                summary.providers_added += 1;
                id
            };
            ids.insert((tool.command(), entry.source.clone()), id);
        }
        ids
    }
}
