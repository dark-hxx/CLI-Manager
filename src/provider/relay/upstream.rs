//! 只从目标供应商的生效配置构造请求；客户端使用的回环凭据不能到达上游。
use crate::{
    model::{Language, Provider, Tool},
    provider::{ClaudeRole, config::public_header, model_name, strip_one_m},
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Client, RequestBuilder,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

pub(super) struct Upstream {
    pub id: u64,
    tool: Tool,
    base: String,
    model: String,
    roles: BTreeMap<ClaudeRole, String>,
    mapping: BTreeMap<String, String>,
    headers: HeaderMap,
    bearer: bool,
    key: Zeroizing<String>,
}

fn add_header(headers: &mut HeaderMap, name: &str, value: &str) -> Result<()> {
    let lower = name.to_ascii_lowercase();
    ensure!(
        public_header(name, value)
            && !matches!(
                lower.as_str(),
                "te" | "trailer" | "keep-alive" | "expect" | "content-encoding" | "forwarded"
            )
            && !lower.starts_with("proxy-")
            && !lower.starts_with("x-forwarded-"),
        "Unsupported upstream header"
    );
    let name = HeaderName::from_bytes(name.as_bytes())?;
    ensure!(!headers.contains_key(&name), "Duplicate upstream header");
    headers.insert(name, HeaderValue::from_str(value)?);
    Ok(())
}

impl Upstream {
    pub(super) fn new(item: &Provider, common: &str, lang: Language) -> Result<Self> {
        ensure!(item.ready(common), "Provider not ready");
        let tool = item.tool;
        let m = item.managed.as_ref().context("Managed provider required")?;
        let root = m
            .effective(tool, item.id, common, lang)
            .map_err(|_| anyhow::anyhow!("Invalid provider configuration"))?
            .root;
        let mut headers = HeaderMap::new();
        let mut roles = BTreeMap::new();
        let base = match tool {
            Tool::Codex => {
                let id = root["model_provider"]
                    .as_str()
                    .context("Missing provider")?;
                let active = &root["model_providers"][id];
                if let Some(entries) = active["http_headers"].as_object() {
                    for (name, value) in entries {
                        add_header(
                            &mut headers,
                            name,
                            value.as_str().context("Invalid header")?,
                        )?;
                    }
                }
                active["base_url"].as_str()
            }
            Tool::Claude => {
                let env = &root["env"];
                if let Some(custom) = env["ANTHROPIC_CUSTOM_HEADERS"].as_str() {
                    for field in custom.lines() {
                        let (name, value) = field.split_once(':').context("Invalid header")?;
                        add_header(&mut headers, name, value.trim())?;
                    }
                }
                for role in ClaudeRole::ALL {
                    if let Some(value) = env[role.key()].as_str() {
                        let model = strip_one_m(value);
                        ensure!(model_name(model), "Invalid role model");
                        roles.insert(role, model.to_owned());
                    }
                }
                env["ANTHROPIC_BASE_URL"].as_str()
            }
            _ => bail!("Unsupported provider"),
        }
        .context("Missing upstream base URL")?;
        let model = root["model"].as_str().context("Missing upstream model")?;
        ensure!(model_name(model), "Invalid model");
        Ok(Self {
            id: item.id,
            tool,
            base: base.to_owned(),
            model: model.to_owned(),
            roles,
            mapping: if m.mapping.trim().is_empty() {
                BTreeMap::new()
            } else {
                serde_json::from_str(&m.mapping).context("Invalid model mapping")?
            },
            headers,
            bearer: tool == Tool::Codex || m.claude_token,
            key: m
                .unlock(tool)
                .map_err(|_| anyhow::anyhow!("Cannot unlock provider"))?,
        })
    }

    fn mapped<'a>(&'a self, incoming: &'a str, primary: &Self) -> &'a str {
        // CLI 已经拿到映射过的主模型。不能再把 a→b→c 链式套用两次。
        let is_main = incoming == primary.model
            || (self.tool == Tool::Claude && incoming == strip_one_m(&primary.model));
        if self.id == primary.id && is_main {
            return incoming;
        }
        if let Some(exact) = self.mapping.get(incoming) {
            return exact;
        }
        if is_main {
            return &self.model;
        }
        // 只按明确且唯一的角色对应；同一模型可同时承担多个角色，不按名称猜。
        let mut roles = primary.roles.iter().filter(|(_, name)| *name == incoming);
        if let Some((role, _)) = roles.next()
            && roles.next().is_none()
            && let Some(model) = self.roles.get(role)
        {
            return model;
        }
        incoming
    }

    fn payload(&self, body: &[u8], primary: &Self) -> Result<Vec<u8>> {
        // 工具参数和嵌套输入是透明载荷；不因改写顶层模型而对它们做数值转换。
        let mut object: BTreeMap<String, &RawValue> =
            serde_json::from_slice(body).map_err(|_| anyhow::anyhow!("Expected a JSON object"))?;
        if let Some(raw) = object.get("model") {
            let incoming: String = serde_json::from_str(raw.get())
                .map_err(|_| anyhow::anyhow!("Expected model name"))?;
            let mapped = self.mapped(&incoming, primary);
            if mapped != incoming.as_str() {
                let value = serde_json::value::to_raw_value(mapped)?;
                object.insert("model".into(), &value);
                return Ok(serde_json::to_vec(&object)?);
            }
        }
        Ok(body.to_owned())
    }

    pub(super) fn request(
        &self,
        client: &Client,
        path: &str,
        headers: &HeaderMap,
        body: &[u8],
        primary: &Self,
    ) -> Result<RequestBuilder> {
        ensure!(self.tool == primary.tool, "Mismatched upstream protocol");
        match (self.tool, path) {
            (_, "/v1/models") => ensure!(body.is_empty(), "Unexpected models body"),
            (Tool::Codex, "/v1/responses" | "/v1/responses/compact")
            | (
                Tool::Claude,
                "/v1/messages"
                | "/v1/messages/count_tokens"
                | "/v1/messages?beta=true"
                | "/v1/messages/count_tokens?beta=true",
            ) => {}
            _ => bail!("Unsupported relay operation"),
        }
        // Codex 的生效地址已经包含版本或自定义前缀；Claude SDK 自带 /v1。
        let suffix = if self.tool == Tool::Codex {
            &path[3..]
        } else {
            path
        };
        let url = format!("{}{suffix}", self.base);
        let mut outgoing = self.headers.clone();
        let allowed: &[&str] = match self.tool {
            Tool::Claude => &["accept", "anthropic-version", "anthropic-beta"],
            _ => &["accept", "openai-beta"],
        };
        for &name in allowed {
            if let Some(value) = headers.get(name) {
                outgoing.entry(name).or_insert_with(|| value.clone());
            }
        }
        if self.tool == Tool::Claude {
            outgoing
                .entry("anthropic-version")
                .or_insert(HeaderValue::from_static("2023-06-01"));
        }
        let (name, mut key) = if self.bearer {
            let token = Zeroizing::new(format!("Bearer {}", self.key.as_str()));
            (AUTHORIZATION, HeaderValue::from_str(&token)?)
        } else {
            (
                HeaderName::from_static("x-api-key"),
                HeaderValue::from_str(&self.key)?,
            )
        };
        key.set_sensitive(true);
        outgoing.insert(name, key);
        let request = if path == "/v1/models" {
            client.get(url)
        } else {
            client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(self.payload(body, primary)?)
        };
        Ok(request.headers(outgoing))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::provider::Managed;

    fn upstream(tool: Tool, id: u64, base: &str, model: &str) -> Result<Upstream> {
        let mut m = Managed::new(tool);
        m.base_url = base.to_owned();
        m.model = model.into();
        m.headers = format!(r#"{{"X-Label":"target-{id}"}}"#);
        m.user_agent = format!("configured-{id}");
        m.mapping = r#"{"a":"b","b":"c"}"#.into();
        if tool == Tool::Claude {
            m.claude_token = id == 1;
            m.full_url = base.ends_with("/v1/messages");
            m.claude_roles
                .insert(ClaudeRole::Opus.key().into(), format!("role-{id}[1m]"));
        }
        assert!(m.import_key(tool, "Test", &format!("fake-{id}"), true, true));
        let p = Provider {
            id,
            tool,
            name: "Test".into(),
            target: String::new(),
            managed: Some(m),
        };
        Upstream::new(&p, "", Language::English)
    }

    fn incoming() -> HeaderMap {
        let mut h = HeaderMap::new();
        for name in [
            "x-label",
            "user-agent",
            "authorization",
            "x-api-key",
            "cookie",
            "proxy-authorization",
            "host",
            "x-forwarded-for",
            "x-access-token",
        ] {
            h.insert(name, HeaderValue::from_static("client-only"));
        }
        h.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        h
    }

    #[test]
    fn codex_uses_native_prefix_and_maps_only_the_top_level_once() -> Result<()> {
        let a = upstream(Tool::Codex, 1, "https://example.invalid", "a")?;
        let b = upstream(Tool::Codex, 2, "https://example.invalid/proxy", "other")?;
        let client = Client::builder().no_proxy().build()?;
        let data = br#"{"model":"b","input":[{"model":"b","n":12345678901234567890123456789}]}"#;
        let req = a
            .request(&client, "/v1/responses", &incoming(), data, &a)?
            .build()?;
        assert_eq!(req.url().path(), "/v1/responses");
        assert_eq!(req.body().unwrap().as_bytes().unwrap(), data);
        let req = b
            .request(&client, "/v1/responses/compact", &incoming(), data, &a)?
            .build()?;
        assert_eq!(req.url().path(), "/proxy/responses/compact");
        let raw = std::str::from_utf8(req.body().unwrap().as_bytes().unwrap())?;
        assert!(raw.contains(r#""model":"c""#));
        assert!(raw.contains(r#"{"model":"b","n":12345678901234567890123456789}"#));
        assert_eq!(req.headers()[AUTHORIZATION], "Bearer fake-2");
        assert!(req.headers()[AUTHORIZATION].is_sensitive());
        assert!(!req.headers().values().any(|v| v == "client-only"));
        assert_eq!(req.headers()["x-label"], "target-2");
        assert_eq!(req.headers()["user-agent"], "configured-2");
        assert!(!req.headers().contains_key("anthropic-version"));
        let get = a
            .request(&client, "/v1/models", &incoming(), &[], &a)?
            .build()?;
        assert_eq!(get.method(), reqwest::Method::GET);
        assert_eq!(get.url().path(), "/v1/models");
        Ok(())
    }

    #[test]
    fn claude_switches_role_and_auth_without_leaking_local_headers() -> Result<()> {
        let a = upstream(Tool::Claude, 1, "https://example.invalid/v1/", "main")?;
        let b = upstream(
            Tool::Claude,
            2,
            "https://example.invalid/site/v1/messages",
            "alt",
        )?;
        let client = Client::builder().no_proxy().build()?;
        let data = br#"{"model":"role-1"}"#;
        let req = a
            .request(&client, "/v1/messages?beta=true", &incoming(), data, &a)?
            .build()?;
        assert_eq!(req.url().path(), "/v1/messages");
        assert_eq!(req.url().query(), Some("beta=true"));
        assert_eq!(req.headers()[AUTHORIZATION], "Bearer fake-1");
        assert!(!req.headers().contains_key("x-api-key"));
        let req = b
            .request(&client, "/v1/messages/count_tokens", &incoming(), data, &a)?
            .build()?;
        assert_eq!(req.url().path(), "/site/v1/messages/count_tokens");
        assert_eq!(
            req.body().unwrap().as_bytes().unwrap(),
            br#"{"model":"role-2"}"#
        );
        assert_eq!(req.headers()["x-api-key"], "fake-2");
        assert!(!req.headers().contains_key(AUTHORIZATION));
        assert_eq!(req.headers()["anthropic-version"], "2023-06-01");
        assert_eq!(b.mapped("main", &a), "alt");
        for path in [
            "//example.invalid",
            "/v1/responses",
            "/v1/models",
            "/v1/messages?token=x",
        ] {
            assert!(b.request(&client, path, &incoming(), data, &a).is_err());
        }
        for raw in ["[]", "null", "{", r#"{"model":5}"#] {
            assert!(
                b.request(&client, "/v1/messages", &incoming(), raw.as_bytes(), &a)
                    .is_err()
            );
        }
        Ok(())
    }
}
