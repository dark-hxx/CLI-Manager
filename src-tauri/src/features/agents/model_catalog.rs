use cli_manager_agent_capabilities::{AgentKind, EnvironmentKind, InspectRequest};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use toml::Value as TomlValue;

use crate::ssh_launch::SshLaunchPlan;

const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODELS: usize = 100;
const MAX_REQUEST_ID_BYTES: usize = 512;
const MAX_ID_BYTES: usize = 256;
const MAX_LABEL_BYTES: usize = 256;
const MAX_DESC_BYTES: usize = 1024;
const MAX_EFFORT_BYTES: usize = 32;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelCatalogRequest {
    #[serde(flatten)]
    pub(super) core: InspectRequest,
    #[serde(default)]
    pub(super) wsl_distro_name: Option<String>,
    #[serde(default)]
    pub(super) ssh_consumer_id: Option<String>,
    #[serde(default)]
    pub(super) ssh_launch: Option<SshLaunchPlan>,
    #[serde(default)]
    pub(super) claude_settings_path: Option<String>,
    #[serde(default)]
    pub(super) codex_profile_name: Option<String>,
    #[serde(default)]
    pub(super) codex_config_overrides: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelCatalog {
    pub available: bool,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_effort: Option<String>,
    pub models: Vec<ModelOption>,
    pub default_efforts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

enum ConfigReader {
    Local {
        root: Option<PathBuf>,
    },
    #[cfg(target_os = "windows")]
    Wsl {
        distro: String,
        root: String,
        canonical_root: Option<String>,
    },
}

impl ConfigReader {
    fn read_root_file(&self, file_name: &str) -> Option<String> {
        match self {
            Self::Local { root } => {
                let root = root.as_deref()?;
                read_contained_local_file(root, file_name)
            }
            #[cfg(target_os = "windows")]
            Self::Wsl {
                distro,
                root,
                canonical_root,
            } => read_contained_wsl_file(distro, root, canonical_root.as_deref(), file_name),
        }
    }

    fn read_contained_file(&self, raw_path: &str) -> Option<String> {
        match self {
            Self::Local { root } => {
                let root = root.as_deref()?;
                read_contained_local_file(root, raw_path)
            }
            #[cfg(target_os = "windows")]
            Self::Wsl {
                distro,
                root,
                canonical_root,
            } => read_contained_wsl_file(distro, root, canonical_root.as_deref(), raw_path),
        }
    }

    fn read_project_file(&self, cwd: &str, relative_path: &str) -> Option<String> {
        let trimmed_cwd = cwd.trim();
        if trimmed_cwd.is_empty()
            || trimmed_cwd.len() > super::MAX_PATH_BYTES
            || trimmed_cwd.contains(['\0', '\r', '\n'])
        {
            return None;
        }
        match self {
            Self::Local { .. } => {
                let canonical_cwd = fs::canonicalize(Path::new(trimmed_cwd)).ok()?;
                if !canonical_cwd.is_dir() {
                    return None;
                }
                read_contained_local_file(&canonical_cwd, relative_path)
            }
            #[cfg(target_os = "windows")]
            Self::Wsl { distro, .. } => {
                let linux_cwd = if let Some((_, linux)) = crate::wsl::parse_wsl_unc_path(trimmed_cwd) {
                    linux
                } else if let Some(linux) = crate::wsl::windows_path_to_wsl(trimmed_cwd) {
                    linux
                } else if trimmed_cwd.starts_with('/') {
                    trimmed_cwd.to_string()
                } else {
                    return None;
                };
                let canonical_cwd = wsl_canonical_path(distro, &linux_cwd)?;
                read_contained_wsl_file(distro, &linux_cwd, Some(&canonical_cwd), relative_path)
            }
        }
    }

    fn read_settings_override(&self, cwd: &str, raw_path: &str) -> Option<String> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty()
            || trimmed.len() > super::MAX_PATH_BYTES
            || trimmed.contains(['\0', '\r', '\n'])
            || has_parent_dir_segment(trimmed)
            || !trimmed.to_ascii_lowercase().ends_with(".json")
        {
            return None;
        }
        match self {
            Self::Local { .. } => {
                let path = Path::new(trimmed);
                let resolved = if path.is_absolute() {
                    path.to_path_buf()
                } else if !cwd.trim().is_empty() {
                    Path::new(cwd.trim()).join(path)
                } else {
                    return None;
                };
                let canonical = fs::canonicalize(&resolved).ok()?;
                read_bounded_local(&canonical)
            }
            #[cfg(target_os = "windows")]
            Self::Wsl { distro, .. } => {
                let linux_path = if let Some((_, linux)) = crate::wsl::parse_wsl_unc_path(trimmed) {
                    linux
                } else if let Some(linux) = crate::wsl::windows_path_to_wsl(trimmed) {
                    linux
                } else if trimmed.starts_with('/') {
                    trimmed.to_string()
                } else {
                    return None;
                };
                let canonical = wsl_canonical_path(distro, &linux_path)?;
                super::wsl_read_bounded(distro, &canonical, MAX_CONFIG_BYTES)
            }
        }
    }
}

fn unavailable_catalog(source: &str, reason: &str) -> AgentModelCatalog {
    AgentModelCatalog {
        available: false,
        source: source.to_string(),
        current_model: None,
        current_effort: None,
        models: Vec::new(),
        default_efforts: Vec::new(),
        reason: Some(reason.to_string()),
    }
}

fn clean_single_line(value: &str, max_bytes: usize) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > max_bytes
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn clean_description(value: &str) -> Option<String> {
    let collapsed = value
        .split_whitespace()
        .filter(|part| !part.chars().any(char::is_control))
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.len() <= MAX_DESC_BYTES {
        return Some(collapsed);
    }
    let mut out = String::new();
    for ch in collapsed.chars() {
        if out.len() + ch.len_utf8() > MAX_DESC_BYTES {
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
}

fn normalize_effort_value(value: &str) -> Option<String> {
    clean_single_line(value, MAX_EFFORT_BYTES).map(|item| item.to_ascii_lowercase())
}

fn strip_1m_suffix(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"[1m]") {
        &value[..value.len() - 4]
    } else {
        value
    }
}

fn read_bounded_local(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() as usize > MAX_CONFIG_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn has_parent_dir_segment(raw: &str) -> bool {
    raw.split(['/', '\\']).any(|segment| segment == "..")
        || Path::new(raw)
            .components()
            .any(|component| matches!(component, Component::ParentDir))
}

// 严格限制路径解析落在规范化配置根目录之内，拒绝 `..`、控制字符与符号链接逃逸。
fn read_contained_local_file(canonical_root: &Path, raw_path: &str) -> Option<String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.len() > super::MAX_PATH_BYTES
        || trimmed.contains(['\0', '\r', '\n'])
        || has_parent_dir_segment(trimmed)
    {
        return None;
    }
    let raw = Path::new(trimmed);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        canonical_root.join(raw)
    };
    let canonical_candidate = fs::canonicalize(&candidate).ok()?;
    if canonical_candidate == canonical_root || !canonical_candidate.starts_with(canonical_root) {
        return None;
    }
    read_bounded_local(&canonical_candidate)
}

#[cfg(target_os = "windows")]
fn wsl_canonical_path(distro: &str, path: &str) -> Option<String> {
    let output = super::wsl_output(
        distro,
        &["--exec", "realpath", "-e", "--", path],
        super::INSPECT_TIMEOUT,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let resolved = String::from_utf8(output.stdout).ok()?;
    let trimmed = resolved.trim();
    (trimmed.starts_with('/') && !trimmed.contains(['\0', '\r', '\n']))
        .then(|| trimmed.to_string())
}

#[cfg(target_os = "windows")]
fn read_contained_wsl_file(
    distro: &str,
    root: &str,
    canonical_root: Option<&str>,
    raw_path: &str,
) -> Option<String> {
    let canonical_root = canonical_root?;
    let canonical_root_trimmed = canonical_root.trim_end_matches('/');
    if canonical_root_trimmed.is_empty() {
        return None;
    }
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.len() > super::MAX_PATH_BYTES
        || trimmed.contains(['\0', '\r', '\n', '\\'])
        || trimmed.split('/').any(|segment| segment == "..")
    {
        return None;
    }
    let candidate = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        super::posix_join(root, trimmed)
    };
    let canonical_candidate = wsl_canonical_path(distro, &candidate)?;
    let prefix = format!("{canonical_root_trimmed}/");
    if canonical_candidate == canonical_root_trimmed || !canonical_candidate.starts_with(&prefix) {
        return None;
    }
    super::wsl_read_bounded(distro, &canonical_candidate, MAX_CONFIG_BYTES)
}

fn default_agent_subdir(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => ".claude",
        AgentKind::Codex => ".codex",
        AgentKind::Pi => ".pi/agent",
        AgentKind::Grok => ".grok",
        AgentKind::Opencode => ".config/opencode",
    }
}

fn resolve_local_reader(core: &InspectRequest) -> Result<Option<ConfigReader>, String> {
    let inherited = super::agent_config_env(core.agent).and_then(std::env::var_os);
    let explicit_or_inherited =
        super::local_config_root(core.config_root.as_deref(), inherited.as_deref());
    if let Some(configured) = explicit_or_inherited {
        #[cfg(target_os = "windows")]
        if let Some((distro, linux_path)) =
            crate::wsl::parse_wsl_unc_path(&configured.to_string_lossy())
        {
            super::validate_plain(&distro, 128, "agent_capability_wsl_distro_invalid")?;
            let canonical_root = wsl_canonical_path(&distro, &linux_path);
            return Ok(canonical_root.map(|resolved| ConfigReader::Wsl {
                distro,
                root: linux_path,
                canonical_root: Some(resolved),
            }));
        }
        let Ok(canonical_root) =
            super::canonical_existing_dir(&configured, "agent_capability_config_root_unavailable")
        else {
            return Ok(None);
        };
        return Ok(Some(ConfigReader::Local {
            root: Some(canonical_root),
        }));
    }

    let home = super::canonical_existing_dir(
        &super::local_home()?,
        "agent_capability_home_unavailable",
    )?;
    let default_root = home.join(default_agent_subdir(core.agent));
    let canonical_root = default_root
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir());
    Ok(Some(ConfigReader::Local {
        root: canonical_root,
    }))
}

#[cfg(target_os = "windows")]
fn resolve_wsl_reader(
    core: &InspectRequest,
    distro: &str,
) -> Result<Option<ConfigReader>, String> {
    super::validate_plain(distro, 128, "agent_capability_wsl_distro_invalid")?;
    let home_output =
        super::wsl_output(distro, &["--exec", "printenv", "HOME"], super::INSPECT_TIMEOUT)?;
    let home = String::from_utf8(home_output.stdout)
        .map_err(|_| "agent_capability_wsl_home_invalid".to_string())?
        .trim()
        .to_string();
    if !home.starts_with('/') {
        return Err("agent_capability_wsl_home_invalid".to_string());
    }

    let explicit_root = match core.config_root.as_deref().map(str::trim) {
        Some("") | None => None,
        Some(value) => {
            if let Some((value_distro, linux_path)) = crate::wsl::parse_wsl_unc_path(value) {
                if !value_distro.eq_ignore_ascii_case(distro) {
                    return Err("agent_capability_wsl_distro_mismatch".to_string());
                }
                Some(linux_path)
            } else if value.starts_with('/') && !value.contains(['\0', '\r', '\n']) {
                Some(value.to_string())
            } else {
                return Ok(None);
            }
        }
    };

    let inherited_root = if explicit_root.is_none() {
        super::agent_config_env(core.agent).and_then(|name| {
            super::wsl_output(distro, &["--exec", "printenv", name], super::INSPECT_TIMEOUT)
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|value| value.trim().to_string())
                .filter(|value| value.starts_with('/') && !value.contains(['\0', '\r', '\n']))
        })
    } else {
        None
    };

    let has_configured = explicit_root.is_some() || inherited_root.is_some();
    let root = explicit_root
        .or(inherited_root)
        .unwrap_or_else(|| super::posix_join(&home, default_agent_subdir(core.agent)));
    let canonical_root = wsl_canonical_path(distro, &root);
    if has_configured && canonical_root.is_none() {
        return Ok(None);
    }

    Ok(Some(ConfigReader::Wsl {
        distro: distro.to_string(),
        root,
        canonical_root,
    }))
}

#[cfg(not(target_os = "windows"))]
fn resolve_wsl_reader(
    _core: &InspectRequest,
    _distro: &str,
) -> Result<Option<ConfigReader>, String> {
    Err("agent_capability_wsl_unsupported".to_string())
}

fn parse_json_object(raw: Option<String>) -> Option<JsonValue> {
    let raw = raw?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let parsed = serde_json::from_str::<JsonValue>(stripped).ok()?;
    parsed.is_object().then_some(parsed)
}

fn claude_default_efforts() -> Vec<String> {
    ["low", "medium", "high", "xhigh", "max"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn claude_fallback_models() -> Vec<ModelOption> {
    [
        ("default", "Default"),
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
    ]
    .into_iter()
    .map(|(id, label)| ModelOption {
        id: id.to_string(),
        label: label.to_string(),
        description: None,
        efforts: None,
        default_effort: None,
    })
    .collect()
}

#[derive(Default)]
struct ParsedLaunchArgs {
    model: Option<String>,
    settings_path: Option<String>,
    profile_name: Option<String>,
    config_overrides: Vec<String>,
}

fn split_launch_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn parse_launch_args(raw: &str, agent: AgentKind) -> ParsedLaunchArgs {
    let tokens = split_launch_tokens(raw);
    let mut parsed = ParsedLaunchArgs::default();
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        index += 1;
        match token.as_str() {
            "--model" | "-m" => {
                if let Some(val) = tokens.get(index) {
                    index += 1;
                    parsed.model = clean_single_line(val, MAX_ID_BYTES);
                }
            }
            "--settings" if agent == AgentKind::Claude => {
                if let Some(val) = tokens.get(index) {
                    index += 1;
                    parsed.settings_path = clean_single_line(val, super::MAX_PATH_BYTES);
                }
            }
            "--profile" | "-p" if agent == AgentKind::Codex => {
                if let Some(val) = tokens.get(index) {
                    index += 1;
                    parsed.profile_name = clean_single_line(val, MAX_ID_BYTES);
                }
            }
            "-c" | "--config" if agent == AgentKind::Codex => {
                if let Some(val) = tokens.get(index) {
                    index += 1;
                    if !val.trim().is_empty() && parsed.config_overrides.len() < 64 {
                        parsed.config_overrides.push(val.clone());
                    }
                }
            }
            other if other.starts_with("--model=") => {
                parsed.model = clean_single_line(&other["--model=".len()..], MAX_ID_BYTES);
            }
            other if agent == AgentKind::Claude && other.starts_with("--settings=") => {
                parsed.settings_path =
                    clean_single_line(&other["--settings=".len()..], super::MAX_PATH_BYTES);
            }
            other if agent == AgentKind::Codex && other.starts_with("--profile=") => {
                parsed.profile_name = clean_single_line(&other["--profile=".len()..], MAX_ID_BYTES);
            }
            other if agent == AgentKind::Codex && other.starts_with("--config=") => {
                let val = &other["--config=".len()..];
                if !val.trim().is_empty() && parsed.config_overrides.len() < 64 {
                    parsed.config_overrides.push(val.to_string());
                }
            }
            _ => {}
        }
    }
    parsed
}

fn parse_claude_capabilities(raw: &str) -> HashMap<String, Vec<String>> {
    let mut capabilities = HashMap::new();
    for entry in raw.split(';') {
        let Some((raw_key, raw_flags)) = entry.split_once('=') else {
            continue;
        };
        let Some(key) = clean_single_line(raw_key, MAX_ID_BYTES) else {
            continue;
        };
        let (mut low, mut medium, mut high, mut xhigh, mut max) =
            (false, false, false, false, false);
        for flag in raw_flags.split(|ch: char| matches!(ch, ',' | '+' | '|' | ' ' | '\t')) {
            match flag.trim().to_ascii_lowercase().as_str() {
                "effort" => {
                    low = true;
                    medium = true;
                    high = true;
                }
                "high_effort" => high = true,
                "xhigh_effort" => xhigh = true,
                "max_effort" => max = true,
                _ => {}
            }
        }
        let mut efforts = Vec::new();
        for (enabled, name) in [
            (low, "low"),
            (medium, "medium"),
            (high, "high"),
            (xhigh, "xhigh"),
            (max, "max"),
        ] {
            if enabled {
                efforts.push(name.to_string());
            }
        }
        capabilities.insert(key.to_ascii_lowercase(), efforts);
    }
    capabilities
}

fn lookup_claude_efforts(
    capabilities: &HashMap<String, Vec<String>>,
    model_id: &str,
) -> Option<Vec<String>> {
    let lower = model_id.to_ascii_lowercase();
    if let Some(exact) = capabilities.get(&lower) {
        return Some(exact.clone());
    }
    let stripped = strip_1m_suffix(&lower);
    if let Some(matched) = capabilities.get(stripped) {
        return Some(matched.clone());
    }
    capabilities
        .iter()
        .find(|(key, _)| strip_1m_suffix(key) == stripped)
        .map(|(_, efforts)| efforts.clone())
}

fn claude_per_model_effort(doc: &JsonValue, current_model: Option<&str>) -> Option<String> {
    let model = current_model?;
    let settings = doc.get("modelSettings")?.as_object()?;
    let target_lower = model.to_ascii_lowercase();
    let target_stripped = strip_1m_suffix(&target_lower);

    let find_entry = |predicate: &dyn Fn(&str) -> bool| -> Option<String> {
        settings.iter().find_map(|(key, val)| {
            let key_lower = key.trim().to_ascii_lowercase();
            if !predicate(&key_lower) {
                return None;
            }
            val.get("effortLevel")
                .and_then(JsonValue::as_str)
                .and_then(normalize_effort_value)
        })
    };

    find_entry(&|key| key == target_lower)
        .or_else(|| find_entry(&|key| strip_1m_suffix(key) == target_stripped))
}

fn claude_picker_options(doc: &JsonValue) -> Vec<ModelOption> {
    let Some(options) = doc
        .get("modelPicker")
        .and_then(|picker| picker.get("options"))
        .and_then(JsonValue::as_array)
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for item in options {
        let Some(raw_id) = item
            .get("model")
            .or_else(|| item.get("id"))
            .and_then(JsonValue::as_str)
        else {
            continue;
        };
        let Some(id) = clean_single_line(raw_id, MAX_ID_BYTES) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = item
            .get("label")
            .and_then(JsonValue::as_str)
            .and_then(|value| clean_single_line(value, MAX_LABEL_BYTES))
            .unwrap_or_else(|| id.clone());
        let description = item
            .get("description")
            .and_then(JsonValue::as_str)
            .and_then(clean_description);
        models.push(ModelOption {
            id,
            label,
            description,
            efforts: None,
            default_effort: None,
        });
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    models
}

fn claude_capabilities_env(doc: &JsonValue) -> Option<&str> {
    doc.get("env")
        .and_then(|env| env.get("CLAUDE_CODE_MODEL_CAPABILITIES"))
        .and_then(JsonValue::as_str)
}

fn claude_alias_env_key(alias: &str) -> Option<&'static str> {
    if alias.eq_ignore_ascii_case("opus") {
        Some("ANTHROPIC_DEFAULT_OPUS_MODEL")
    } else if alias.eq_ignore_ascii_case("sonnet") {
        Some("ANTHROPIC_DEFAULT_SONNET_MODEL")
    } else if alias.eq_ignore_ascii_case("haiku") {
        Some("ANTHROPIC_DEFAULT_HAIKU_MODEL")
    } else {
        None
    }
}

fn claude_alias_override(layers: &[&JsonValue], alias: &str) -> Option<String> {
    let env_key = claude_alias_env_key(alias)?;
    layers.iter().find_map(|doc| {
        doc.get("env")?
            .get(env_key)?
            .as_str()
            .and_then(|value| clean_single_line(value, MAX_ID_BYTES))
    })
}

fn claude_raw_model_from_layers(layers: &[&JsonValue]) -> Option<String> {
    // 优先取顶层非 "default" 的 model；若省略或为 "default"，回退读取 env.ANTHROPIC_MODEL。
    let mut fallback_default = None;
    for doc in layers {
        if let Some(model) = doc
            .get("model")
            .and_then(JsonValue::as_str)
            .and_then(|value| clean_single_line(value, MAX_ID_BYTES))
        {
            if !model.eq_ignore_ascii_case("default") {
                return Some(model);
            }
            fallback_default.get_or_insert(model);
        }
        if let Some(env_model) = doc
            .get("env")
            .and_then(|env| env.get("ANTHROPIC_MODEL"))
            .and_then(JsonValue::as_str)
            .and_then(|value| clean_single_line(value, MAX_ID_BYTES))
        {
            return Some(env_model);
        }
    }
    fallback_default
}

fn resolve_claude_current_model(
    raw_model: Option<String>,
    layers: &[&JsonValue],
    models: &[ModelOption],
    has_explicit_picker: bool,
) -> (Option<String>, Option<String>) {
    let Some(raw) = raw_model else {
        return (None, None);
    };
    if let Some(resolved_id) = claude_alias_override(layers, &raw) {
        if let Some(matched) = models
            .iter()
            .find(|option| option.id == resolved_id)
            .or_else(|| {
                models
                    .iter()
                    .find(|option| option.id.eq_ignore_ascii_case(&resolved_id))
            })
        {
            return (Some(matched.id.clone()), Some(raw));
        }
        // 未配置 modelPicker 时仍应解析 ANTHROPIC_DEFAULT_*_MODEL（如 DeepSeek 等自定义模型）。
        if !has_explicit_picker {
            return (Some(resolved_id), Some(raw));
        }
    }
    (Some(raw), None)
}

fn claude_effort_from_doc(
    doc: &JsonValue,
    resolved_model: Option<&str>,
    original_alias: Option<&str>,
) -> Option<String> {
    claude_per_model_effort(doc, resolved_model)
        .or_else(|| {
            original_alias
                .filter(|alias| Some(*alias) != resolved_model)
                .and_then(|alias| claude_per_model_effort(doc, Some(alias)))
        })
        .or_else(|| {
            doc.get("effortLevel")
                .and_then(JsonValue::as_str)
                .and_then(normalize_effort_value)
        })
}

fn build_claude_catalog(reader: &ConfigReader, request: &AgentModelCatalogRequest) -> AgentModelCatalog {
    let launch = parse_launch_args(&request.core.launch_args, AgentKind::Claude);
    let override_path = request
        .claude_settings_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or(launch.settings_path.as_deref());

    let override_doc = override_path
        .and_then(|path| parse_json_object(reader.read_settings_override(&request.core.cwd, path)));
    let project_local = parse_json_object(
        reader.read_project_file(&request.core.cwd, ".claude/settings.local.json"),
    );
    let project_base =
        parse_json_object(reader.read_project_file(&request.core.cwd, ".claude/settings.json"));
    let user_local = parse_json_object(reader.read_root_file("settings.local.json"));
    let user_base = parse_json_object(reader.read_root_file("settings.json"));

    let layers: Vec<&JsonValue> = [
        override_doc.as_ref(),
        project_local.as_ref(),
        project_base.as_ref(),
        user_local.as_ref(),
        user_base.as_ref(),
    ]
    .into_iter()
    .flatten()
    .collect();

    let raw_current_model = launch
        .model
        .or_else(|| claude_raw_model_from_layers(&layers));

    let explicit_models = layers
        .iter()
        .map(|doc| claude_picker_options(doc))
        .find(|options| !options.is_empty());
    let has_explicit_picker = explicit_models.is_some();
    let mut models = explicit_models.unwrap_or_else(claude_fallback_models);

    let (current_model, original_alias) =
        resolve_claude_current_model(raw_current_model, &layers, &models, has_explicit_picker);

    // 无显式 modelPicker 且当前模型为自定义具体 ID（如 ANTHROPIC_MODEL / 别名解析）时，将其补入列表首项。
    if !has_explicit_picker {
        if let Some(current) = current_model.as_deref() {
            if !models
                .iter()
                .any(|item| item.id.eq_ignore_ascii_case(current))
                && models.len() < MAX_MODELS
            {
                models.insert(
                    0,
                    ModelOption {
                        id: current.to_string(),
                        label: current.to_string(),
                        description: None,
                        efforts: None,
                        default_effort: None,
                    },
                );
            }
        }
    }

    let current_effort = layers.iter().find_map(|doc| {
        claude_effort_from_doc(doc, current_model.as_deref(), original_alias.as_deref())
    });

    let capabilities_raw = layers.iter().find_map(|doc| claude_capabilities_env(doc));
    if let Some(raw) = capabilities_raw {
        let cap_map = parse_claude_capabilities(raw);
        for model in &mut models {
            model.efforts = lookup_claude_efforts(&cap_map, &model.id);
        }
    }

    AgentModelCatalog {
        available: true,
        source: "claude".to_string(),
        current_model,
        current_effort,
        models,
        default_efforts: claude_default_efforts(),
        reason: None,
    }
}

fn codex_default_efforts() -> Vec<String> {
    ["low", "medium", "high", "xhigh"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

fn parse_codex_models_json(raw: &str, current_model: Option<&str>) -> Option<Vec<ModelOption>> {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let parsed = serde_json::from_str::<JsonValue>(stripped).ok()?;
    let items = parsed.get("models").and_then(JsonValue::as_array)?;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for item in items {
        let Some(raw_id) = item
            .get("slug")
            .or_else(|| item.get("id"))
            .and_then(JsonValue::as_str)
        else {
            continue;
        };
        let Some(id) = clean_single_line(raw_id, MAX_ID_BYTES) else {
            continue;
        };
        let hidden = item
            .get("visibility")
            .and_then(JsonValue::as_str)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("hide"));
        let is_current = current_model.is_some_and(|cur| cur.eq_ignore_ascii_case(&id));
        if hidden && !is_current {
            continue;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = item
            .get("display_name")
            .or_else(|| item.get("displayName"))
            .or_else(|| item.get("name"))
            .and_then(JsonValue::as_str)
            .and_then(|value| clean_single_line(value, MAX_LABEL_BYTES))
            .unwrap_or_else(|| id.clone());
        let description = item
            .get("description")
            .and_then(JsonValue::as_str)
            .and_then(clean_description);
        let efforts = item
            .get("supported_reasoning_levels")
            .and_then(JsonValue::as_array)
            .map(|levels| {
                let mut seen_efforts = HashSet::new();
                let mut list = Vec::new();
                for level in levels {
                    let Some(effort_raw) = level
                        .get("effort")
                        .and_then(JsonValue::as_str)
                        .or_else(|| level.as_str())
                    else {
                        continue;
                    };
                    if let Some(effort) = normalize_effort_value(effort_raw) {
                        if seen_efforts.insert(effort.clone()) {
                            list.push(effort);
                        }
                    }
                }
                list
            });
        let default_effort = item
            .get("default_reasoning_level")
            .or_else(|| item.get("defaultReasoningLevel"))
            .and_then(JsonValue::as_str)
            .and_then(normalize_effort_value);
        models.push(ModelOption {
            id,
            label,
            description,
            efforts,
            default_effort,
        });
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    Some(models)
}

fn parse_toml_doc(raw: Option<String>) -> Option<TomlValue> {
    let raw = raw?;
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    toml::from_str::<TomlValue>(stripped).ok()
}

fn parse_codex_override_kv(raw: &str) -> Option<(&str, String)> {
    let (key, val) = raw.split_once('=')?;
    let key = key.trim();
    let val = val.trim();
    if key.is_empty() || val.is_empty() {
        return None;
    }
    let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
        || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
    {
        &val[1..val.len() - 1]
    } else {
        val
    };
    Some((key, unquoted.to_string()))
}

fn build_codex_catalog(reader: &ConfigReader, request: &AgentModelCatalogRequest) -> AgentModelCatalog {
    let launch = parse_launch_args(&request.core.launch_args, AgentKind::Codex);
    let user_toml = parse_toml_doc(reader.read_root_file("config.toml"));
    let project_toml = parse_toml_doc(reader.read_project_file(&request.core.cwd, ".codex/config.toml"));

    let active_profile = request
        .codex_profile_name
        .as_deref()
        .and_then(|v| clean_single_line(v, MAX_ID_BYTES))
        .or(launch.profile_name)
        .or_else(|| {
            project_toml
                .as_ref()
                .and_then(|doc| doc.get("profile"))
                .and_then(TomlValue::as_str)
                .and_then(|v| clean_single_line(v, MAX_ID_BYTES))
        })
        .or_else(|| {
            user_toml
                .as_ref()
                .and_then(|doc| doc.get("profile"))
                .and_then(TomlValue::as_str)
                .and_then(|v| clean_single_line(v, MAX_ID_BYTES))
        });

    let project_profile = active_profile.as_deref().and_then(|name| {
        project_toml
            .as_ref()?
            .get("profiles")?
            .get(name)
    });
    let user_profile = active_profile.as_deref().and_then(|name| {
        user_toml
            .as_ref()?
            .get("profiles")?
            .get(name)
    });

    let layers: Vec<&TomlValue> = [
        project_profile,
        user_profile,
        project_toml.as_ref(),
        user_toml.as_ref(),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut override_model: Option<String> = None;
    let mut override_effort: Option<String> = None;
    let mut override_catalog: Option<String> = None;
    for raw in request
        .codex_config_overrides
        .iter()
        .chain(launch.config_overrides.iter())
    {
        let Some((key, val)) = parse_codex_override_kv(raw) else {
            continue;
        };
        match key {
            "model" => override_model = clean_single_line(&val, MAX_ID_BYTES),
            "model_reasoning_effort" => override_effort = normalize_effort_value(&val),
            "model_catalog_json" => override_catalog = clean_single_line(&val, super::MAX_PATH_BYTES),
            _ => {}
        }
    }

    let current_model = launch
        .model
        .or(override_model)
        .or_else(|| {
            layers.iter().find_map(|doc| {
                doc.get("model")
                    .and_then(TomlValue::as_str)
                    .and_then(|value| clean_single_line(value, MAX_ID_BYTES))
            })
        });

    let current_effort = override_effort.or_else(|| {
        layers.iter().find_map(|doc| {
            doc.get("model_reasoning_effort")
                .and_then(TomlValue::as_str)
                .and_then(normalize_effort_value)
        })
    });

    let catalog_path = override_catalog.or_else(|| {
        layers.iter().find_map(|doc| {
            doc.get("model_catalog_json")
                .and_then(TomlValue::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
    });

    let models = catalog_path
        .as_deref()
        .and_then(|path| reader.read_contained_file(path))
        .and_then(|raw| parse_codex_models_json(&raw, current_model.as_deref()))
        .or_else(|| {
            reader
                .read_root_file("models_cache.json")
                .and_then(|raw| parse_codex_models_json(&raw, current_model.as_deref()))
        })
        .unwrap_or_default();

    AgentModelCatalog {
        available: true,
        source: "codex".to_string(),
        current_model,
        current_effort,
        models,
        default_efforts: codex_default_efforts(),
        reason: None,
    }
}

fn read_agent_model_catalog_sync(request: AgentModelCatalogRequest) -> Result<AgentModelCatalog, String> {
    let source = request.core.agent.executable();
    if !matches!(request.core.agent, AgentKind::Claude | AgentKind::Codex) {
        return Ok(unavailable_catalog(source, "unsupported"));
    }
    if request.core.environment == EnvironmentKind::Ssh {
        return Ok(unavailable_catalog(source, "unsupported"));
    }

    let reader = match request.core.environment {
        EnvironmentKind::Local => resolve_local_reader(&request.core)?,
        EnvironmentKind::Wsl => {
            let distro = request
                .wsl_distro_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "agent_capability_wsl_distro_required".to_string())?;
            resolve_wsl_reader(&request.core, distro)?
        }
        EnvironmentKind::Ssh => unreachable!(),
    };

    let Some(reader) = reader else {
        return Ok(unavailable_catalog(source, "unavailable"));
    };

    Ok(match request.core.agent {
        AgentKind::Claude => build_claude_catalog(&reader, &request),
        AgentKind::Codex => build_codex_catalog(&reader, &request),
        _ => unreachable!(),
    })
}

fn validate_model_catalog_request(request: &AgentModelCatalogRequest) -> Result<(), String> {
    super::validate_plain(
        &request.core.terminal_session_id,
        MAX_REQUEST_ID_BYTES,
        "agent_capability_terminal_id_invalid",
    )?;
    if !request.core.cli_session_id.is_empty() {
        super::validate_plain(
            &request.core.cli_session_id,
            MAX_REQUEST_ID_BYTES,
            "agent_capability_session_id_invalid",
        )?;
    }
    super::validate_plain(
        &request.core.cwd,
        super::MAX_PATH_BYTES,
        "agent_capability_cwd_invalid",
    )?;
    if request.core.launch_args.len() > 4096 || request.core.launch_args.contains('\0') {
        return Err("agent_capability_launch_args_invalid".to_string());
    }
    if let Some(root) = request.core.config_root.as_deref() {
        if root.len() > super::MAX_PATH_BYTES || root.contains('\0') {
            return Err("agent_capability_config_root_invalid".to_string());
        }
    }
    if let Some(path) = request.claude_settings_path.as_deref() {
        if path.len() > super::MAX_PATH_BYTES || path.contains(['\0', '\r', '\n']) {
            return Err("agent_capability_settings_path_invalid".to_string());
        }
    }
    if let Some(profile) = request.codex_profile_name.as_deref() {
        if profile.len() > MAX_ID_BYTES || profile.chars().any(char::is_control) {
            return Err("agent_capability_profile_invalid".to_string());
        }
    }
    if request.codex_config_overrides.len() > 64
        || request
            .codex_config_overrides
            .iter()
            .any(|item| item.len() > 1024 || item.contains(['\0', '\r', '\n']))
    {
        return Err("agent_capability_override_invalid".to_string());
    }
    match request.core.environment {
        EnvironmentKind::Local | EnvironmentKind::Wsl => {
            if request.ssh_launch.is_some() || request.ssh_consumer_id.is_some() {
                return Err("agent_capability_environment_invalid".to_string());
            }
        }
        EnvironmentKind::Ssh => {
            if request.ssh_launch.is_none()
                || request
                    .ssh_consumer_id
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
            {
                return Err("agent_capability_ssh_context_required".to_string());
            }
        }
    }
    Ok(())
}

pub async fn read_agent_model_catalog(
    request: AgentModelCatalogRequest,
) -> Result<AgentModelCatalog, String> {
    validate_model_catalog_request(&request)?;
    if !matches!(request.core.agent, AgentKind::Claude | AgentKind::Codex)
        || request.core.environment == EnvironmentKind::Ssh
    {
        return Ok(unavailable_catalog(
            request.core.agent.executable(),
            "unsupported",
        ));
    }
    tauri::async_runtime::spawn_blocking(move || read_agent_model_catalog_sync(request))
        .await
        .map_err(|_| "agent_capability_task_failed".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn request_for(agent: AgentKind, config_root: &Path) -> AgentModelCatalogRequest {
        AgentModelCatalogRequest {
            core: InspectRequest {
                terminal_session_id: "tab-1".into(),
                cli_session_id: "session-1".into(),
                agent,
                environment: EnvironmentKind::Local,
                cwd: config_root.to_string_lossy().into_owned(),
                config_root: Some(config_root.to_string_lossy().into_owned()),
                launch_args: String::new(),
                baseline_config_fingerprint: None,
                runtime_evidence: Vec::new(),
            },
            wsl_distro_name: None,
            ssh_consumer_id: None,
            ssh_launch: None,
            claude_settings_path: None,
            codex_profile_name: None,
            codex_config_overrides: Vec::new(),
        }
    }

    #[test]
    fn claude_parses_model_picker_capabilities_local_overlay_and_strips_secrets() {
        let temp = TempDir::new().unwrap();
        let config_dir = temp.path().join(".claude");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("settings.json"),
            serde_json::json!({
                "model": "claude-sonnet-4-6[1m]",
                "effortLevel": "medium",
                "modelSettings": {
                    "claude-opus-4-6": { "effortLevel": "xhigh" }
                },
                "modelPicker": {
                    "options": [
                        { "model": "claude-opus-4-6", "label": "Opus 4.6", "description": "Deep reasoning" },
                        { "model": "claude-sonnet-4-6[1m]", "label": "Sonnet 4.6 (1M)", "description": "Long context" },
                        { "model": "claude-haiku-4-5", "label": "Haiku 4.5" }
                    ]
                },
                "env": {
                    "ANTHROPIC_AUTH_TOKEN": "sk-ant-secret-token",
                    "ANTHROPIC_BASE_URL": "https://secret-proxy.invalid/v1",
                    "CLAUDE_CODE_MODEL_CAPABILITIES": "claude-opus-4-6=effort,xhigh_effort,max_effort;claude-sonnet-4-6=effort,high_effort;claude-haiku-4-5=none"
                },
                "apiKeyHelper": "echo secret"
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            config_dir.join("settings.local.json"),
            serde_json::json!({
                "model": "claude-opus-4-6",
                "env": {
                    "ANTHROPIC_API_KEY": "sk-local-secret",
                    "CLAUDE_CODE_MODEL_CAPABILITIES": "claude-opus-4-6=effort,xhigh_effort,max_effort;claude-sonnet-4-6=effort,high_effort;claude-haiku-4-5=none"
                }
            })
            .to_string(),
        )
        .unwrap();

        let catalog = read_agent_model_catalog_sync(request_for(AgentKind::Claude, &config_dir)).unwrap();
        assert!(catalog.available);
        assert_eq!(catalog.source, "claude");
        assert_eq!(catalog.current_model.as_deref(), Some("claude-opus-4-6"));
        assert_eq!(catalog.current_effort.as_deref(), Some("xhigh"));
        assert_eq!(catalog.models.len(), 3);
        assert_eq!(
            catalog.models[0].efforts.as_deref(),
            Some(&[
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
                "max".to_string()
            ][..])
        );
        assert_eq!(
            catalog.models[1].efforts.as_deref(),
            Some(&["low".to_string(), "medium".to_string(), "high".to_string()][..])
        );
        assert_eq!(catalog.models[2].efforts.as_deref(), Some(&[][..]));

        let serialized = serde_json::to_string(&catalog).unwrap();
        assert!(!serialized.contains("sk-ant-secret-token"));
        assert!(!serialized.contains("sk-local-secret"));
        assert!(!serialized.contains("secret-proxy.invalid"));
        assert!(!serialized.contains("apiKeyHelper"));
        assert!(!serialized.contains("ANTHROPIC_"));
    }

    #[test]
    fn claude_falls_back_to_default_models_when_picker_is_missing() {
        let temp = TempDir::new().unwrap();
        let config_dir = temp.path().join(".claude");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("settings.json"),
            serde_json::json!({
                "model": "sonnet",
                "effortLevel": "high"
            })
            .to_string(),
        )
        .unwrap();

        let catalog = read_agent_model_catalog_sync(request_for(AgentKind::Claude, &config_dir)).unwrap();
        assert!(catalog.available);
        let ids: Vec<&str> = catalog.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["default", "opus", "sonnet", "haiku"]);
        assert_eq!(
            catalog.default_efforts,
            vec!["low", "medium", "high", "xhigh", "max"]
        );
    }

    #[test]
    fn codex_reads_config_toml_contained_catalog_and_models_cache_fallback() {
        let temp = TempDir::new().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(codex_home.join("nested")).unwrap();
        fs::write(
            codex_home.join("config.toml"),
            r#"
model = "gpt-5.4"
model_reasoning_effort = "high"
model_catalog_json = "nested/catalog.json"

[model_providers.custom]
name = "Secret Provider"
base_url = "https://secret-codex.invalid/v1"
env_key = "CODEX_SECRET_KEY"
http_headers = { Authorization = "Bearer sk-codex-secret" }
"#,
        )
        .unwrap();
        fs::write(
            codex_home.join("nested/catalog.json"),
            serde_json::json!({
                "models": [
                    {
                        "slug": "gpt-5.4",
                        "display_name": "GPT-5.4",
                        "description": "Flagship coding model",
                        "supported_reasoning_levels": [
                            { "effort": "low" },
                            { "effort": "medium" },
                            { "effort": "high" },
                            { "effort": "xhigh" }
                        ]
                    },
                    {
                        "slug": "gpt-5.3-codex-spark",
                        "name": "Codex Spark",
                        "supported_reasoning_levels": [
                            { "effort": "medium" }
                        ]
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();

        let catalog = read_agent_model_catalog_sync(request_for(AgentKind::Codex, &codex_home)).unwrap();
        assert!(catalog.available);
        assert_eq!(catalog.source, "codex");
        assert_eq!(catalog.current_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(catalog.current_effort.as_deref(), Some("high"));
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.models[0].id, "gpt-5.4");
        assert_eq!(catalog.models[0].label, "GPT-5.4");
        assert_eq!(
            catalog.models[0].efforts.as_deref(),
            Some(&["low".to_string(), "medium".to_string(), "high".to_string(), "xhigh".to_string()][..])
        );
        assert_eq!(catalog.models[1].label, "Codex Spark");

        let serialized = serde_json::to_string(&catalog).unwrap();
        assert!(!serialized.contains("sk-codex-secret"));
        assert!(!serialized.contains("secret-codex.invalid"));
        assert!(!serialized.contains("CODEX_SECRET_KEY"));

        // Fallback to models_cache.json when model_catalog_json is absent
        fs::write(
            codex_home.join("config.toml"),
            "model = \"gpt-5.4\"\nmodel_reasoning_effort = \"medium\"\n",
        )
        .unwrap();
        fs::write(
            codex_home.join("models_cache.json"),
            serde_json::json!({
                "models": [{ "slug": "cached-model", "display_name": "Cached Model" }]
            })
            .to_string(),
        )
        .unwrap();
        let fallback_catalog =
            read_agent_model_catalog_sync(request_for(AgentKind::Codex, &codex_home)).unwrap();
        assert_eq!(fallback_catalog.models.len(), 1);
        assert_eq!(fallback_catalog.models[0].id, "cached-model");
    }

    #[test]
    fn codex_rejects_model_catalog_json_traversal_and_outside_paths() {
        let temp = TempDir::new().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(&codex_home).unwrap();
        let secret_file = temp.path().join("secret.json");
        fs::write(
            &secret_file,
            serde_json::json!({
                "models": [{ "slug": "leaked-outside-model", "display_name": "Leaked" }]
            })
            .to_string(),
        )
        .unwrap();

        for bad_path in [
            "../secret.json".to_string(),
            secret_file.to_string_lossy().into_owned(),
        ] {
            fs::write(
                codex_home.join("config.toml"),
                format!("model = \"gpt-5.4\"\nmodel_catalog_json = {:?}\n", bad_path),
            )
            .unwrap();
            let catalog =
                read_agent_model_catalog_sync(request_for(AgentKind::Codex, &codex_home)).unwrap();
            assert!(
                catalog.models.is_empty(),
                "outside catalog path must be rejected: {bad_path}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn codex_rejects_symlink_escape_in_model_catalog_json() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(&codex_home).unwrap();
        let outside = temp.path().join("outside.json");
        fs::write(
            &outside,
            serde_json::json!({ "models": [{ "slug": "symlink-leak" }] }).to_string(),
        )
        .unwrap();
        symlink(&outside, codex_home.join("link.json")).unwrap();
        fs::write(
            codex_home.join("config.toml"),
            "model_catalog_json = \"link.json\"\n",
        )
        .unwrap();
        let catalog =
            read_agent_model_catalog_sync(request_for(AgentKind::Codex, &codex_home)).unwrap();
        assert!(catalog.models.is_empty());
    }

    #[test]
    fn caps_models_at_100_and_returns_unsupported_for_ssh_or_other_agents() {
        let temp = TempDir::new().unwrap();
        let codex_home = temp.path().join(".codex");
        fs::create_dir_all(&codex_home).unwrap();
        let items: Vec<JsonValue> = (0..130)
            .map(|idx| serde_json::json!({ "slug": format!("model-{idx}"), "display_name": format!("Model {idx}") }))
            .collect();
        fs::write(
            codex_home.join("models_cache.json"),
            serde_json::json!({ "models": items }).to_string(),
        )
        .unwrap();
        let catalog =
            read_agent_model_catalog_sync(request_for(AgentKind::Codex, &codex_home)).unwrap();
        assert_eq!(catalog.models.len(), 100);

        let mut ssh_req = request_for(AgentKind::Claude, &codex_home);
        ssh_req.core.environment = EnvironmentKind::Ssh;
        let ssh_catalog = read_agent_model_catalog_sync(ssh_req).unwrap();
        assert!(!ssh_catalog.available);
        assert_eq!(ssh_catalog.reason.as_deref(), Some("unsupported"));

        let pi_catalog =
            read_agent_model_catalog_sync(request_for(AgentKind::Pi, &codex_home)).unwrap();
        assert!(!pi_catalog.available);
        assert_eq!(pi_catalog.reason.as_deref(), Some("unsupported"));
    }

    #[test]
    fn empty_cli_session_id_succeeds_for_claude_and_codex_and_invalid_fails() {
        let temp = TempDir::new().unwrap();
        let claude_dir = temp.path().join(".claude");
        let codex_dir = temp.path().join(".codex");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::create_dir_all(&codex_dir).unwrap();
        fs::write(
            claude_dir.join("settings.json"),
            serde_json::json!({ "model": "sonnet", "effortLevel": "medium" }).to_string(),
        )
        .unwrap();
        fs::write(
            codex_dir.join("config.toml"),
            "model = \"gpt-5.4\"\nmodel_reasoning_effort = \"high\"\n",
        )
        .unwrap();

        let runtime = tokio::runtime::Runtime::new().unwrap();

        let mut claude_req = request_for(AgentKind::Claude, &claude_dir);
        claude_req.core.cli_session_id.clear();
        let claude = runtime.block_on(read_agent_model_catalog(claude_req)).unwrap();
        assert!(claude.available);
        assert_eq!(claude.current_model.as_deref(), Some("sonnet"));
        assert_eq!(claude.current_effort.as_deref(), Some("medium"));

        let mut codex_req = request_for(AgentKind::Codex, &codex_dir);
        codex_req.core.cli_session_id.clear();
        let codex = runtime.block_on(read_agent_model_catalog(codex_req)).unwrap();
        assert!(codex.available);
        assert_eq!(codex.current_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(codex.current_effort.as_deref(), Some("high"));

        let mut bad_req = request_for(AgentKind::Claude, &claude_dir);
        bad_req.core.cli_session_id = "bad\0id".into();
        let err = runtime.block_on(read_agent_model_catalog(bad_req)).unwrap_err();
        assert_eq!(err, "agent_capability_session_id_invalid");
    }

    #[test]
    fn claude_resolves_alias_via_allowlisted_anthropic_default_env_and_keeps_effort() {
        let temp = TempDir::new().unwrap();
        let claude_dir = temp.path().join(".claude");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join("settings.json"),
            serde_json::json!({
                "model": "opus",
                "effortLevel": "low",
                "modelSettings": {
                    "clim/gpt-6-astra": { "effortLevel": "xhigh" }
                },
                "modelPicker": {
                    "options": [
                        { "model": "clim/gpt-6-astra", "label": "GPT-6 Astra" },
                        { "model": "clim/sonnet-next", "label": "Sonnet Next" }
                    ]
                },
                "env": {
                    "ANTHROPIC_DEFAULT_OPUS_MODEL": "clim/gpt-6-astra",
                    "ANTHROPIC_DEFAULT_SONNET_MODEL": "clim/sonnet-next",
                    "ANTHROPIC_AUTH_TOKEN": "sk-secret-alias-test",
                    "ANTHROPIC_BASE_URL": "https://secret-alias.invalid"
                }
            })
            .to_string(),
        )
        .unwrap();

        let catalog =
            read_agent_model_catalog_sync(request_for(AgentKind::Claude, &claude_dir)).unwrap();
        assert_eq!(catalog.current_model.as_deref(), Some("clim/gpt-6-astra"));
        assert_eq!(catalog.current_effort.as_deref(), Some("xhigh"));
        let serialized = serde_json::to_string(&catalog).unwrap();
        assert!(!serialized.contains("sk-secret-alias-test"));
        assert!(!serialized.contains("secret-alias.invalid"));
        assert!(!serialized.contains("ANTHROPIC_"));

        // Falls back to original alias's modelSettings when concrete ID lacks its own entry,
        // and respects settings.local.json alias override.
        fs::write(
            claude_dir.join("settings.json"),
            serde_json::json!({
                "model": "sonnet",
                "effortLevel": "low",
                "modelSettings": {
                    "sonnet": { "effortLevel": "high" }
                },
                "modelPicker": {
                    "options": [
                        { "model": "clim/sonnet-next", "label": "Sonnet Next" },
                        { "model": "clim/sonnet-local", "label": "Sonnet Local" }
                    ]
                },
                "env": {
                    "ANTHROPIC_DEFAULT_SONNET_MODEL": "clim/sonnet-next"
                }
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            claude_dir.join("settings.local.json"),
            serde_json::json!({
                "env": {
                    "ANTHROPIC_DEFAULT_SONNET_MODEL": "clim/sonnet-local"
                }
            })
            .to_string(),
        )
        .unwrap();
        let local_override =
            read_agent_model_catalog_sync(request_for(AgentKind::Claude, &claude_dir)).unwrap();
        assert_eq!(
            local_override.current_model.as_deref(),
            Some("clim/sonnet-local")
        );
        assert_eq!(local_override.current_effort.as_deref(), Some("high"));
    }

    #[test]
    fn claude_honors_provider_override_project_settings_and_anthropic_model_without_picker() {
        let temp = TempDir::new().unwrap();
        let claude_dir = temp.path().join(".claude");
        let project_dir = temp.path().join("repo");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::create_dir_all(project_dir.join(".claude")).unwrap();

        fs::write(
            claude_dir.join("settings.json"),
            serde_json::json!({
                "model": "sonnet",
                "env": { "ANTHROPIC_DEFAULT_SONNET_MODEL": "deepseek-chat" }
            })
            .to_string(),
        )
        .unwrap();

        let mut req = request_for(AgentKind::Claude, &claude_dir);
        req.core.cwd = project_dir.to_string_lossy().into_owned();
        let catalog = read_agent_model_catalog_sync(req.clone()).unwrap();
        assert_eq!(catalog.current_model.as_deref(), Some("deepseek-chat"));
        assert!(catalog.models.iter().any(|m| m.id == "deepseek-chat"));

        // Project .claude/settings.local.json overrides user config via env.ANTHROPIC_MODEL.
        fs::write(
            project_dir.join(".claude/settings.local.json"),
            serde_json::json!({
                "env": { "ANTHROPIC_MODEL": "deepseek-reasoner" }
            })
            .to_string(),
        )
        .unwrap();
        let project_catalog = read_agent_model_catalog_sync(req.clone()).unwrap();
        assert_eq!(
            project_catalog.current_model.as_deref(),
            Some("deepseek-reasoner")
        );

        // Provider snapshot override settings file takes precedence over project & user settings.
        let snapshot_file = temp.path().join("provider-snapshot.json");
        fs::write(
            &snapshot_file,
            serde_json::json!({
                "model": "provider-custom-model",
                "effortLevel": "high"
            })
            .to_string(),
        )
        .unwrap();
        req.claude_settings_path = Some(snapshot_file.to_string_lossy().into_owned());
        let snapshot_catalog = read_agent_model_catalog_sync(req).unwrap();
        assert_eq!(
            snapshot_catalog.current_model.as_deref(),
            Some("provider-custom-model")
        );
        assert_eq!(snapshot_catalog.current_effort.as_deref(), Some("high"));
    }

    #[test]
    fn codex_honors_profile_overrides_visibility_hide_and_default_reasoning_level() {
        let temp = TempDir::new().unwrap();
        let codex_dir = temp.path().join(".codex");
        let project_dir = temp.path().join("repo");
        fs::create_dir_all(&codex_dir).unwrap();
        fs::create_dir_all(project_dir.join(".codex")).unwrap();

        fs::write(
            codex_dir.join("config.toml"),
            r#"
model = "gpt-5.4"
model_reasoning_effort = "medium"

[profiles.work]
model = "gpt-5.3-codex"
model_reasoning_effort = "xhigh"
"#,
        )
        .unwrap();
        fs::write(
            codex_dir.join("models_cache.json"),
            serde_json::json!({
                "models": [
                    {
                        "slug": "gpt-5.4",
                        "display_name": "GPT-5.4",
                        "visibility": "list",
                        "default_reasoning_level": "medium",
                        "supported_reasoning_levels": [{"effort": "low"}, {"effort": "medium"}, {"effort": "high"}]
                    },
                    {
                        "slug": "gpt-5.3-codex",
                        "display_name": "GPT-5.3 Codex",
                        "visibility": "hide",
                        "default_reasoning_level": "high",
                        "supported_reasoning_levels": [{"effort": "medium"}, {"effort": "high"}, {"effort": "xhigh"}]
                    },
                    {
                        "slug": "deprecated-hidden",
                        "display_name": "Hidden",
                        "visibility": "hide"
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();

        let mut req = request_for(AgentKind::Codex, &codex_dir);
        req.core.cwd = project_dir.to_string_lossy().into_owned();
        let base = read_agent_model_catalog_sync(req.clone()).unwrap();
        assert_eq!(base.current_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(base.models.len(), 1);
        assert_eq!(base.models[0].default_effort.as_deref(), Some("medium"));

        // Profile selects hidden active model (kept visible because it is current_model).
        req.codex_profile_name = Some("work".into());
        let profiled = read_agent_model_catalog_sync(req.clone()).unwrap();
        assert_eq!(profiled.current_model.as_deref(), Some("gpt-5.3-codex"));
        assert_eq!(profiled.current_effort.as_deref(), Some("xhigh"));
        assert_eq!(profiled.models.len(), 2);
        assert!(profiled.models.iter().any(|m| m.id == "gpt-5.3-codex" && m.default_effort.as_deref() == Some("high")));
        assert!(!profiled.models.iter().any(|m| m.id == "deprecated-hidden"));

        // Explicit -c config override beats profile.
        req.codex_config_overrides = vec!["model_reasoning_effort=\"low\"".into()];
        let overridden = read_agent_model_catalog_sync(req).unwrap();
        assert_eq!(overridden.current_effort.as_deref(), Some("low"));
    }

    #[test]
    fn parse_launch_args_scopes_flags_per_agent_so_claude_boolean_flags_do_not_swallow_overrides() {
        let claude_continue = parse_launch_args("-c --model opus", AgentKind::Claude);
        assert_eq!(claude_continue.model.as_deref(), Some("opus"));
        assert!(claude_continue.config_overrides.is_empty());

        let claude_print = parse_launch_args("-p --settings custom.json", AgentKind::Claude);
        assert_eq!(claude_print.settings_path.as_deref(), Some("custom.json"));
        assert!(claude_print.profile_name.is_none());

        let codex = parse_launch_args("-p work -c model_reasoning_effort=high --settings ignored.json", AgentKind::Codex);
        assert_eq!(codex.profile_name.as_deref(), Some("work"));
        assert_eq!(codex.config_overrides, vec!["model_reasoning_effort=high"]);
        assert!(codex.settings_path.is_none());
    }
}
