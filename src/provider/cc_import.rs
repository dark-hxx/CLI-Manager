//! CC Switch 导入：预览不保留原始文档或密钥，确认后重读同一份快照。
use super::{Managed, Provider, Settings, Tool, documents::protected, platform};
use crate::legacy_import::{cc_provider, cc_rows};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Preview {
    pub items: Vec<Item>,
    pub skipped: usize,
    source: PathBuf,
    fingerprint: [u8; 32],
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub name: String,
    pub tool: Tool,
    pub keys: usize,
    pub http: bool,
    pub common: bool,
    pub endpoint: String,
}

struct Key {
    label: String,
    secret: Zeroizing<String>,
    enabled: bool,
    active: bool,
}

enum Candidate {
    Provider(Box<Provider>, bool, Vec<Key>),
    Common(Tool, String),
}

fn cli(value: &str) -> Option<Tool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "codex" => Some(Tool::Codex),
        "claude" | "claude-code" => Some(Tool::Claude),
        _ => None,
    }
}

fn secret(raw: &str) -> Option<Zeroizing<String>> {
    let raw = raw.trim();
    (Managed::valid_key(raw)
        && !raw.starts_with("${")
        && !["oauth", "oauth2", "placeholder", "***", "[redacted]"]
            .iter()
            .any(|v| raw.eq_ignore_ascii_case(v)))
    .then(|| Zeroizing::new(raw.to_owned()))
}

// 只提取原生 API 凭据，不把 OAuth、MCP 等其他服务的密钥当作供应商密钥。
fn split_credentials(raw: &mut String, tool: Tool) -> Option<(Vec<Zeroizing<String>>, bool)> {
    let mut config: Value = serde_json::from_str(raw).ok()?;
    let mut keys = vec![];
    let mut take = |object: &mut Value, field: &str| {
        if let Some(Value::String(value)) = object.as_object_mut().and_then(|o| o.remove(field))
            && let Some(value) = secret(&value)
            && !keys.contains(&value)
        {
            keys.push(value);
        }
    };
    let mut api_key_mode = false;
    if tool == Tool::Claude {
        if let Some(env) = config.get_mut("env") {
            api_key_mode =
                !env["ANTHROPIC_AUTH_TOKEN"].is_string() && env["ANTHROPIC_API_KEY"].is_string();
            take(env, "ANTHROPIC_AUTH_TOKEN");
            take(env, "ANTHROPIC_API_KEY");
        }
    } else {
        if let Some(mut auth) = config.as_object_mut()?.remove("auth") {
            if let Value::String(s) = auth {
                auth = serde_json::from_str(&s).ok()?;
            }
            take(&mut auth, "OPENAI_API_KEY");
            take(&mut auth, "OPENAI_AUTH_TOKEN");
        }
        take(&mut config, "OPENAI_API_KEY");
        take(&mut config, "OPENAI_AUTH_TOKEN");
    }
    for name in ["api_key", "apiKey", "token"] {
        take(&mut config, name);
    }
    if tool == Tool::Codex
        && let Some(doc) = config["config"].as_str()
        && doc.contains("experimental_bearer_token")
    {
        // 只拆出当前选中表的静态认证，不把其他表中的令牌当成此端点的备用密钥。
        let mut toml = doc.parse::<toml_edit::DocumentMut>().ok()?;
        let tables = toml.get("model_providers")?.as_table_like()?;
        let id = toml
            .get("model_provider")
            .and_then(|v| v.as_str())
            .or_else(|| {
                if tables.len() == 1 {
                    tables.iter().next().map(|(id, _)| id)
                } else {
                    None
                }
            })?
            .to_owned();
        let table = toml
            .get_mut("model_providers")?
            .as_table_like_mut()?
            .get_mut(&id)?
            .as_table_like_mut()?;
        let endpoint = table.get("base_url")?.as_str()?;
        if config["base_url"]
            .as_str()
            .is_some_and(|base| base != endpoint)
        {
            return None;
        }
        let value = table.remove("experimental_bearer_token")?;
        let token = secret(value.as_str()?)?;
        if keys.iter().any(|existing| existing != &token) {
            return None;
        }
        if keys.is_empty() {
            keys.push(token);
        }
        config["config"] = Value::String(toml.to_string());
    }
    *raw = serde_json::to_string(&config).ok()?;
    Some((keys, api_key_mode))
}

fn candidate(
    mut row: Vec<String>,
    pool: Vec<Vec<String>>,
    prefs: &Settings,
) -> Option<(Item, Candidate)> {
    let tool = cli(&row[1])?;
    row[1] = tool.command().into();
    let (fallback, api_key_mode) = split_credentials(&mut row[3], tool)?;
    let (mut provider, enabled) = cc_provider(&row)?;
    provider.id = prefs.next_id();
    let managed = provider.managed.as_mut()?;
    if api_key_mode {
        managed.claude_token = false;
    }
    let mut keys = Vec::new();
    if pool.is_empty() {
        for value in &fallback {
            keys.push(Key {
                label: format!("Key {}", keys.len() + 1),
                secret: value.clone(),
                enabled: true,
                active: keys.is_empty(),
            });
        }
    } else {
        for k in pool {
            let Some(value) = secret(&k[3]) else { continue };
            if keys.len() == 32 || k[2].len() > 192 {
                return None;
            }
            let base = match k[2].trim() {
                "" => "Key",
                s => s,
            };
            let mut label = base.to_string();
            let mut suffix = 2;
            while keys.iter().any(|k| k.label.eq_ignore_ascii_case(&label)) {
                label = format!("{base} ({suffix})");
                suffix += 1;
            }
            keys.push(Key {
                label,
                secret: value,
                enabled: k[4] != "0",
                active: k[5] == "1",
            });
        }
        if !keys.is_empty() && !keys.iter().any(|k| k.active) {
            keys.iter_mut().find(|k| k.enabled)?.active = true;
        }
    }
    // 不把重复出现在名称、备注、明文文档或标签的密钥带入预览或工作区。
    let exposed = |text: &str| {
        protected(text)
            || keys
                .iter()
                .map(|k| &k.secret)
                .chain(&fallback)
                .any(|k| text.contains(k.as_str()))
    };
    if keys.iter().filter(|k| k.active).count() > 1
        || keys.iter().any(|k| {
            k.active && !k.enabled
                || k.label.chars().count() > 48
                || k.label.chars().any(char::is_control)
                || exposed(&k.label)
        })
        || [
            &provider.name,
            &managed.base_url,
            &managed.model,
            &managed.document,
            &managed.website,
            &managed.notes,
            &managed.category,
        ]
        .into_iter()
        .any(|v| exposed(v))
        || managed.claude_roles.values().any(|v| exposed(v))
        || managed.base_url.is_empty()
    {
        return None;
    }
    managed.allow_http = platform::needs_http_consent(&managed.base_url);
    let item = Item {
        name: provider.name.clone(),
        tool,
        keys: keys.len(),
        http: managed.allow_http,
        common: false,
        endpoint: managed.base_url.clone(),
    };
    if !provider.valid_for_storage(prefs) {
        return None;
    }
    Some((item, Candidate::Provider(Box::new(provider), enabled, keys)))
}

fn scan(path: &Path, prefs: &Settings) -> Result<(Preview, Vec<Candidate>), String> {
    let invalid = prefs.lang.t(
        "请选择可读取的本机 CC Switch 数据库（.db）",
        "Select a readable local CC Switch database (.db)",
    );
    if path
        .extension()
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("db"))
        || !path.is_absolute()
    {
        return Err(invalid.into());
    }
    let mut values = cc_rows(path).map_err(|_| invalid)?;
    let mut digest = Sha256::new();
    // 散列同一 SQLite 快照中的相关行，不能只读取主文件而漏掉 WAL。
    for rows in [&values.providers, &values.keys, &values.settings] {
        digest.update((rows.len() as u64).to_le_bytes());
        for col in rows.iter().flatten() {
            digest.update((col.len() as u64).to_le_bytes());
            digest.update(col.as_bytes());
        }
    }
    let mut preview = Preview {
        items: vec![],
        skipped: 0,
        source: path.to_owned(),
        fingerprint: digest.finalize().into(),
    };
    let mut candidates = vec![];
    values
        .keys
        .sort_by_key(|k| k[6].parse::<i64>().unwrap_or_default());
    values
        .providers
        .sort_by_key(|p| p[8].parse::<i64>().unwrap_or_default());
    let mut pools = HashMap::<_, Vec<_>>::new();
    for k in values.keys {
        if let Some(tool) = cli(&k[1]) {
            pools
                .entry((tool.command(), k[0].trim().to_owned()))
                .or_default()
                .push(k);
        }
    }
    let mut names: HashSet<_> = prefs
        .providers
        .iter()
        .map(|p| (p.tool.command(), p.name.trim().to_lowercase()))
        .collect();
    // 同一 CLI 内一个源 ID 指向多个地址时，不能猜测密钥归属。
    let mut ids = HashMap::new();
    for row in &values.providers {
        if let Some(tool) = cli(&row[1]) {
            *ids.entry((tool.command(), row[0].trim().to_owned()))
                .or_insert(0) += 1;
        }
    }
    for row in values.providers {
        if let Some(tool) = cli(&row[1])
            && let identity = (tool.command(), row[0].trim().to_owned())
            && ids.get(&identity) == Some(&1)
            && let Some((item, entry)) =
                candidate(row, pools.remove(&identity).unwrap_or_default(), prefs)
            && names.insert((tool.command(), item.name.to_lowercase()))
        {
            preview.items.push(item);
            candidates.push(entry);
        } else {
            preview.skipped += 1;
        }
    }
    let mut common = HashSet::new();
    for row in values.settings {
        let Some(tool) = row[0].strip_prefix("common_config_").and_then(cli) else {
            continue;
        };
        if row[1].trim().is_empty() {
            continue;
        }
        if !prefs.common(tool).is_empty()
            || !common.insert(tool.command())
            || prefs.check_common(tool, &row[1], None).is_err()
        {
            preview.skipped += 1;
            continue;
        }
        preview.items.push(Item {
            name: prefs.lang.t("通用配置", "Common settings").into(),
            tool,
            keys: 0,
            http: false,
            common: true,
            endpoint: String::new(),
        });
        candidates.push(Candidate::Common(tool, row[1].clone()));
    }
    Ok((preview, candidates))
}

pub(crate) fn inspect(path: &Path, prefs: &Settings) -> Result<Preview, String> {
    scan(path, prefs).map(|(preview, _)| preview)
}

pub(crate) fn apply(
    preview: &Preview,
    selected: &[usize],
    include_keys: bool,
    prefs: &mut Settings,
) -> Result<(), String> {
    let changed = prefs.lang.t(
        "源数据或目录已变化，请重新预览",
        "Source or catalog changed; preview again",
    );
    let unique = selected.iter().copied().collect::<HashSet<_>>();
    if selected.is_empty()
        || unique.len() != selected.len()
        || selected.iter().any(|&i| i >= preview.items.len())
    {
        return Err(changed.into());
    }
    let (live, items) = scan(&preview.source, prefs)?;
    if live != *preview {
        return Err(changed.into());
    }
    let mut next = prefs.clone();
    for (index, entry) in items.into_iter().enumerate() {
        if !unique.contains(&index) {
            continue;
        }
        match entry {
            Candidate::Provider(mut p, enabled, keys) => {
                let managed = p.managed.as_mut().ok_or(changed)?;
                if include_keys {
                    for key in keys {
                        if !managed.import_key(
                            p.tool,
                            &key.label,
                            &key.secret,
                            key.enabled,
                            key.active,
                        ) {
                            return Err(prefs
                                .lang
                                .t(
                                    "无法加密密钥，未导入任何内容",
                                    "Could not protect keys. Nothing imported.",
                                )
                                .into());
                        }
                    }
                }
                let id = next.allocate();
                p.id = id;
                next.providers.push(*p);
                next.set_provider_enabled(id, enabled);
            }
            Candidate::Common(tool, raw) => next.update_common(tool, raw)?,
        }
    }
    next.validate().map_err(|_| changed)?;
    *prefs = next;
    Ok(())
}
