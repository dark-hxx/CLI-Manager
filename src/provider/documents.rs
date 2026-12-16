use super::{Language, Managed, Settings, Tool, codex, config::extras};
use serde_json::{Value, json};

pub(super) fn protected(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    [
        "bearer ",
        "-----begin private key",
        "access_token=",
        "access_token =",
        "refresh_token=",
        "refresh_token =",
        "api_key=",
        "api_key =",
    ]
    .iter()
    .any(|s| lower.contains(s))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| word.starts_with("sk-"))
}

impl Managed {
    pub(crate) fn template(&self, tool: Tool, common: &str) -> String {
        if tool == Tool::Claude {
            let mut root = json!({"env":self.claude_roles,"api_format":"anthropic"});
            if !self.model.is_empty() {
                root["env"]["ANTHROPIC_MODEL"] = json!(self.model);
            }
            if !self.base_url.is_empty() {
                root["env"]["ANTHROPIC_BASE_URL"] = json!(self.base_url);
            }
            return serde_json::to_string_pretty(&root).unwrap_or_default();
        }
        let mut doc = toml_edit::DocumentMut::new();
        let shared: Value = if self.use_common {
            toml::from_str(common).unwrap_or_default()
        } else {
            Value::Null
        };
        let id = shared["model_provider"].as_str().or_else(|| {
            shared["model_providers"]
                .as_object()
                .filter(|tables| tables.len() == 1)?
                .keys()
                .next()
                .map(String::as_str)
        });
        if id.is_none() && shared["model_providers"].is_null() {
            doc["model_provider"] = toml_edit::value(codex::TEMPLATE_ID);
        }
        if !self.model.is_empty() {
            doc["model"] = toml_edit::value(&self.model);
        }
        if id.is_none() && shared["model_providers"].is_object() {
            return doc.to_string();
        }
        let id = id.unwrap_or(codex::TEMPLATE_ID);
        let mut provider = toml_edit::Table::new();
        if shared["model_providers"][id].is_null() {
            provider["name"] = toml_edit::value(id);
            provider["wire_api"] = toml_edit::value(&self.protocol);
            // The source mirrors CLI-Manager. Managed launches project API key auth separately.
            provider["requires_openai_auth"] = toml_edit::value(true);
        }
        if !self.base_url.is_empty() {
            provider["base_url"] = toml_edit::value(&self.base_url);
        }
        if !provider.is_empty() {
            let mut providers = toml_edit::Table::new();
            providers.set_implicit(true);
            providers[id] = toml_edit::Item::Table(provider);
            doc["model_providers"] = toml_edit::Item::Table(providers);
        }
        doc.to_string()
    }

    pub(crate) fn source(&self, tool: Tool, common: &str, auth: bool) -> String {
        if auth {
            let mut metadata = json!({});
            if serde_json::from_str::<Value>(&self.auth_document)
                .is_ok_and(|v| v["auth_mode"] == "apikey")
            {
                metadata["auth_mode"] = json!("apikey");
            }
            if !self.keys.is_empty() {
                metadata["OPENAI_API_KEY"] = json!("***");
            }
            return serde_json::to_string_pretty(&metadata).unwrap_or_default();
        }
        if self.document.trim().is_empty() {
            self.template(tool, common)
        } else {
            self.document.clone()
        }
    }

    pub(super) fn check_auth(&self, tool: Tool, lang: Language) -> Result<(), String> {
        let raw = &self.auth_document;
        if raw.is_empty() {
            return Ok(());
        }
        if tool == Tool::Codex
            && raw.len() <= 32768
            && serde_json::from_str::<Value>(raw).ok().is_some_and(|v| {
                v.as_object().is_some_and(|o| {
                    o.iter().all(|(k, v)| match k.as_str() {
                        "OPENAI_API_KEY" => v == "***",
                        "auth_mode" => v == "apikey",
                        _ => false,
                    })
                })
            })
        {
            Ok(())
        } else {
            Err(lang.t("auth.json 只允许 auth_mode 为 apikey 和密钥占位符 ***；请在 API 密钥页管理凭据。","Use only auth_mode: apikey and the *** placeholder. Manage secrets on API keys.").into())
        }
    }

    pub(crate) fn edit_document(
        &self,
        tool: Tool,
        id: u64,
        prefs: &Settings,
        auth: bool,
        raw: &str,
    ) -> Result<Self, String> {
        let lang = prefs.lang;
        let common = prefs.common(tool);
        let mut next = self.clone();
        if auth {
            if raw.trim().is_empty() {
                return Err("Invalid auth.json".into());
            }
            next.auth_document = raw.into();
            next.check_auth(tool, lang)?;
            let original: Value =
                serde_json::from_str(&self.source(tool, common, true)).unwrap_or_default();
            let mut value: Value = serde_json::from_str(raw).unwrap_or_default();
            if value["OPENAI_API_KEY"] != original["OPENAI_API_KEY"] {
                return Err(lang
                    .t("请保留密钥占位符", "Keep the key placeholder unchanged")
                    .into());
            }
            if let Some(obj) = value.as_object_mut() {
                obj.remove("OPENAI_API_KEY");
            }
            next.auth_document =
                serde_json::to_string_pretty(&value).map_err(|_| "Invalid JSON")?;
        } else {
            next.document = raw.into();
            let root = extras(raw, tool, lang)?;
            let old = extras(&self.source(tool, common, false), tool, lang)?;
            if tool == Tool::Claude
                && root["env"]["ANTHROPIC_MODEL"] != old["env"]["ANTHROPIC_MODEL"]
            {
                next.model = root["env"]["ANTHROPIC_MODEL"]
                    .as_str()
                    .unwrap_or_default()
                    .into();
            } else if root["model"] != old["model"] {
                next.model = root["model"].as_str().unwrap_or_default().into();
            }
            if tool == Tool::Claude {
                for role in super::ClaudeRole::ALL {
                    let key = role.key();
                    if role
                        .label_key()
                        .is_some_and(|label| root["env"][&label] != old["env"][&label])
                        || root["env"][key] != old["env"][key]
                    {
                        next.claude_roles.remove(key);
                        if let Some(v) = root["env"][key].as_str() {
                            next.claude_roles.insert(key.into(), v.into());
                        }
                        if let Some(label) = role.label_key() {
                            next.claude_roles.remove(&label);
                            if let Some(v) = root["env"][&label].as_str() {
                                next.claude_roles.insert(label, v.into());
                            }
                        }
                    }
                }
            }
        }
        next.validate_source(lang)?;
        next.effective(tool, id, common, lang)?;
        Ok(next)
    }
    pub(crate) fn validate_source(&self, lang: Language) -> Result<(), String> {
        if protected(&self.document) || protected(&self.headers) {
            return Err(lang
                .t(
                    "检测到疑似凭据，请移除（包括注释），密钥仅在 API 密钥页管理。",
                    "Remove possible credentials, including comments. Use the API keys tab.",
                )
                .into());
        }
        Ok(())
    }

    // Only fields that the native CLIs can actually project. Never silently drop a property.
    pub(super) fn apply_body(
        &self,
        tool: Tool,
        root: &mut Value,
        lang: Language,
    ) -> Result<(), String> {
        if self.body.trim().is_empty() {
            return Ok(());
        }
        let error=lang.t(
            "Body 格式不支持：Codex 仅支持 reasoning.effort；Claude 仅支持 thinking.budget_tokens（1024–1000000）。",
            "Use Codex reasoning.effort or Claude thinking.budget_tokens (1024–1000000).",
        );
        let body: Value = serde_json::from_str(&self.body).map_err(|_| error)?;
        if body == json!({}) {
            return Ok(());
        }
        let effort = &body["reasoning"]["effort"];
        let budget = &body["thinking"]["budget_tokens"];
        if tool == Tool::Codex
            && body == json!({"reasoning":{"effort":effort}})
            && matches!(
                effort.as_str(),
                Some("minimal" | "low" | "medium" | "high" | "xhigh")
            )
        {
            root["model_reasoning_effort"] = effort.clone();
        } else if tool == Tool::Claude
            && body == json!({"thinking":{"budget_tokens":budget}})
            && budget
                .as_u64()
                .is_some_and(|n| (1024..=1_000_000).contains(&n))
        {
            root["env"]["MAX_THINKING_TOKENS"] = json!(budget.to_string());
        } else {
            return Err(error.into());
        }
        Ok(())
    }
}
