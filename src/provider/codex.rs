//! Codex 以 model_provider 标识线程，不能把它当作工作区目录 ID 或认证来源。
use super::{Language, Tool, config::LayerPreview};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

// 与原版新建表单的空模板兼容；已有配置和历史记录都有更高优先级。
pub(super) const TEMPLATE_ID: &str = "custom";

/// 只认交互式 resume 的第一个位置参数。不能把提示词、exec resume 或选项值当会话。
pub(super) fn resume_uuid(args: &[String]) -> Option<String> {
    let mut words = args.iter().map(String::as_str);
    let mut resume = false;
    while let Some(word) = words.next() {
        match word {
            "--no-alt-screen"
            | "--no-daemon"
            | "--search"
            | "--full-auto"
            | "--dangerously-bypass-approvals-and-sandbox" => {}
            "--sandbox" | "-s" | "--ask-for-approval" | "-a" | "--enable" | "--disable"
            | "--add-dir" | "--image" | "-i" => {
                words.next()?;
            }
            "resume" if !resume => resume = true,
            id if resume && crate::session_history::valid_id(id) => {
                return Some(id.to_ascii_lowercase());
            }
            _ => return None,
        }
    }
    None
}

// 合并时记录归属，不在详情页重复解析 TOML 或重新计算模型映射。
pub(super) struct Sources {
    id: &'static str,
    pub model: &'static str,
    pub legacy_storage: bool,
}

impl Sources {
    pub(super) fn new(common: &Value, document: &Value, lang: Language) -> Self {
        let source = |key: &str| {
            if document.get(key).is_some() {
                lang.t("供应商配置", "Provider")
            } else if common.get(key).is_some() {
                lang.t("类型通用", "Common")
            } else {
                lang.t("默认", "Default")
            }
        };
        Self {
            id: if document.get("model_provider").is_some()
                || common.get("model_provider").is_some()
            {
                source("model_provider")
            } else {
                source("model_providers")
            },
            model: source("model"),
            legacy_storage: [common, document]
                .iter()
                .any(|v| v.get("disable_response_storage").is_some()),
        }
    }

    pub(super) fn describe(
        self,
        preview: &mut LayerPreview,
        root: &Value,
        lang: Language,
    ) -> Result<(), String> {
        let id = root["model_provider"]
            .as_str()
            .ok_or("Missing provider ID")?;
        let table = &root["model_providers"][id];
        let form = lang.t("供应商", "Provider form");
        let model = root["model"].as_str().unwrap_or_default();
        preview.fields = vec![
            (
                lang.t("API 基础 URL", "API base URL"),
                table["base_url"].as_str().unwrap_or_default().into(),
                form,
            ),
            ("model_provider", id.into(), self.id),
            (
                lang.t("请求模型", "Requested model"),
                model.into(),
                self.model,
            ),
            (
                lang.t("认证方式", "Authentication"),
                format!(
                    "API Key · {}",
                    table["env_key"].as_str().unwrap_or_default()
                ),
                "CLI-Manager",
            ),
        ];
        Ok(())
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !matches!(id, "openai" | "ollama" | "lmstudio" | "amazon-bedrock")
}

// 允许引用专用 API 密钥变量，不能把密钥写到 PATH、代理或其他程序控制变量。
fn valid_key_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && (name == "API_KEY" || name.ends_with("_API_KEY"))
}

pub(super) fn valid_table(value: &Value) -> bool {
    let Some(providers) = value.as_object().filter(|p| !p.is_empty()) else {
        return false;
    };
    providers.iter().all(|(id, provider)| {
        valid_id(id)
            && provider.as_object().is_some_and(|table| {
                table.iter().all(|(key, value)| match key.as_str() {
                    "name" => value
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 128),
                    "wire_api" => value == "responses",
                    "requires_openai_auth" | "supports_websockets" => value.is_boolean(),
                    "base_url" | "model_catalog_url" => value
                        .as_str()
                        .is_some_and(|s| super::platform::validate_url(s).is_ok()),
                    "env_key" => value.as_str().is_some_and(valid_key_name),
                    "auth"
                    | "aws"
                    | "experimental_bearer_token"
                    | "env_http_headers"
                    | "query_params" => false,
                    "http_headers" => value.as_object().is_some_and(|map| {
                        map.iter().all(|(name, v)| {
                            v.as_str()
                                .is_some_and(|v| super::config::public_header(name, v))
                        })
                    }),
                    _ => true,
                })
            })
    })
}

pub(super) fn project(
    root: &mut Value,
    provider_id: u64,
    base_url: &str,
    headers: BTreeMap<String, String>,
    lang: Language,
) -> Result<(), String> {
    let selector = root["model_provider"].as_str().map(str::to_owned);
    let (id, mut native) = match root["model_providers"].as_object_mut() {
        Some(tables) => {
            let id = selector
                .or_else(|| tables.keys().next().filter(|_| tables.len() == 1).cloned())
                .ok_or_else(|| {
                    lang.t(
                        "存在多个供应商表，请用 model_provider 指定一个",
                        "Multiple provider tables. Select one with model_provider.",
                    )
                    .to_owned()
                })?;
            let table = tables.remove(&id).ok_or_else(|| {
                lang.t(
                    "model_provider 未匹配到对应的 model_providers 表",
                    "No model_providers table matches model_provider.",
                )
                .to_owned()
            })?;
            (id, table)
        }
        None => (selector.unwrap_or_else(|| TEMPLATE_ID.into()), json!({})),
    };
    // Codex 直接拼接 /responses。仅裸域名补 /v1，不能从专属文档重定向托管密钥。
    let endpoint = if url::Url::parse(base_url).is_ok_and(|u| u.path() == "/") {
        format!("{base_url}/v1")
    } else {
        base_url.to_owned()
    };
    let catalog = format!("{endpoint}/models");
    if native["base_url"].as_str().is_some_and(|url| {
        let url = url.trim_end_matches('/');
        url != endpoint && url != base_url
    }) || native["model_catalog_url"]
        .as_str()
        .is_some_and(|url| url != catalog)
    {
        return Err(lang
            .t(
                "专属配置的 base_url 须匹配表单地址，model_catalog_url 只能指向该地址的 /models",
                "Match base_url to the form and use its /models endpoint for model_catalog_url",
            )
            .into());
    }
    if native["name"].is_null() {
        native["name"] = json!(id);
    }
    native["base_url"] = json!(endpoint);
    native["wire_api"] = json!(super::native_protocol(Tool::Codex));
    if native["env_key"].is_null() {
        native["env_key"] = json!(format!("CLI_MANAGER_PROVIDER_{provider_id:016X}_API_KEY"));
    }
    // 即使已有 env_key，原生 TUI 在此值为 true 时仍会先要求登录 ChatGPT。
    native["requires_openai_auth"] = json!(false);
    // 原生 CLI 会深合并同名表，不能让模型发现沿用另一个端点的目录地址。
    if root["features"]["api_key_model_discovery"].is_null() {
        root["features"]["api_key_model_discovery"] = json!(!native["model_catalog_url"].is_null());
    }
    if !endpoint.is_empty() {
        native["model_catalog_url"] = json!(catalog);
    }
    if !headers.is_empty() {
        let mut custom = native["http_headers"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (name, value) in headers {
            custom.retain(|k, _| !k.eq_ignore_ascii_case(&name));
            custom.insert(name, json!(value));
        }
        native["http_headers"] = Value::Object(custom);
    }
    root["model_provider"] = json!(id);
    root["model_providers"] = json!({(id):native});
    Ok(())
}

// profile 覆盖 base_url 但不会清除旧的 Header、认证和查询参数。只读检查本机同名表，
// 不将原生配置的凭据带到本次绑定的地址，也不在错误里回显配置。
pub(super) fn check_native(
    id: &str,
    home: Option<&Path>,
    project: &Path,
    body: &mut String,
    lang: Language,
) -> Result<()> {
    let unreadable = lang.t(
        "无法安全检查 Codex 配置，请检查 CLI Home 和项目的 config.toml",
        "Cannot check Codex settings. Check CLI Home and the project config.toml.",
    );
    let dir = crate::model::cli_home::config_dir(Tool::Codex, home).context(unreadable)?;
    for (root, profile) in [(dir, Some(body)), (project.join(".codex"), None)] {
        let path = root.join("config.toml");
        #[cfg(not(target_os = "macos"))]
        if !path.try_exists().context(unreadable)? {
            continue;
        }
        let Some(bytes) = super::read_native(&path).ok().context(unreadable)? else {
            #[cfg(target_os = "macos")]
            continue;
            #[cfg(not(target_os = "macos"))]
            anyhow::bail!(unreadable);
        };
        check_document(id, bytes, profile, lang)?;
    }
    Ok(())
}

pub(super) fn check_document(
    id: &str,
    bytes: Vec<u8>,
    profile: Option<&mut String>,
    lang: Language,
) -> Result<()> {
    let bytes = zeroize::Zeroizing::new(bytes);
    let config: toml::Table = toml::from_slice(&bytes).ok().context(lang.t(
        "无法安全检查 Codex 配置，请检查 CLI Home 和项目的 config.toml",
        "Cannot check Codex settings. Check CLI Home and the project config.toml.",
    ))?;
    let Some(table) = config
        .get("model_providers")
        .and_then(|v| v.get(id))
        .and_then(|v| v.as_table())
    else {
        return Ok(());
    };
    let conflict = [
        "auth",
        "aws",
        "env_http_headers",
        "http_headers",
        "query_params",
    ]
    .iter()
    .filter_map(|field| table.get(*field))
    .any(|value| !value.as_table().is_some_and(|t| t.is_empty()));
    let error = lang.t(
        "Codex 同名配置另有认证、请求头或查询参数，请使用原 CLI 配置或独立的 CLI Home",
        "Conflicting Codex auth, headers or query parameters. Use the original CLI settings or a separate CLI Home.",
    );
    ensure!(!conflict, error);
    // 只允许本机 Home 同表同端点的静态令牌。显式遮蔽深合并值，仍由托管 env_key 认证。
    const BEARER: &str = "experimental_bearer_token";
    if let Some(token) = table.get(BEARER) {
        let body = profile.context(error)?;
        let mut doc: toml::Table = toml::from_str(body).ok().context(error)?;
        let managed = doc
            .get_mut("model_providers")
            .and_then(|v| v.get_mut(id))
            .and_then(toml::Value::as_table_mut)
            .context(error)?;
        let endpoint = table
            .get("base_url")
            .and_then(|v| v.as_str())
            .context(error)?;
        ensure!(
            token.is_str()
                && managed.get("env_key").is_some_and(|v| v.is_str())
                && managed.get("base_url").and_then(|v| v.as_str())
                    == Some(endpoint.trim_end_matches('/')),
            error
        );
        managed.insert(BEARER.into(), toml::Value::String(String::new()));
        *body = toml::to_string(&doc).ok().context(error)?;
    }
    Ok(())
}
