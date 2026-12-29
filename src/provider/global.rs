//! 显式 CLI Home 操作。和项目启动、工作区默认值、普通供应商保存完全分开。
mod files;
mod materialize;
use crate::model::{Language, Settings, Tool, cli_home::config_dir};
use files::Contents;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) struct Status {
    pub matches: Vec<u64>,
    pub restore: Result<bool, String>,
    pub drift: bool,
}

pub(crate) struct Preview {
    pub dir: PathBuf,
    pub tool: Tool,
    pub provider: Option<u64>,
    pub changes: Vec<Change>,
    pub http: bool,
    digest: [u8; 32],
}

pub(crate) struct Change {
    pub name: String,
    pub action: &'static str,
    pub fields: Vec<String>,
}

fn directory(prefs: &Settings, tool: Tool) -> Result<PathBuf, String> {
    config_dir(tool, prefs.session_sources.home(tool))
        .filter(|dir| crate::wsl::unc(dir).is_none())
        .ok_or_else(|| {
            prefs
                .lang
                .t(
                    "全局配置仅支持本机 CLI Home",
                    "Global settings require a local CLI Home",
                )
                .into()
        })
}

pub(crate) fn inspect(prefs: &Settings, tool: Tool) -> Result<Status, String> {
    let lang = prefs.lang;
    let dir = directory(prefs, tool)?;
    let current = files::read(&dir, tool, lang)?;
    let common = prefs.common(tool);
    let mut matches = Vec::new();
    let mut drift = false;
    for item in prefs
        .providers
        .iter()
        .filter(|p| p.tool == tool && p.managed.is_some())
    {
        if materialize::matches(item, common, &current, lang) {
            matches.push(item.id);
            drift |= materialize::project(item, common, &current, lang).is_ok_and(|next| {
                next.iter().any(|(name, value)| {
                    parsed(name, current.get(name)) != parsed(name, Some(value))
                })
            });
        }
    }
    let restore = files::rollback(&dir, tool, &current, lang)
        .map(|v| v.is_some_and(|previous| previous != current));
    Ok(Status {
        matches,
        restore,
        drift,
    })
}

fn parsed(name: &str, raw: Option<&String>) -> Option<serde_json::Value> {
    let raw = raw?.trim_start_matches('\u{feff}');
    if name == "config.toml" {
        toml::from_str(raw).ok()
    } else {
        serde_json::from_str(raw).ok()
    }
}

// CLI 文件可含令牌、用户目录和任意命令。只显示已知字段名，绝不把原文或未知键带回 UI。
fn differences(before: &Contents, after: &Contents, lang: Language) -> Vec<Change> {
    let mut changes = Vec::new();
    for name in ["config.toml", "auth.json", "settings.json"] {
        let a = before.get(name);
        let b = after.get(name);
        if a == b {
            continue;
        }
        let action = if a.is_none() {
            lang.t("新建", "Create")
        } else if b.is_none() {
            lang.t("删除", "Delete")
        } else {
            lang.t("修改", "Update")
        };
        let from = parsed(name, a).unwrap_or_default();
        let to = parsed(name, b).unwrap_or_default();
        let mut fields = Vec::new();
        let keys = match name {
            "auth.json" => &[
                "OPENAI_API_KEY",
                "auth_mode",
                "tokens",
                "last_refresh",
                "auth",
                "api_key",
            ][..],
            "settings.json" => &["model", "env"][..],
            _ => &[
                "model_provider",
                "model_providers",
                "model",
                "model_reasoning_effort",
                "model_reasoning_summary",
                "model_verbosity",
                "model_context_window",
                "model_auto_compact_token_limit",
                "service_tier",
                "features",
                "tui",
                "personality",
                "base_url",
                "wire_api",
                "requires_openai_auth",
                "env_key",
            ][..],
        };
        for &key in keys {
            if from.get(key) != to.get(key) {
                let op = if to.get(key).is_none() {
                    "−"
                } else if from.get(key).is_none() {
                    "+"
                } else {
                    "~"
                };
                fields.push(format!("{op} {key}"));
            }
        }
        if name == "settings.json" {
            for key in [
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_MODEL",
                "ANTHROPIC_CUSTOM_HEADERS",
                "MAX_THINKING_TOKENS",
            ] {
                if from["env"].get(key) != to["env"].get(key) {
                    fields.push(key.to_owned());
                }
            }
            for role in super::ClaudeRole::ALL {
                for key in std::iter::once(role.key().to_owned()).chain(role.label_key()) {
                    if from["env"].get(&key) != to["env"].get(&key) {
                        fields.push(key);
                    }
                }
            }
        }
        if fields.is_empty()
            || [&from, &to].iter().any(|v| {
                v.as_object().is_some_and(|obj| {
                    obj.keys()
                        .any(|k| !keys.contains(&k.as_str()) && from.get(k) != to.get(k))
                })
            })
        {
            fields.push(
                lang.t("其他内容或格式", "Other contents or formatting")
                    .into(),
            );
        }
        changes.push(Change {
            name: name.into(),
            action,
            fields,
        });
    }
    changes
}

fn fingerprint(before: &Contents, after: &Contents) -> [u8; 32] {
    let mut hash = Sha256::new();
    for files in [before, after] {
        hash.update(files.len().to_le_bytes());
        for (name, value) in files {
            hash.update(name.as_bytes());
            hash.update(value.len().to_le_bytes());
            hash.update(value.as_bytes());
        }
    }
    hash.finalize().into()
}

fn plan(
    prefs: &Settings,
    tool: Tool,
    provider: Option<u64>,
) -> Result<(Preview, Contents, Contents), String> {
    let lang = prefs.lang;
    let dir = directory(prefs, tool)?;
    let before = files::read(&dir, tool, lang)?;
    let mut http = false;
    let after = if let Some(id) = provider {
        let item = prefs
            .providers
            .iter()
            .find(|p| p.id == id && p.tool == tool && prefs.can_route(tool, id))
            .ok_or_else(|| {
                lang.t(
                    "供应商不可用，请先检查配置和密钥",
                    "Provider unavailable. Check settings and credentials.",
                )
            })?;
        let projected = materialize::project(item, prefs.common(tool), &before, lang)?;
        http = item
            .managed
            .as_ref()
            .is_some_and(|m| m.base_url.to_ascii_lowercase().starts_with("http://"));
        projected
    } else {
        files::rollback(&dir, tool, &before, lang)?
            .ok_or_else(|| lang.t("没有可还原的备份", "No backup available"))?
    };
    let changes = differences(&before, &after, lang);
    let digest = fingerprint(&before, &after);
    Ok((
        Preview {
            dir,
            tool,
            provider,
            changes,
            http,
            digest,
        },
        before,
        after,
    ))
}

pub(crate) fn preview(
    prefs: &Settings,
    tool: Tool,
    provider: Option<u64>,
) -> Result<Preview, String> {
    plan(prefs, tool, provider).map(|(p, _, _)| p)
}

pub(crate) fn commit(prefs: &Settings, expected: Preview) -> Result<(), String> {
    let (plan, before, after) = plan(prefs, expected.tool, expected.provider)?;
    if plan.dir != expected.dir || plan.digest != expected.digest || plan.changes.is_empty() {
        return Err(prefs
            .lang
            .t("配置已变化，请重新预览", "Settings changed. Preview again.")
            .into());
    }
    files::commit(
        &plan.dir,
        plan.tool,
        &before,
        &after,
        plan.provider.is_none(),
        prefs.lang,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(windows)]
    fn apply_checks_destination_and_source_then_restores_only_previewed_files() {
        use crate::{model::Provider, provider::Managed};
        for tool in [Tool::Codex, Tool::Claude] {
            let root = tempfile::tempdir().unwrap();
            let mut prefs = Settings::default();
            prefs
                .session_sources
                .set_home(tool, Some(root.path().into()));
            let dir = directory(&prefs, tool).unwrap();
            assert!(dir.starts_with(root.path()));
            std::fs::create_dir(&dir).unwrap();
            let mut managed = Managed {
                model: "test".into(),
                base_url: "https://example.invalid".into(),
                ..Managed::new(tool)
            };
            assert!(managed.import_key(tool, "test", "fake-secret", true, true));
            let id = prefs.allocate();
            prefs.providers.push(Provider {
                id,
                name: "local".into(),
                tool,
                target: String::new(),
                managed: Some(managed),
            });
            let stale = preview(&prefs, tool, Some(id)).unwrap();
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
            prefs.providers[0].managed.as_mut().unwrap().model = "updated".into();
            assert!(commit(&prefs, stale).is_err());
            let stale = preview(&prefs, tool, Some(id)).unwrap();
            let file = if tool == Tool::Codex {
                "auth.json"
            } else {
                "settings.json"
            };
            std::fs::write(dir.join(file), "{}").unwrap();
            assert!(commit(&prefs, stale).is_err());
            commit(&prefs, preview(&prefs, tool, Some(id)).unwrap()).unwrap();
            let status = inspect(&prefs, tool).unwrap();
            assert_eq!(status.matches, vec![id]);
            assert!(status.restore.unwrap() && !status.drift);
            assert!(preview(&prefs, tool, Some(id)).unwrap().changes.is_empty());
            let backup = preview(&prefs, tool, None).unwrap();
            commit(&prefs, backup).unwrap();
            assert_eq!(
                files::read(&dir, tool, prefs.lang).unwrap(),
                Contents::from([(file.into(), "{}".into())])
            );
            assert!(!inspect(&prefs, tool).unwrap().restore.unwrap());
        }
    }
    #[test]
    fn changes_never_echo_untrusted_keys_or_values() {
        let after = Contents::from([(
            "auth.json".into(),
            r#"{"OPENAI_API_KEY":"do-not-show","private-name":"hidden"}"#.into(),
        )]);
        let report = differences(&Contents::new(), &after, Language::English);
        assert_eq!(
            report[0].fields,
            ["+ OPENAI_API_KEY", "Other contents or formatting"]
        );
        assert_ne!(
            fingerprint(&after, &Contents::new()),
            fingerprint(&Contents::new(), &after)
        );
    }
}
