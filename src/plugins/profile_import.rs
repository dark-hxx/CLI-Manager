//! A confirmed import is a snapshot, not a credential capability granted to the sidecar.
//! Only a pinned, local Core receives one active key; the sidecar receives a profile id.
mod local;
#[cfg(test)]
mod tests;

use crate::{
    model::{Settings, Tool},
    provider::{ClaudeRole, Managed},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use zeroize::Zeroizing;

const INVALID: &str = "仅支持配置完整、已启用的托管供应商 / Select a configured managed provider";
const UNSUPPORTED: &str =
    "Core 不支持此配置，请使用手动映射 / Unsupported profile; map it manually";
const UNKNOWN: &str =
    "无法确认新建结果，请先核对 Core 配置，勿重复创建 / Verify Core profiles before retrying";
pub(super) const PROFILE_LIMIT: usize = 12;

pub(super) fn profile_name(name: &str) -> String {
    format!("FarDock · {}", name.trim())
        .chars()
        .take(30)
        .collect()
}

pub(super) struct Import {
    tool: Tool,
    provider: u64,
    name: String,
    managed: Managed,
    preview: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connection {
    base: String,
    backend_id: String,
    token: String,
}

#[derive(Serialize)]
struct Variable<'a> {
    name: &'a str,
    value: &'a str,
}

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    model: &'a str,
    args: Vec<String>,
    env: Vec<Variable<'a>>,
}

impl Import {
    pub(super) fn capture(prefs: &Settings, project: u64, tool: Tool) -> Result<Self> {
        ensure!(matches!(tool, Tool::Claude | Tool::Codex), INVALID);
        let project = prefs
            .project(project)
            .filter(|p| p.ssh.is_none())
            .context(INVALID)?;
        let p = prefs.provider(project, tool).context(INVALID)?;
        Self::capture_selected(prefs, tool, p.id)
    }

    pub(super) fn capture_selected(prefs: &Settings, tool: Tool, id: u64) -> Result<Self> {
        ensure!(
            matches!(tool, Tool::Claude | Tool::Codex) && prefs.provider_enabled(id),
            INVALID
        );
        let p = prefs
            .providers
            .iter()
            .find(|p| p.id == id && p.tool == tool)
            .context(INVALID)?;
        ensure!(super::contributions::label(&p.name, 256), INVALID);
        ensure!(p.ready(prefs.common(tool)) && p.target.is_empty(), INVALID);
        let mut managed = p.managed.clone().context(INVALID)?;
        managed.keys.retain(|k| k.active && k.enabled);
        ensure!(managed.keys.len() == 1, INVALID);
        let name = profile_name(&p.name);
        let preview = p.preview(prefs).map_err(|_| anyhow::anyhow!(INVALID))?;
        Ok(Self {
            tool,
            provider: p.id,
            name,
            managed,
            preview,
        })
    }

    // Recheck the exact local configuration and sealed key at consent time.
    // No decrypted secret or provider settings are retained by the picker.
    pub(super) fn stamp(&self) -> Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        let cfg = self.config()?;
        self.profile(&cfg)?;
        Ok(Sha256::digest(serde_json::to_vec(&(&self.managed, &self.preview))?).into())
    }

    pub(super) fn provider_id(&self) -> u64 {
        self.provider
    }

    pub(super) fn execute(self, request: Value) -> Result<String> {
        let root = dirs::data_local_dir()
            .context("No local app data")?
            .join("tap-code");
        self.execute_at(request, &root)
    }

    fn execute_at(self, request: Value, root: &Path) -> Result<String> {
        let Connection {
            base,
            backend_id,
            token,
        } = serde_json::from_value(request)
            .map_err(|_| anyhow::anyhow!("无效的连接信息 / Invalid connection"))?;
        let token = Zeroizing::new(token);
        let agent = self.tool.command();
        let mut client = local::connect(&base, root)?;
        let info = local::request(&mut client, &token, "/api/v1/info", None)?;
        ensure!(
            !backend_id.is_empty()
                && info["backendId"] == backend_id
                && info["protocolVersion"] == 1
                && info["compat"]["coreApiLevel"] == 1
                && info["compat"]["minClientLevel"]
                    .as_u64()
                    .is_some_and(|level| level <= 1),
            "内核身份已变化 / Core identity changed"
        );
        let agent_info = info["agents"]
            .as_array()
            .and_then(|agents| agents.iter().find(|a| a["id"] == agent))
            .context(UNSUPPORTED)?;
        let profiles = agent_info["profiles"].as_array().context(UNSUPPORTED)?;
        ensure!(
            profiles.len() < PROFILE_LIMIT,
            "Core 配置已满 / Core profile limit reached"
        );
        ensure!(
            !profiles.iter().any(|p| p["name"] == self.name),
            "同名 Profile 已存在，请先核对或直接映射 / A profile with this name already exists"
        );

        let body = self.body()?;
        let created = local::request(
            &mut client,
            &token,
            &format!("/api/v1/agents/{agent}/profiles"),
            Some(&body),
        )
        .map_err(|_| anyhow::anyhow!(UNKNOWN))?;
        let id = created["id"].as_str().context(UNKNOWN)?;
        ensure!(
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                && !profiles.iter().any(|p| p["id"] == id),
            UNKNOWN
        );
        Ok(id.to_owned())
    }

    fn config(&self) -> Result<Value> {
        if self.tool == Tool::Codex {
            toml::from_str(&self.preview).map_err(|_| anyhow::anyhow!(INVALID))
        } else {
            serde_json::from_str(&self.preview).map_err(|_| anyhow::anyhow!(INVALID))
        }
    }

    fn profile<'a>(&'a self, cfg: &'a Value) -> Result<(Profile<'a>, &'a str)> {
        let model = cfg["model"].as_str().context(INVALID)?;
        ensure!(
            (1..=100).contains(&model.len())
                && !model.starts_with('-')
                && model
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._:/-[]".contains(&c)),
            UNSUPPORTED
        );
        let mut profile = Profile {
            name: &self.name,
            model,
            args: vec![],
            env: vec![],
        };
        let key_name = match self.tool {
            Tool::Codex => profile.codex(cfg)?,
            Tool::Claude => profile.claude(cfg, self.managed.claude_token)?,
            _ => bail!(INVALID),
        };
        Ok((profile, key_name))
    }

    fn body(&self) -> Result<Zeroizing<Vec<u8>>> {
        let cfg = self.config()?;
        let (mut profile, key_name) = self.profile(&cfg)?;
        // Decrypt only after the caller has proved the peer and checked availability.
        let key = self
            .managed
            .unlock(self.tool)
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        profile.env.push(Variable {
            name: key_name,
            value: &key,
        });
        let mut body = Zeroizing::new(Vec::with_capacity(65536));
        serde_json::to_writer(&mut *body, &profile).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(body.len() <= 65536, UNSUPPORTED);
        Ok(body)
    }
}

impl<'a> Profile<'a> {
    fn claude(&mut self, cfg: &'a Value, token: bool) -> Result<&'static str> {
        let vars = cfg["env"].as_object().context(INVALID)?;
        ensure!(vars.contains_key("ANTHROPIC_BASE_URL"), INVALID);
        for (name, v) in vars {
            if matches!(
                name.as_str(),
                "ANTHROPIC_BASE_URL"
                    | "ANTHROPIC_MODEL"
                    | "ANTHROPIC_CUSTOM_HEADERS"
                    | "MAX_THINKING_TOKENS"
            ) || ClaudeRole::ALL
                .iter()
                .any(|r| r.key() == name || r.label_key().as_ref() == Some(name))
            {
                let value = v.as_str().context(UNSUPPORTED)?;
                ensure!(
                    value.len() <= 8192 && !value.contains(['\0', '\n', '\r']),
                    UNSUPPORTED
                );
                if name == "MAX_THINKING_TOKENS" {
                    ensure!(
                        value.parse::<u32>().is_ok_and(|n| n <= 1_000_000),
                        UNSUPPORTED
                    );
                }
                self.env.push(Variable { name, value });
            }
        }
        let (active, inactive) = if token {
            ("ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY")
        } else {
            ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
        };
        self.env.push(Variable {
            name: inactive,
            value: "",
        });
        for name in [
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
        ] {
            self.env.push(Variable { name, value: "0" });
        }
        Ok(active)
    }

    fn codex(&mut self, cfg: &'a Value) -> Result<&'a str> {
        let id = cfg["model_provider"].as_str().context(INVALID)?;
        let table = &cfg["model_providers"][id];
        let key_name = table["env_key"].as_str().context(INVALID)?;
        ensure!(
            table["base_url"].is_string()
                && table["wire_api"] == "responses"
                && table["requires_openai_auth"] == false,
            UNSUPPORTED
        );
        // Top-level CLI overrides use TOML values, not a profile file or a shell command.
        self.args
            .extend(["-c".into(), format!("model_provider=\"{id}\"")]);
        if let Some(effort) = cfg.get("model_reasoning_effort") {
            ensure!(
                matches!(
                    effort.as_str(),
                    Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
                ),
                UNSUPPORTED
            );
            self.args
                .extend(["-c".into(), format!("model_reasoning_effort={effort}")]);
        }
        for (k, v) in table.as_object().context(INVALID)? {
            let value = match k.as_str() {
                "base_url"
                | "env_key"
                | "name"
                | "wire_api"
                | "requires_openai_auth"
                | "model_catalog_url"
                | "supports_websockets"
                | "request_max_retries"
                | "stream_max_retries"
                | "stream_idle_timeout_ms"
                | "websocket_connect_timeout_ms"
                    if v.is_string() || v.is_boolean() || v.is_u64() =>
                {
                    v.to_string()
                }
                "http_headers" => {
                    let pairs = v
                        .as_object()
                        .context(UNSUPPORTED)?
                        .iter()
                        .map(|(name, value)| format!("{}={value}", Value::String(name.clone())))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{{{pairs}}}")
                }
                _ => bail!(UNSUPPORTED),
            };
            let spec = format!("model_providers.{id}.{k}={value}");
            ensure!(spec.len() <= 4096, UNSUPPORTED);
            self.args.extend(["-c".into(), spec]);
        }
        Ok(key_name)
    }
}
