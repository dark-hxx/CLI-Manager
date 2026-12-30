//! 原生文档不是启动参数列表。只约束凭据、启动边界和 CLI-Manager 实际消费的字段。
use super::{Language, Tool, codex, config::model_name, documents::protected, platform};
use serde_json::Value;

pub(crate) const DOCUMENT_BYTES: usize = 512 * 1024;

fn credential(key: &str) -> bool {
    let k = key.to_ascii_lowercase().replace('-', "_");
    matches!(
        k.as_str(),
        "authorization"
            | "auth"
            | "token"
            | "password"
            | "secret"
            | "cookie"
            | "credentials"
            | "apikey"
            | "accesstoken"
            | "refreshtoken"
            | "privatekey"
    ) || [
        "api_key",
        "_token",
        "_password",
        "_secret",
        "_cookie",
        "private_key",
        "access_key",
        "_authorization",
    ]
    .iter()
    .any(|suffix| k.ends_with(suffix))
}

fn check_tree(value: &Value, path: &str, lang: Language) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, node) in map {
                let location = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                // MCP 服务名、工具名是用户定义的标识（如 get_token），不是认证字段。
                let identifier = node.is_object()
                    && (path == "mcp_servers"
                        || path.starts_with("mcp_servers.") && path.ends_with(".tools"));
                if !identifier && credential(key) && !node.is_boolean() && !node.is_null() {
                    return Err(format!(
                        "{}: {}",
                        lang.t(
                            "密钥请在 API 密钥页管理，移除字段",
                            "Remove credential field; use API keys"
                        ),
                        location
                    ));
                }
                check_tree(node, &location, lang)?;
            }
        }
        Value::Array(values) => {
            for (i, node) in values.iter().enumerate() {
                check_tree(node, &format!("{path}[{i}]"), lang)?;
            }
        }
        Value::String(s) if protected(s) => {
            return Err(format!(
                "{}: {path}",
                lang.t("检测到疑似凭据", "Possible credential")
            ));
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn validate(value: &Value, tool: Tool, lang: Language) -> Result<(), String> {
    check_tree(value, "", lang)?;
    let reject = |key: &str| {
        format!(
            "{}: {key}",
            lang.t(
                "配置值无效或与托管认证冲突",
                "Invalid setting or managed authentication conflict"
            )
        )
    };
    let Some(obj) = value.as_object() else {
        return Err(reject("root"));
    };
    for (key, v) in obj {
        let valid = match (tool, key.as_str()) {
            (_, "model") => v.as_str().is_some_and(model_name),
            (Tool::Codex, "model_provider") => v.as_str().is_some_and(codex::valid_id),
            (Tool::Codex, "model_providers") => codex::valid_table(v),
            (Tool::Codex, "features") => v.as_object().is_some_and(|map| {
                map.get("fast_mode").is_none_or(Value::is_boolean)
                    && map
                        .get("api_key_model_discovery")
                        .is_none_or(Value::is_boolean)
            }),
            (
                Tool::Codex,
                "base_url"
                | "openai_base_url"
                | "chatgpt_base_url"
                | "env_key"
                | "wire_api"
                | "requires_openai_auth"
                | "forced_login_method",
            ) => false,
            (Tool::Claude, "api_format") => v == "anthropic",
            (Tool::Claude, "env") => {
                let env = v.as_object().ok_or_else(|| reject("env"))?;
                let mut names = std::collections::HashSet::new();
                for (name, field) in env {
                    let Some(s) = field.as_str() else {
                        return Err(reject(&format!("env.{name}")));
                    };
                    let upper = name.to_ascii_uppercase();
                    if name.is_empty()
                        || name.contains(['=', '\0'])
                        || s.contains('\0')
                        || !names.insert(upper.clone())
                        || crate::terminal::reserved_env(&upper)
                        || matches!(
                            upper.as_str(),
                            "LD_PRELOAD"
                                | "CLAUDE_CONFIG_DIR"
                                | "CLAUDE_CODE_API_KEY_HELPER"
                                | "ANTHROPIC_CUSTOM_HEADERS"
                                | "CLAUDE_CODE_USE_BEDROCK"
                                | "CLAUDE_CODE_USE_VERTEX"
                                | "CLAUDE_CODE_USE_FOUNDRY"
                        )
                        || upper == "ANTHROPIC_BASE_URL"
                            && (name != &upper || platform::validate_url(s).is_err())
                        || upper == "ANTHROPIC_MODEL" && (name != &upper || !model_name(s))
                    {
                        return Err(reject(&format!("env.{name}")));
                    }
                }
                true
            }
            _ => true,
        };
        if !valid {
            return Err(reject(key));
        }
    }
    Ok(())
}

// 与 CLI-Manager materialize_codex_config 一致：不从来源 Home 带入信任与界面状态。
pub(super) fn remove_home_state(root: &mut Value) {
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    for key in ["notice", "windows_wsl_setup_acknowledged"] {
        obj.remove(key);
    }
    for (section, keys) in [
        ("tui", &["status_line", "model_availability_nux"][..]),
        ("hooks", &["state"][..]),
    ] {
        if let Some(table) = obj.get_mut(section).and_then(Value::as_object_mut) {
            let mut removed = false;
            for key in keys {
                removed |= table.remove(*key).is_some();
            }
            if removed && table.is_empty() {
                obj.remove(section);
            }
        }
    }
    if let Some(projects) = obj.get_mut("projects").and_then(Value::as_object_mut) {
        let count = projects.len();
        projects.retain(|_, v| {
            let Some(project) = v.as_object_mut() else {
                return true;
            };
            project.remove("trust_level").is_none() || !project.is_empty()
        });
        if count > 0 && projects.is_empty() {
            obj.remove("projects");
        }
    }
}
