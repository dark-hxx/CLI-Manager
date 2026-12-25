//! Audited agent-profiles-v1 transport. The plugin supplies a connection,
//! never a destination path, HTTP method, template or credential field.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connection {
    base: String,
    backend_id: String,
    token: String,
}

impl Import {
    pub(in crate::plugins) fn execute(self, request: Value, target: &Target) -> Result<String> {
        let root = dirs::data_local_dir()
            .context("No local app data")?
            .join(&target.instance);
        self.execute_at(request, &root, target)
    }

    pub(super) fn execute_at(self, request: Value, root: &Path, target: &Target) -> Result<String> {
        let Connection {
            base,
            backend_id,
            token,
        } = serde_json::from_value(request)
            .map_err(|_| anyhow::anyhow!("无效的连接信息 / Invalid connection"))?;
        let token = Zeroizing::new(token);
        let agent = self.tool.command();
        let mut client = local::connect(&base, root, target)?;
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
}
