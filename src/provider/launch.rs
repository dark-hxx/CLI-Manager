//! 启动时固定供应商和密钥。Codex 更新专属 profile，不覆盖 CLI Home 全局配置。
use super::{Language, Provider, Settings, Tool, codex, relay};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{collections::HashMap, io::Write};
use tempfile::NamedTempFile;

pub(crate) struct LaunchProvider {
    item: Provider,
    common: String,
    lang: Language,
    resume_id: Option<String>,
    relay: Option<relay::Snapshot>,
}

#[derive(Default)]
pub(crate) struct Prepared {
    pub target: Option<String>,
    pub snapshot: Option<NamedTempFile>,
    codex_profile: Option<(u64, String, String)>,
}

impl Prepared {
    // 等 CLI Home 和续聊身份确定后再生成本次启动的专属文件。
    pub(crate) fn materialize(
        &mut self,
        home: Option<&std::path::Path>,
        project: &std::path::Path,
        lang: Language,
    ) -> Result<()> {
        let Some((provider, id, mut body)) = self.codex_profile.take() else {
            return Ok(());
        };
        codex::check_native(&id, home, project, &mut body, lang)?;
        let error = lang.t(
            "无法更新 Codex 供应商配置，请检查 CLI Home 目录和读写权限",
            "Cannot update Codex provider profile; check CLI Home and permissions",
        );
        let dir = crate::model::cli_home::config_dir(Tool::Codex, home).context(error)?;
        // 首次安装时默认 ~/.codex 可能不存在。用户手选的目录消失则不得自行重建。
        if home.is_none()
            && std::env::var_os("CODEX_HOME").is_none()
            && !dir.try_exists().context(error)?
            && let Err(e) = std::fs::create_dir(&dir)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e).context(error);
        }
        self.target = Some(super::profile::publish(&dir, provider, &id, &body, lang)?);
        Ok(())
    }

    /// CLI 在发行版内运行时，专属配置写到该发行版的 Codex Home。
    pub(crate) fn materialize_wsl(
        &mut self,
        home: Option<&str>,
        place: &crate::wsl::Place,
        lang: Language,
    ) -> Result<()> {
        let Some((provider, id, body)) = self.codex_profile.take() else {
            return Ok(());
        };
        let error = lang.t(
            "无法读取 WSL 发行版内的 Codex 配置",
            "Cannot read Codex settings in the WSL distribution",
        );
        let home = match home {
            Some(dir) => dir.to_owned(),
            None => place.home().context(error)?,
        };
        let dir = format!("{}/.codex", home.trim_end_matches('/'));
        let project = format!("{}/.codex", place.dir.trim_end_matches('/'));
        for root in [&dir, &project] {
            let path = format!("{root}/config.toml");
            if let Some(bytes) = place.read(&path, 256 * 1024).context(error)? {
                codex::check_document(&id, bytes, None, lang)?;
            }
        }
        self.target = Some(super::profile::publish_wsl(
            place, &dir, provider, &id, &body, lang,
        )?);
        Ok(())
    }
}

fn check_options(tool: Tool, args: &[String], env: &HashMap<String, String>) -> Result<()> {
    for arg in args {
        let flag = arg.split('=').next().unwrap_or_default();
        let blocked = matches!(
            flag,
            "--model"
                | "--profile"
                | "--settings"
                | "--config"
                | "--provider"
                | "--oss"
                | "--local-provider"
                | "--settings-sources"
                | "--fallback-model"
        ) || (tool == Tool::Codex
            && ["-m", "-c", "-p"].iter().any(|key| flag.starts_with(key)));
        ensure!(
            !blocked,
            "启动参数与供应商配置冲突 / Conflicting provider arguments"
        );
    }
    for key in env.keys() {
        let key = key.to_ascii_uppercase();
        let blocked = key.starts_with("CLI_MANAGER_PROVIDER_")
            || key.starts_with("FARDOCK_PROVIDER_")
            || match tool {
                Tool::Claude => {
                    key.starts_with("ANTHROPIC_")
                        || key.starts_with("CLAUDE_CODE_USE_")
                        || key == "CLAUDE_CODE_SUBAGENT_MODEL"
                        || key == "CLAUDE_CONFIG_DIR"
                }
                Tool::Codex => {
                    key.starts_with("OPENAI_") || key == "CODEX_HOME" || key == "CODEX_MODEL"
                }
                _ => true,
            };
        ensure!(
            !blocked,
            "项目环境与供应商配置冲突 / Conflicting provider environment"
        );
    }
    Ok(())
}

impl LaunchProvider {
    pub(crate) fn capture(item: &Provider, prefs: &Settings) -> Self {
        let relay = relay::Snapshot::capture(item, prefs);
        let mut item = item.clone();
        if let Some(m) = &mut item.managed {
            m.keys.retain(|entry| entry.active && entry.enabled);
        }
        Self {
            common: prefs.common(item.tool).into(),
            item,
            lang: prefs.lang,
            resume_id: None,
            relay,
        }
    }

    pub(crate) fn resume_codex(&mut self, id: String) -> Result<()> {
        if self.item.managed.is_none() {
            return Ok(());
        }
        ensure!(self.item.tool == Tool::Codex && codex::valid_id(&id),
            self.lang.t(
                "此会话的供应商 ID 无法托管，请使用原 CLI 配置续聊，或新建会话",
                "Cannot override this provider ID. Resume with the original CLI configuration or start a new session.",
            ));
        self.resume_id = Some(id);
        Ok(())
    }

    pub(crate) fn managed_codex(&self) -> bool {
        self.item.tool == Tool::Codex && self.item.managed.is_some()
    }

    // 项目参数不是历史页请求。仅复用核验和表名映射，不能用生成的命令覆盖原参数。
    pub(crate) fn project_resume(
        &mut self,
        args: &[String],
        cwd: &std::path::Path,
        env: &str,
        home: Option<&std::path::Path>,
    ) -> Result<()> {
        if !self.managed_codex() || self.resume_id.is_some() {
            return Ok(());
        }
        let Some(id) = codex::resume_uuid(args) else {
            return Ok(());
        };
        let error = self.lang.t(
            "未能核对启动参数中的 Codex 主会话。请检查会话文件、项目目录和 CLI Home，或从历史页重新选择",
            "Cannot verify Codex resume ID. Check the session file, project directory and CLI Home, or choose a session in History.",
        );
        let root = crate::model::cli_home::history_dir(Tool::Codex, home).context(error)?;
        let source =
            crate::subagents::locate(Tool::Codex, &root, cwd, &id, || true).context(error)?;
        crate::session_history::Resume::restart(&source, env, home, None, self.lang, Some(self))?;
        Ok(())
    }

    pub(crate) fn prepare_for_pty(
        &self,
        tool: Tool,
        args: &mut Vec<String>,
        env: &mut HashMap<String, String>,
        local: bool,
        connections: &crate::connections::Connections,
    ) -> Result<(Prepared, Option<relay::Lease>)> {
        let Some(snapshot) = self.relay.as_ref().filter(|_| local) else {
            return self.prepare(tool, args, env).map(|plan| (plan, None));
        };
        let mut proxy = env.clone();
        connections.apply(tool, &mut proxy)?;
        let lease = snapshot.start(tool, &self.common, self.lang, &proxy)?;
        let plan = self.prepare_with(tool, args, env, Some(&lease))?;
        if let Some((_, id, _)) = &plan.codex_profile {
            // 回环端口属于这次进程。不能写入多个并发标签共享的 profile 或改变审核身份。
            let prefix = format!("model_providers.{id}");
            let base = &lease.base;
            let overrides = [
                format!("{prefix}.base_url='{base}/v1'"),
                format!("{prefix}.model_catalog_url='{base}/v1/models'"),
                format!("{prefix}.supports_websockets=false"),
                "features.enable_request_compression=false".to_string(),
            ];
            args.splice(
                0..0,
                overrides.into_iter().flat_map(|item| ["-c".into(), item]),
            );
        }
        Ok((plan, Some(lease)))
    }

    pub(crate) fn prepare(
        &self,
        tool: Tool,
        args: &[String],
        env: &mut HashMap<String, String>,
    ) -> Result<Prepared> {
        self.prepare_with(tool, args, env, None)
    }

    fn prepare_with(
        &self,
        tool: Tool,
        args: &[String],
        env: &mut HashMap<String, String>,
        lease: Option<&relay::Lease>,
    ) -> Result<Prepared> {
        ensure!(tool == self.item.tool, "Provider CLI mismatch");
        let Some(m) = &self.item.managed else {
            return Ok(Prepared {
                target: Some(self.item.target.clone()),
                ..Prepared::default()
            });
        };
        ensure!(
            self.item.ready(&self.common),
            "供应商未就绪 / Provider not configured"
        );
        check_options(tool, args, env)?;
        let mut config = m
            .effective(tool, self.item.id, &self.common, self.lang)
            .map_err(anyhow::Error::msg)?;
        let key = if let Some(lease) = lease {
            lease.token.clone()
        } else {
            m.unlock(tool).map_err(|_| {
                anyhow::anyhow!(
                    self.lang
                        .t("密钥不可用，请重新输入", "Re-enter the provider key")
                )
            })?
        };
        let mut plan = Prepared::default();
        match tool {
            Tool::Codex => {
                // 只改该进程的表名；端点、模型、认证和 Header 仍来自用户确认的启动快照。
                if let Some(id) = &self.resume_id {
                    let root = &mut config.root;
                    let current = root["model_provider"]
                        .as_str()
                        .context("Missing provider ID")?
                        .to_owned();
                    let table = root["model_providers"][&current].take();
                    root["model_providers"] = serde_json::json!({(id):table});
                    root["model_provider"] = Value::String(id.clone());
                }
                let id = config.root["model_provider"]
                    .as_str()
                    .context("Missing provider ID")?;
                let env_key = config.root["model_providers"][id]["env_key"]
                    .as_str()
                    .context("Missing API key variable")?;
                ensure!(
                    !env.keys().any(|k| k.eq_ignore_ascii_case(env_key)),
                    self.lang.t(
                        "项目环境与供应商密钥变量冲突",
                        "Conflicting provider key variable"
                    )
                );
                plan.codex_profile = Some((
                    self.item.id,
                    id.to_owned(),
                    config.preview().map_err(anyhow::Error::msg)?,
                ));
                env.insert(env_key.into(), key.to_string());
            }
            Tool::Claude => {
                if let Some(lease) = lease {
                    config.root["env"]["ANTHROPIC_BASE_URL"] = Value::String(lease.base.clone());
                    config.root["env"]["ANTHROPIC_CUSTOM_HEADERS"] = Value::String(String::new());
                }
                let mut settings = tempfile::Builder::new()
                    .prefix("cli-manager-")
                    .suffix(".json")
                    .tempfile()?;
                settings.write_all(config.preview().map_err(anyhow::Error::msg)?.as_bytes())?;
                settings.flush()?;
                let path = settings.path().to_str().context("Invalid settings path")?;
                plan.target = Some(path.to_string());
                plan.snapshot = Some(settings);
                for (k, v) in config.root["env"].as_object().context("Invalid settings")? {
                    ensure!(
                        !env.keys().any(|key| key.eq_ignore_ascii_case(k)),
                        self.lang.t(
                            "项目与供应商设置了同名环境变量",
                            "Conflicting project and provider environment variables"
                        )
                    );
                    env.insert(
                        k.to_owned(),
                        v.as_str().context("Invalid setting")?.to_string(),
                    );
                }
                // 用当前子进程的 API key；不要从父进程继承其他模式的认证或模型地址。
                let (active, unused) = if m.claude_token {
                    ("ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY")
                } else {
                    ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN")
                };
                env.insert(unused.into(), String::new());
                env.insert(active.into(), key.to_string());
                env.entry("ANTHROPIC_CUSTOM_HEADERS".into()).or_default();
                for mode in ["BEDROCK", "VERTEX", "FOUNDRY"] {
                    env.insert(format!("CLAUDE_CODE_USE_{mode}"), "0".into());
                }
            }
            _ => bail!("Unsupported provider"),
        }
        Ok(plan)
    }
}

#[cfg(all(test, windows))]
mod wsl_tests {
    use super::*;

    struct Temp {
        place: crate::wsl::Place,
        path: String,
    }

    impl Temp {
        fn create(distro: &str) -> Option<Self> {
            let place = crate::wsl::Place {
                distro: Some(distro.to_owned()),
                dir: "/tmp".into(),
            };
            let output = place
                .run(
                    &["/usr/bin/mktemp", "-d", "/tmp/fardock-provider-test.XXXXXX"],
                    b"",
                    512,
                )
                .ok()?;
            if output.code != Some(0) {
                return None;
            }
            let path = String::from_utf8(output.bytes).ok()?.trim().to_owned();
            (path.starts_with("/tmp/fardock-provider-test.") && !path.contains(char::is_control))
                .then_some(Self { place, path })
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = self
                .place
                .run(&["/usr/bin/rm", "-rf", "--", &self.path], b"", 64);
        }
    }

    #[test]
    #[ignore = "requires a registered Linux WSL distribution; run manually on Windows"]
    fn project_binding_reaches_the_codex_profile_in_its_wsl_distribution() -> anyhow::Result<()> {
        use crate::{
            model::{Provider, Settings, Tool},
            provider::{KeyChange, Managed},
        };
        use std::collections::HashMap;

        let distro = crate::settings::native::wsl::list()
            .into_iter()
            .find(|name| !name.to_ascii_lowercase().starts_with("docker"))
            .ok_or_else(|| anyhow::anyhow!("No Linux WSL distribution is registered"))?;
        let temp = Temp::create(&distro)
            .ok_or_else(|| anyhow::anyhow!("Cannot create an isolated WSL temp directory"))?;
        let home = format!("{}/home", temp.path);
        let project_dir = format!("{}/project", temp.path);
        let created = temp
            .place
            .run(&["/usr/bin/mkdir", "-p", &project_dir], b"", 64)?;
        anyhow::ensure!(
            created.code == Some(0),
            "Could not create isolated WSL project"
        );
        let project_path = crate::wsl::to_unc(&distro, &project_dir).unwrap();
        let project_place = crate::wsl::Place {
            distro: Some(distro.clone()),
            dir: project_dir,
        };
        let mut prefs = Settings::default();
        let project_id = prefs.select(project_path);
        let profiles = [
            (
                "company",
                "https://company.example/v1",
                "COMPANY_API_KEY",
                "synthetic-company-key",
            ),
            (
                "relay",
                "http://127.0.0.1:40123/v1",
                "RELAY_API_KEY",
                "synthetic-relay-key",
            ),
        ];
        let mut provider_ids = Vec::new();
        for (id, endpoint, env_key, key) in profiles {
            let mut managed = Managed::new(Tool::Codex);
            managed.base_url = endpoint.into();
            managed.model = "fixture-model".into();
            managed.document = format!(
                "model_provider = '{id}'\n[model_providers.{id}]\nname = '{id}'\nenv_key = '{env_key}'\nbase_url = '{endpoint}'\n"
            );
            let provider = Provider {
                id: 0,
                tool: Tool::Codex,
                name: id.into(),
                target: String::new(),
                managed: Some(managed),
            };
            prefs
                .put_managed(provider, String::new(), KeyChange::Replace(key))
                .map_err(anyhow::Error::msg)?;
            provider_ids.push((
                prefs.providers.last().unwrap().id,
                id,
                endpoint,
                env_key,
                key,
            ));
        }

        for (provider_id, id, endpoint, env_key, key) in provider_ids {
            anyhow::ensure!(
                prefs.bind(project_id, Tool::Codex, Some(provider_id)),
                "Could not bind test provider"
            );
            let linked = prefs
                .provider(prefs.project(project_id).unwrap(), Tool::Codex)
                .ok_or_else(|| anyhow::anyhow!("Bound WSL provider was not resolved"))?;
            let launch = LaunchProvider::capture(linked, &prefs);
            let mut args = Vec::new();
            let mut env = HashMap::new();
            let (mut prepared, relay) = launch.prepare_for_pty(
                Tool::Codex,
                &mut args,
                &mut env,
                false,
                &Default::default(),
            )?;
            anyhow::ensure!(
                relay.is_none(),
                "Isolated WSL test unexpectedly created a relay"
            );
            prepared.materialize_wsl(Some(&home), &project_place, Language::English)?;
            anyhow::ensure!(
                env.get(env_key).is_some_and(|actual| actual == key),
                "Wrong project-bound API key reached the WSL CLI environment"
            );
            let profile = prepared
                .target
                .ok_or_else(|| anyhow::anyhow!("Missing WSL profile target"))?;
            let config = format!("{home}/.codex/{profile}.config.toml");
            let bytes = project_place
                .read(&config, crate::local_fs::CODEX_PROFILE_LIMIT)?
                .ok_or_else(|| anyhow::anyhow!("WSL Codex profile was not written"))?;
            let doc: toml::Table = toml::from_slice(&bytes)?;
            anyhow::ensure!(
                doc["model_provider"].as_str() == Some(id),
                "Wrong project-bound provider profile selected"
            );
            anyhow::ensure!(
                doc["model_providers"][id]["base_url"].as_str() == Some(endpoint),
                "Wrong WSL provider endpoint"
            );
            anyhow::ensure!(
                doc["model_providers"][id]["env_key"].as_str() == Some(env_key),
                "Wrong WSL provider key mapping"
            );
            anyhow::ensure!(
                !String::from_utf8_lossy(&bytes).contains(key),
                "Provider key leaked into the profile file"
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a registered Linux WSL distribution; run manually on Windows"]
    fn selected_codex_provider_is_materialized_in_the_target_distribution() -> anyhow::Result<()> {
        let distro = crate::settings::native::wsl::list()
            .into_iter()
            .find(|name| !name.to_ascii_lowercase().starts_with("docker"))
            .ok_or_else(|| anyhow::anyhow!("No Linux WSL distribution is registered"))?;
        let temp = Temp::create(&distro)
            .ok_or_else(|| anyhow::anyhow!("Cannot create an isolated WSL temp directory"))?;
        let home = format!("{}/home", temp.path);
        let project = format!("{}/project", temp.path);
        let place = crate::wsl::Place {
            distro: Some(distro),
            dir: project,
        };
        let variants = [
            (
                41,
                "company",
                "https://company.example/v1",
                "COMPANY_API_KEY",
            ),
            (42, "relay", "http://127.0.0.1:40123/v1", "RELAY_API_KEY"),
        ];
        let mut selected = Vec::new();
        for (provider, id, endpoint, key) in variants {
            let body = format!(
                "model_provider = '{id}'\nmodel = 'fixture'\n[model_providers.{id}]\nbase_url = '{endpoint}'\nenv_key = '{key}'\n"
            );
            let mut prepared = Prepared {
                codex_profile: Some((provider, id.to_owned(), body)),
                ..Prepared::default()
            };
            prepared.materialize_wsl(Some(&home), &place, Language::English)?;
            let profile = prepared.target.take().expect("managed provider profile");
            let config = format!("{home}/.codex/{profile}.config.toml");
            let bytes = place
                .read(&config, crate::local_fs::CODEX_PROFILE_LIMIT)?
                .ok_or_else(|| anyhow::anyhow!("WSL Codex profile was not written"))?;
            let doc: toml::Table = toml::from_slice(&bytes)?;
            ensure!(
                doc["model_provider"].as_str() == Some(id),
                "Wrong WSL profile selected"
            );
            ensure!(
                doc["model_providers"][id]["base_url"].as_str() == Some(endpoint),
                "WSL profile does not contain the selected provider endpoint"
            );
            ensure!(
                doc["model_providers"][id]["env_key"].as_str() == Some(key),
                "WSL profile does not contain the selected provider key mapping"
            );
            selected.push((id, profile));
        }
        ensure!(
            selected[0].1 != selected[1].1,
            "Provider switch reused a different profile"
        );
        for (id, profile) in selected {
            let config = format!("{home}/.codex/{profile}.config.toml");
            let bytes = place
                .read(&config, crate::local_fs::CODEX_PROFILE_LIMIT)?
                .unwrap();
            let doc: toml::Table = toml::from_slice(&bytes)?;
            ensure!(
                doc["model_provider"].as_str() == Some(id),
                "Provider profile was overwritten"
            );
        }
        Ok(())
    }
}
