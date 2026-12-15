//! 预览和启动共用同一份无密钥配置。公共配置是底，专属配置覆盖，受管字段只来自表单。
use super::{ClaudeRole, Language, Managed, Tool, native_protocol, platform, strip_one_m};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

pub(super) struct Effective {
    pub tool: Tool,
    pub root: Value,
}

impl Effective {
    pub fn preview(&self) -> Result<String, String> {
        if self.tool == Tool::Codex {
            toml::to_string_pretty(&self.root).map_err(|_| "Invalid TOML".into())
        } else {
            serde_json::to_string_pretty(&self.root).map_err(|_| "Invalid JSON".into())
        }
    }
}

fn dictionary(raw: &str) -> Option<BTreeMap<String, String>> {
    if raw.trim().is_empty() {
        return Some(BTreeMap::new());
    }
    serde_json::from_str(raw).ok()
}

fn merge(dst: &mut Value, src: Value) {
    if let (Some(base), Value::Object(items)) = (dst.as_object_mut(), &src) {
        for (key, val) in items {
            merge(base.entry(key).or_insert(Value::Null), val.clone());
        }
    } else {
        *dst = src;
    }
}

pub(crate) fn model_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "-_./:+@[]".contains(c))
}

fn public_header(name: &str, value: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && ![
            "authorization",
            "key",
            "token",
            "secret",
            "cookie",
            "credential",
            "password",
            "auth",
            "signature",
            "session",
        ]
        .iter()
        .any(|s| lower.contains(s))
        && !matches!(
            lower.as_str(),
            "host"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "proxy"
                | "upgrade"
                | "content-type"
                | "accept-encoding"
        )
        && value.len() <= 1024
        && value.bytes().all(|c| c.is_ascii_graphic() || c == b' ')
}

// 额外设置只接受非敏感的模型和交互参数，不能由配置文档另设端点、认证、命令或 Hook。
fn allowed_field(tool: Tool, key: &str, value: &Value) -> bool {
    match (tool, key) {
        (Tool::Codex, "model") => value.as_str().is_some_and(model_name),
        (
            Tool::Codex,
            "model_reasoning_effort"
            | "model_reasoning_summary"
            | "model_verbosity"
            | "personality"
            | "service_tier",
        )
        | (Tool::Claude, "effortLevel" | "language" | "outputStyle") => {
            value.as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 80
                    && s.chars().all(|c| c.is_alphanumeric() || " _-".contains(c))
            })
        }
        (
            Tool::Codex,
            "model_context_window" | "model_auto_compact_token_limit" | "tool_output_token_limit",
        )
        | (Tool::Claude, "cleanupPeriodDays") => value.as_u64().is_some_and(|v| v > 0),
        (
            Tool::Codex,
            "disable_response_storage"
            | "show_raw_agent_reasoning"
            | "hide_agent_reasoning"
            | "check_for_update_on_startup",
        )
        | (
            Tool::Claude,
            "alwaysThinkingEnabled" | "showTurnDuration" | "spinnerTipsEnabled" | "fastMode",
        ) => value.is_boolean(),
        (Tool::Codex, "tui") => value.as_object().is_some_and(|obj| {
            obj.iter().all(|(k, v)| {
                matches!(k.as_str(), "animations" | "notifications" | "show_tooltips")
                    && v.is_boolean()
            })
        }),
        (Tool::Claude, "env") => value.as_object().is_some_and(|obj| {
            obj.iter().all(|(k, v)| {
                matches!(
                    k.as_str(),
                    "ANTHROPIC_DEFAULT_OPUS_MODEL"
                        | "ANTHROPIC_DEFAULT_SONNET_MODEL"
                        | "ANTHROPIC_DEFAULT_HAIKU_MODEL"
                        | "ANTHROPIC_DEFAULT_FABLE_MODEL"
                        | "CLAUDE_CODE_SUBAGENT_MODEL"
                        | "MAX_THINKING_TOKENS"
                ) && v.as_str().is_some_and(model_name)
            })
        }),
        _ => false,
    }
}

pub(super) fn toml_model(raw: &str) -> Option<String> {
    let doc: toml::Table = toml::from_str(raw).ok()?;
    doc.get("model")?
        .as_str()
        .filter(|id| model_name(id))
        .map(str::to_owned)
}

fn extras(raw: &str, tool: Tool, lang: Language) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    let parsed: Option<Value> = match tool {
        Tool::Codex => toml::from_str(raw).ok(),
        Tool::Claude => serde_json::from_str(raw).ok(),
        _ => None,
    };
    let Some(value @ Value::Object(_)) = parsed else {
        return Err(lang
            .t(
                "配置格式错误：Codex 用 TOML，Claude 用 JSON 对象",
                "Expected Codex TOML or a Claude JSON object",
            )
            .into());
    };
    if !value
        .as_object()
        .is_some_and(|obj| obj.iter().all(|(k, v)| allowed_field(tool, k, v)))
    {
        return Err(lang
            .t(
                "额外配置包含不支持的字段或值；请只填写非敏感的模型和交互设置",
                "Unsupported setting. Use only supported non-secret model and UI options.",
            )
            .into());
    }
    Ok(value)
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) enum Layer {
    #[default]
    Effective,
    Common,
    Provider,
}

impl super::Provider {
    pub(crate) fn effective_models(&self, prefs: &super::Settings) -> Vec<String> {
        let Some(managed) = &self.managed else {
            return Vec::new();
        };
        let Ok(config) = managed.effective(self.tool, prefs.common(self.tool), prefs.lang) else {
            return Vec::new();
        };
        let mut models = Vec::new();
        let mut add = |value: &Value| {
            if let Some(id) = value.as_str() {
                let base = if self.tool == Tool::Claude {
                    strip_one_m(id)
                } else {
                    id
                };
                if !base.is_empty() && !models.iter().any(|v| v == base) {
                    models.push(base.to_owned());
                }
            }
        };
        add(&config.root["model"]);
        if self.tool == Tool::Claude {
            for role in ClaudeRole::ALL {
                add(&config.root["env"][role.key()]);
            }
        }
        models
    }

    pub(crate) fn preview_layer(
        &self,
        prefs: &super::Settings,
        layer: Layer,
    ) -> Result<String, String> {
        let Some(config) = &self.managed else {
            return self.preview(prefs);
        };
        let raw = match layer {
            Layer::Effective => return self.preview(prefs),
            Layer::Common => prefs.common(self.tool),
            Layer::Provider => &config.document,
        };
        let mut root = extras(raw, self.tool, prefs.lang)?;
        if layer == Layer::Provider && self.tool == Tool::Claude && !config.claude_roles.is_empty()
        {
            merge(&mut root, json!({"env": config.claude_roles}));
        }
        if root.as_object().is_some_and(Map::is_empty) {
            return Ok(String::new());
        }
        Effective {
            tool: self.tool,
            root,
        }
        .preview()
    }
}

impl Managed {
    pub(crate) fn preview_draft(
        &self,
        tool: Tool,
        common: &str,
        lang: Language,
    ) -> Result<String, String> {
        self.effective(tool, common, lang)?.preview()
    }

    pub(super) fn source_model(&self, tool: Tool, common: &str) -> String {
        if tool == Tool::Codex && self.model.is_empty() {
            return toml_model(&self.document)
                .or_else(|| {
                    if self.use_common {
                        toml_model(common)
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
        }
        self.model.clone()
    }

    pub(crate) fn request_model(&self, tool: Tool, common: &str) -> String {
        let model = self.source_model(tool, common);
        dictionary(&self.mapping)
            .and_then(|mut map| map.remove(&model))
            .unwrap_or(model)
    }

    pub(super) fn effective(
        &self,
        tool: Tool,
        common: &str,
        lang: Language,
    ) -> Result<Effective, String> {
        if self.protocol != native_protocol(tool) || self.protocol.is_empty() {
            return Err(lang.t("不支持的上游协议", "Unsupported protocol").into());
        }
        if !self.valid_roles(tool) {
            return Err(lang
                .t(
                    "Claude 角色模型或显示名称无效；请先指定请求模型。",
                    "Invalid Claude role model or label. Enter a request model first.",
                )
                .into());
        }
        if [
            common,
            &self.document,
            &self.headers,
            &self.mapping,
            &self.notes,
            &self.category,
            &self.website,
        ]
        .iter()
        .any(|v| v.len() > 32768)
        {
            return Err(lang.t("配置过长", "Configuration too large").into());
        }
        let base_url = self.base_url.trim_end_matches('/');
        if !self.base_url.is_empty()
            && (platform::validate_url(&self.base_url).is_err()
                || ["/models", "/responses", "/messages", "/chat/completions"]
                    .iter()
                    .any(|suffix| base_url.ends_with(suffix)))
        {
            return Err(lang
                .t(
                    "请填写 HTTPS 或本机回环基础地址，不含查询、认证或具体接口路径",
                    "Use an HTTPS or loopback base URL without credentials, query or operation suffix",
                )
                .into());
        }
        if !self.model.is_empty() && !model_name(&self.model) {
            return Err(lang.t("模型名称格式无效", "Invalid model name").into());
        }
        let mapping = dictionary(&self.mapping)
            .filter(|m| m.iter().all(|(k, v)| model_name(k) && model_name(v)))
            .ok_or_else(|| {
                lang.t(
                    "模型映射须为非空模型名之间的 JSON 键值对",
                    "Model mapping requires a JSON object of model names",
                )
            })?;
        let mut seen = HashSet::new();
        let mut headers = dictionary(&self.headers)
            .filter(|h| {
                h.iter()
                    .all(|(k, v)| public_header(k, v) && seen.insert(k.to_ascii_lowercase()))
            })
            .ok_or_else(|| {
                lang.t(
                    "请求头须为非敏感 JSON 字符串键值对，不能包含认证信息",
                    "Use non-sensitive JSON string headers only, without credentials",
                )
            })?;
        if !self.user_agent.trim().is_empty() {
            if seen.contains("user-agent") || !public_header("user-agent", &self.user_agent) {
                return Err(lang
                    .t("User-Agent 无效或重复", "Invalid or duplicate User-Agent")
                    .into());
            }
            headers.insert("User-Agent".into(), self.user_agent.trim().into());
        }
        let base = extras(common, tool, lang)?;
        let mut root = if self.use_common { base } else { json!({}) };
        merge(&mut root, extras(&self.document, tool, lang)?);
        // 仅投影到生效配置，不重写用户的 TOML，也不将映射目标二次映射。
        let selected = if tool == Tool::Codex && self.model.is_empty() {
            root["model"].as_str().unwrap_or_default()
        } else {
            &self.model
        };
        let model = mapping
            .get(selected)
            .map_or(selected, String::as_str)
            .to_owned();
        match tool {
            Tool::Codex => {
                root["model_provider"] = json!("fardock");
                root["model"] = json!(model);
                // Codex 直接拼接 /responses。只在裸域名时补 /v1，保留自定义网关路径。
                let endpoint = if url::Url::parse(base_url).is_ok_and(|u| u.path() == "/") {
                    format!("{base_url}/v1")
                } else {
                    base_url.to_owned()
                };
                let mut native = json!({
                    "name":"FarDock",
                    "base_url":endpoint,
                    "wire_api":"responses",
                    "env_key":"FARDOCK_PROVIDER_API_KEY",
                    "requires_openai_auth":false
                });
                if !headers.is_empty() {
                    native["http_headers"] = json!(headers)
                }
                root["model_providers"] = json!({"fardock":native});
                // 同样的参数必须能通过 Windows 的 .exe 和 npm .cmd 启动路径。
                super::launch::codex_args(&root).map_err(|_| {
                    lang.t(
                        "配置过长或包含 Windows 命令行不支持的字符",
                        "Configuration too large or unsupported characters for Windows",
                    )
                })?;
            }
            Tool::Claude => {
                let mut env = Map::new();
                for (name, value) in &self.claude_roles {
                    env.insert(name.clone(), json!(value));
                }
                // Anthropic SDK 自带 /v1/messages；避免用户填写的 /v1 重复。
                env.insert(
                    "ANTHROPIC_BASE_URL".into(),
                    json!(base_url.strip_suffix("/v1").unwrap_or(base_url)),
                );
                env.insert("ANTHROPIC_MODEL".into(), json!(model));
                if !headers.is_empty() {
                    env.insert(
                        "ANTHROPIC_CUSTOM_HEADERS".into(),
                        json!(
                            headers
                                .into_iter()
                                .map(|(k, v)| format!("{k}: {v}"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        ),
                    );
                }
                root["model"] = json!(model);
                merge(&mut root, json!({"env":env}));
            }
            _ => return Err("Unsupported CLI".into()),
        }
        Ok(Effective { tool, root })
    }
}
