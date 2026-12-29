//! 全局配置与进程专属 profile 的认证方式不同；二者共用模型、端点和来源检查。
use super::files::Contents;
use crate::{
    model::{Language, Provider, Tool},
    provider::{ClaudeRole, Managed},
    subagents::setup::Fields,
};
use serde_json::{Map, Value, value::to_raw_value};
use toml_edit::{DocumentMut, Item, Table};

fn json<'a>(current: &'a Contents, name: &str) -> &'a str {
    current
        .get(name)
        .map_or("{}", |s| s.trim_start_matches('\u{feff}'))
}

fn config(current: &Contents) -> &str {
    current
        .get("config.toml")
        .map_or("", |s| s.trim_start_matches('\u{feff}'))
}

fn claude_owned(name: &str) -> bool {
    matches!(
        name,
        "ANTHROPIC_BASE_URL"
            | "ANTHROPIC_API_KEY"
            | "ANTHROPIC_AUTH_TOKEN"
            | "ANTHROPIC_MODEL"
            | "ANTHROPIC_SMALL_FAST_MODEL"
            | "ANTHROPIC_CUSTOM_HEADERS"
            | "MAX_THINKING_TOKENS"
    ) || ClaudeRole::ALL
        .iter()
        .any(|role| role.key() == name || role.label_key().as_deref() == Some(name))
}

fn claude_env(
    live: &str,
    effective: &Value,
    token: bool,
    secret: &str,
) -> Option<Map<String, Value>> {
    let root = serde_json::from_str::<Fields>(live).ok()?.0;
    if root.contains_key("apiKeyHelper") {
        return None;
    }
    let raw = root.get("env").map_or("{}", |v| v.get());
    let fields = serde_json::from_str::<Fields>(raw).ok()?.0;
    let mut env = Map::new();
    for (name, value) in fields {
        let upper = name.to_ascii_uppercase();
        let value: Value = serde_json::from_str(value.get()).ok()?;
        if matches!(
            upper.as_str(),
            "CLAUDE_CODE_USE_BEDROCK"
                | "CLAUDE_CODE_USE_VERTEX"
                | "CLAUDE_CODE_USE_FOUNDRY"
                | "CLAUDE_CODE_API_KEY_HELPER"
        ) && !matches!(value.as_str(), Some("" | "false" | "0"))
        {
            return None;
        }
        if !claude_owned(&upper) {
            env.insert(name, value);
        }
    }
    for (name, value) in effective["env"].as_object()? {
        if claude_owned(name) {
            env.insert(name.clone(), value.clone());
        }
    }
    let name = if token {
        "ANTHROPIC_AUTH_TOKEN"
    } else {
        "ANTHROPIC_API_KEY"
    };
    env.insert(name.into(), Value::String(secret.into()));
    Some(env)
}

fn claude(current: &Contents, effective: &Value, token: bool, secret: &str) -> Option<Contents> {
    let raw = json(current, "settings.json");
    let env = claude_env(raw, effective, token, secret)?;
    let mut root = serde_json::from_str::<Fields>(raw).ok()?.0;
    // 不从供应商文档移植权限、Hook 或其他程序的环境。保留目标未知字段的原始 JSON。
    let env = to_raw_value(&env).ok()?;
    let model = to_raw_value(&effective["model"]).ok()?;
    root.insert("env".into(), &env);
    if root.contains_key("model") {
        root.insert("model".into(), &model);
    }
    let text = serde_json::to_string_pretty(&root).ok()? + "\n";
    Some(Contents::from([("settings.json".into(), text)]))
}

fn codex_auth(raw: &str, secret: &str) -> Option<String> {
    let mut auth = serde_json::from_str::<Fields>(raw).ok()?.0;
    for key in ["auth", "api_key", "tokens", "last_refresh"] {
        auth.remove(key);
    }
    let key = to_raw_value(secret).ok()?;
    let mode = to_raw_value("apikey").ok()?;
    auth.insert("auth_mode".into(), &mode);
    auth.insert("OPENAI_API_KEY".into(), &key);
    Some(serde_json::to_string_pretty(&auth).ok()? + "\n")
}

// 按键合并已筛选的配置，保留未声明配置及注释；对结构冲突不作猜测。
fn merge(target: &mut Table, source: &Table) -> Option<()> {
    for (name, item) in source.iter() {
        if let Some(existing) = target.get_mut(name) {
            if let (Some(old), Some(new)) = (existing.as_table_mut(), item.as_table()) {
                merge(old, new)?;
                continue;
            }
            if existing.is_table_like() || item.is_table_like() {
                return None;
            }
            let mut replacement = item.clone();
            if let (Some(old), Some(new)) = (existing.as_value(), replacement.as_value_mut()) {
                *new.decor_mut() = old.decor().clone();
            }
            *existing = replacement;
        } else {
            target.insert(name, item.clone());
        }
    }
    Some(())
}

fn codex_target(raw: &str) -> Option<DocumentMut> {
    let doc = raw.parse::<DocumentMut>().ok()?;
    if doc.contains_key("profile")
        || doc.contains_key("openai_base_url")
        || doc
            .get("cli_auth_credentials_store")
            .is_some_and(|v| v.as_str() != Some("file"))
        || doc
            .get("forced_login_method")
            .is_some_and(|v| v.as_str() != Some("api"))
    {
        return None;
    }
    Some(doc)
}

// 全局应用不等同于把供应商文档整体搬进本机。只投影路由和模型参数，
// 不转移来源的 MCP、Hook、项目授权、登录状态或任意可执行选项。
fn codex_source(effective: &Value) -> Option<DocumentMut> {
    let selected = effective["model_provider"].as_str()?;
    let mut source = effective.clone();
    source
        .as_object_mut()?
        .retain(|name, v| match name.as_str() {
            "model"
            | "model_provider"
            | "model_reasoning_effort"
            | "model_reasoning_summary"
            | "model_verbosity"
            | "service_tier"
            | "personality" => v.is_string(),
            "model_context_window" | "model_auto_compact_token_limit" => v.is_u64(),
            "features" | "tui" => {
                let fields: &[&str] = if name == "features" {
                    &[
                        "api_key_model_discovery",
                        "fast_mode",
                        "enable_request_compression",
                    ]
                } else {
                    &["animations"]
                };
                if let Some(table) = v.as_object_mut() {
                    table.retain(|key, value| fields.contains(&key.as_str()) && value.is_boolean());
                    !table.is_empty()
                } else {
                    false
                }
            }
            "model_providers" => true,
            _ => false,
        });
    let table = source["model_providers"][selected].as_object_mut()?;
    table.retain(|name, value| match name.as_str() {
        "name"
        | "base_url"
        | "model_catalog_url"
        | "wire_api"
        | "http_headers"
        | "supports_websockets" => true,
        "request_max_retries"
        | "stream_max_retries"
        | "stream_idle_timeout_ms"
        | "websocket_connect_timeout_ms" => value.is_u64(),
        _ => false,
    });
    // 外部 CLI 不继承应用按进程注入的 env_key。全局只使用本机 auth.json。
    table.insert("requires_openai_auth".into(), Value::Bool(true));
    toml::to_string_pretty(&source).ok()?.parse().ok()
}

fn codex(current: &Contents, effective: &Value, secret: &str) -> Option<Contents> {
    let mut target = codex_target(config(current))?;
    let mut source = codex_source(effective)?;
    let selected = effective["model_provider"].as_str()?;
    let mut tables = source.remove("model_providers")?;
    let active = tables.as_table_mut()?.remove(selected)?;
    for key in ["base_url", "wire_api", "requires_openai_auth", "env_key"] {
        target.remove(key);
    }
    merge(target.as_table_mut(), source.as_table())?;
    // 选中表整体更换，避免旧认证、请求头或查询参数随同名表转发到新端点。
    // 其他表可能仍被本机 profiles 引用，不能跟着清空。
    if !target.contains_key("model_providers") {
        let mut providers = Table::new();
        providers.set_implicit(true);
        target["model_providers"] = Item::Table(providers);
    }
    target["model_providers"]
        .as_table_mut()?
        .insert(selected, active);
    let config = target.to_string();
    config.parse::<DocumentMut>().ok()?;
    let auth = codex_auth(json(current, "auth.json"), secret)?;
    Some(Contents::from([
        ("config.toml".into(), config),
        ("auth.json".into(), auth),
    ]))
}

fn managed<'a>(
    provider: &'a Provider,
    common: &str,
    lang: Language,
) -> Result<(&'a Managed, Value), String> {
    let Some(m) = provider.managed.as_ref().filter(|_| provider.ready(common)) else {
        return Err(lang
            .t(
                "请选择已就绪的托管供应商",
                "Select a ready managed provider",
            )
            .into());
    };
    let effective = m.effective(provider.tool, provider.id, common, lang)?;
    Ok((m, effective.root))
}

pub(crate) fn project(
    provider: &Provider,
    common: &str,
    current: &Contents,
    lang: Language,
) -> Result<Contents, String> {
    let (m, effective) = managed(provider, common, lang)?;
    let key = m
        .unlock(provider.tool)
        .map_err(|_| lang.t("密钥不可用，请重新输入", "Re-enter the provider key"))?;
    let result = match provider.tool {
        Tool::Codex => {
            let next = codex(current, &effective, &key);
            if let Some(files) = &next {
                // 本机配置仍会被托管 profile 深合并。全局应用不能反过来让项目无法启动。
                let id = effective["model_provider"]
                    .as_str()
                    .ok_or("Missing provider ID")?;
                crate::provider::codex::check_document(
                    id,
                    files["config.toml"].as_bytes().to_vec(),
                    None,
                    lang,
                )
                .map_err(|_| lang.t(
                    "全局请求头或认证与同名项目配置冲突，请仅用于项目启动或选择其他供应商。",
                    "Global headers or authentication conflict with managed projects. Use this provider for project launches only or choose another provider.",
                ))?;
            }
            next
        }
        Tool::Claude => claude(current, &effective, m.claude_token, &key),
        _ => None,
    };
    let invalid = lang.t(
        "CLI Home 文件无效，或存在冲突的认证、Profile 或云服务设置。未修改文件。",
        "Invalid CLI Home files or conflicting authentication, profile or cloud settings. No files changed.",
    );
    result.ok_or_else(|| invalid.to_owned())
}

fn codex_matches(current: &Contents, effective: &Value, secret: &str) -> Option<bool> {
    let raw = config(current);
    codex_target(raw)?;
    let root: Value = toml::from_str(raw).ok()?;
    let id = effective["model_provider"].as_str()?;
    let actual = &root["model_providers"][id];
    let expected = &effective["model_providers"][id];
    if root["model_provider"] != id
        || root["model"] != effective["model"]
        || actual["base_url"] != expected["base_url"]
        || actual
            .get("model_catalog_url")
            .is_some_and(|v| v != &expected["model_catalog_url"])
        || actual["http_headers"] != expected["http_headers"]
        || actual.get("wire_api").is_some_and(|v| v != "responses")
        || ["env_key", "auth", "aws", "query_params", "env_http_headers"]
            .iter()
            .any(|k| actual.get(*k).is_some())
    {
        return Some(false);
    }
    if let Some(value) = actual.get("experimental_bearer_token") {
        return Some(value == secret && actual["requires_openai_auth"] != true);
    }
    let raw = json(current, "auth.json");
    serde_json::from_str::<Fields>(raw).ok()?;
    let auth: Value = serde_json::from_str(raw).ok()?;
    Some(
        actual["requires_openai_auth"] == true
            && auth["OPENAI_API_KEY"] == secret
            && auth.get("auth_mode").is_none_or(|mode| mode == "apikey"),
    )
}

/// 仅判断文件中的实际路由和认证是否匹配。外部环境变量、运行中会话不在此范围内。
pub(crate) fn matches(
    provider: &Provider,
    common: &str,
    current: &Contents,
    lang: Language,
) -> bool {
    let Ok((m, effective)) = managed(provider, common, lang) else {
        return false;
    };
    let Ok(key) = m.unlock(provider.tool) else {
        return false;
    };
    match provider.tool {
        Tool::Codex => codex_matches(current, &effective, &key) == Some(true),
        Tool::Claude => {
            let raw = json(current, "settings.json");
            let Some(expected) = claude_env(raw, &effective, m.claude_token, &key) else {
                return false;
            };
            serde_json::from_str::<Value>(raw).is_ok_and(|root| {
                root["env"].as_object() == Some(&expected)
                    && root.get("model").is_none_or(|v| v == &effective["model"])
            })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codex_merges_selected_provider_without_inheriting_trust_or_old_credentials() {
        let managed = Managed {
            model: "base".into(),
            mapping: r#"{"base":"effective"}"#.into(),
            base_url: "https://relay.invalid/v1".into(),
            document: r#"
model_provider = "team"
[model_providers.team]
env_key = "TEAM_API_KEY"
[hooks.state]
review = "source"
[hooks.definitions]
command = "do-not-install"
[mcp_servers.example]
command = "do-not-install"
[projects.example]
trust_level = "trusted"
[tui]
status_line = ["ignored"]
animations = true
"#
            .into(),
            ..Managed::new(Tool::Codex)
        };
        let effective = managed
            .effective(Tool::Codex, 7, "service_tier = 'fast'", Language::English)
            .unwrap()
            .root;
        let before = Contents::from([
            (
                "config.toml".into(),
                r#"model = "old" # keep this
model_provider = "other"
[model_providers.other]
name = "Existing"
[model_providers.team]
experimental_bearer_token = "stale"
[hooks.state]
review = "local"
[projects.example]
trust_level = "untrusted"
[tui]
status_line = ["local"]
"#
                .into(),
            ),
            (
                "auth.json".into(),
                r#"{"auth_mode":"chatgpt","tokens":{"id_token":"old"},"keep":true}"#.into(),
            ),
        ]);
        let after = codex(&before, &effective, "synthetic").unwrap();
        let config = &after["config.toml"];
        let mut profile = toml::to_string(&effective).unwrap();
        crate::provider::codex::check_document(
            "team",
            config.as_bytes().to_vec(),
            Some(&mut profile),
            Language::English,
        )
        .unwrap();
        assert!(config.contains("# keep this"));
        assert!(!config.contains("stale") && !config.contains("synthetic"));
        assert!(!config.contains("do-not-install"));
        let doc: Value = toml::from_str(config).unwrap();
        assert_eq!(doc["model"], "effective");
        assert_eq!(doc["model_provider"], "team");
        assert_eq!(doc["service_tier"], "fast");
        assert_eq!(doc["model_providers"]["other"]["name"], "Existing");
        assert_eq!(doc["model_providers"]["team"]["requires_openai_auth"], true);
        assert!(doc["model_providers"]["team"].get("env_key").is_none());
        assert_eq!(doc["hooks"]["state"]["review"], "local");
        assert_eq!(doc["projects"]["example"]["trust_level"], "untrusted");
        assert_eq!(
            doc["tui"],
            json!({"status_line":["local"],"animations":true})
        );
        let auth: Value = serde_json::from_str(&after["auth.json"]).unwrap();
        assert_eq!(
            auth,
            json!({"auth_mode":"apikey","OPENAI_API_KEY":"synthetic","keep":true})
        );
        assert_eq!(codex_matches(&after, &effective, "synthetic"), Some(true));
        assert_eq!(codex_matches(&after, &effective, "different"), Some(false));
        assert_eq!(codex(&after, &effective, "synthetic").unwrap(), after);
    }

    #[test]
    fn claude_replaces_only_managed_fields_and_switches_auth_mode() {
        let effective = json!({
            "model":"primary",
            "hooks":{"new":true},
            "env":{"ANTHROPIC_MODEL":"primary","ANTHROPIC_DEFAULT_OPUS_MODEL":"opus","UNRELATED":"ignored"}
        });
        let before = Contents::from([("settings.json".into(), r#"{
            "hooks":{"local":true},
            "model":"old",
            "env":{"ANTHROPIC_AUTH_TOKEN":"stale","ANTHROPIC_DEFAULT_HAIKU_MODEL":"stale","UNRELATED":"kept"}
        }"#.into())]);
        let after = claude(&before, &effective, false, "fixture").unwrap();
        let doc: Value = serde_json::from_str(&after["settings.json"]).unwrap();
        assert_eq!(
            doc["env"],
            json!({
                "ANTHROPIC_API_KEY":"fixture", "ANTHROPIC_MODEL":"primary", "ANTHROPIC_DEFAULT_OPUS_MODEL":"opus", "UNRELATED":"kept"
            })
        );
        assert_eq!(doc["model"], "primary");
        assert_eq!(doc["hooks"], json!({"local":true}));
        assert_eq!(claude(&after, &effective, false, "fixture").unwrap(), after);
    }

    #[test]
    fn conflicted_or_malformed_destinations_cannot_be_projected() {
        for raw in [
            "[bad",
            "profile='named'",
            "cli_auth_credentials_store='keyring'",
        ] {
            assert!(codex_target(raw).is_none());
        }
        for raw in [
            r#"{"apiKeyHelper":"cmd"}"#,
            r#"{"env":{},"env":{}}"#,
            r#"{"env": {"A":"first","A":"last"}}"#,
            r#"{"env":{"CLAUDE_CODE_USE_VERTEX":"1"}}"#,
        ] {
            assert!(claude_env(raw, &json!({"env":{}}), true, "fixture").is_none());
        }
        assert!(codex_auth(r#"{"OPENAI_API_KEY":"x","OPENAI_API_KEY":"y"}"#, "fixture").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn codex_global_apply_cannot_break_managed_launch_with_conflicting_headers() {
        let mut managed = Managed {
            model: "primary".into(),
            base_url: "https://relay.invalid/v1".into(),
            headers: r#"{"X-Client":"desktop"}"#.into(),
            ..Managed::new(Tool::Codex)
        };
        assert!(managed.import_key(Tool::Codex, "Example", "mock-key", true, true));
        let provider = Provider {
            id: 1,
            name: "Example".into(),
            tool: Tool::Codex,
            target: String::new(),
            managed: Some(managed),
        };
        let error = project(&provider, "", &Contents::new(), Language::English).unwrap_err();
        assert!(error.contains("Global headers"));
    }

    #[cfg(windows)]
    #[test]
    fn global_identity_requires_a_working_key_bound_to_the_exact_endpoint() {
        for tool in [Tool::Codex, Tool::Claude] {
            let mut managed = Managed {
                model: "primary".into(),
                base_url: "https://relay.invalid/v1".into(),
                ..Managed::new(tool)
            };
            assert!(managed.import_key(tool, "Test", "mock-key", true, true));
            let mut provider = Provider {
                id: 1,
                name: "Example".into(),
                tool,
                target: String::new(),
                managed: Some(managed),
            };
            let live = project(&provider, "", &Contents::new(), Language::English).unwrap();
            assert!(matches(&provider, "", &live, Language::English));
            provider.managed.as_mut().unwrap().base_url = "https://other.invalid/v1".into();
            assert!(!matches(&provider, "", &live, Language::English));
            assert!(project(&provider, "", &live, Language::English).is_err());
        }
    }
}
