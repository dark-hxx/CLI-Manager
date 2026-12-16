//! 每次启动固定一次供应商选择。只向实际目标子进程提供运行配置，不改写 CLI Home。
use super::{Language, Provider, Settings, Tool, codex};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{collections::HashMap, io::Write};
use tempfile::NamedTempFile;

pub(crate) struct LaunchProvider {
    item: Provider,
    common: String,
    lang: Language,
    resume_id: Option<String>,
}

#[derive(Default)]
pub(crate) struct Prepared {
    pub target: Option<String>,
    pub snapshot: Option<NamedTempFile>,
    codex_id: Option<String>,
}

impl Prepared {
    pub(crate) fn check_native(
        &self,
        home: Option<&std::path::Path>,
        project: &std::path::Path,
        lang: Language,
    ) -> Result<()> {
        if let Some(id) = &self.codex_id {
            codex::check_native(id, home, project, lang)?;
        }
        Ok(())
    }
}

// 为 Codex CLI 的 -c 构造 TOML 字面量，不做命令行插值，也不在 argv 中放密钥。
fn literal(value: &Value) -> Result<String> {
    match value {
        Value::String(s) => {
            ensure!(
                !s.contains('\'') && crate::terminal::safe_argument(s),
                "Unsupported setting"
            );
            Ok(format!("'{s}'"))
        }
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        Value::Object(obj) => {
            let items = obj
                .iter()
                .map(|(name, v)| {
                    ensure!(
                        name.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
                        "Invalid setting"
                    );
                    Ok(format!("{name}={}", literal(v)?))
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(format!("{{{}}}", items.join(", ")))
        }
        _ => bail!("Invalid setting"),
    }
}

pub(super) fn codex_args(root: &Value) -> Result<Vec<String>> {
    let mut args = Vec::new();
    for (name, v) in root.as_object().context("Invalid provider")? {
        if matches!(name.as_str(), "tui" | "features" | "model_providers") {
            for (key, option) in v.as_object().context("Invalid settings table")? {
                if name == "model_providers" {
                    ensure!(
                        codex::valid_id(key) && root["model_provider"] == *key,
                        "Invalid Codex provider ID"
                    );
                }
                args.push("-c".into());
                args.push(format!("{name}.{key}={}", literal(option)?));
            }
            continue;
        }
        args.push("-c".into());
        args.push(format!("{name}={}", literal(v)?));
    }
    ensure!(
        args.iter()
            .map(|s| s.encode_utf16().count() + 3)
            .sum::<usize>()
            < 7600,
        "Configuration too large"
    );
    Ok(args)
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
        let blocked = key.starts_with("FARDOCK_PROVIDER_")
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
        let mut item = item.clone();
        if let Some(m) = &mut item.managed {
            m.keys.retain(|entry| entry.active && entry.enabled);
        }
        Self {
            common: prefs.common(item.tool).into(),
            item,
            lang: prefs.lang,
            resume_id: None,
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

    pub(crate) fn prepare(
        &self,
        tool: Tool,
        args: &mut Vec<String>,
        env: &mut HashMap<String, String>,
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
        let key = m.unlock(tool).map_err(|_| {
            anyhow::anyhow!(
                self.lang
                    .t("密钥不可用，请重新输入", "Re-enter the provider key")
            )
        })?;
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
                plan.codex_id = Some(id.to_owned());
                args.splice(..0, codex_args(&config.root)?);
                env.insert(env_key.into(), key.to_string());
            }
            Tool::Claude => {
                let mut settings = tempfile::Builder::new()
                    .prefix("fardock-")
                    .suffix(".json")
                    .tempfile()?;
                settings.write_all(config.preview().map_err(anyhow::Error::msg)?.as_bytes())?;
                settings.flush()?;
                let path = settings.path().to_str().context("Invalid settings path")?;
                plan.target = Some(path.to_string());
                plan.snapshot = Some(settings);
                for (k, v) in config.root["env"].as_object().context("Invalid settings")? {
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
