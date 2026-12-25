//! Local package management. Only explicitly started native plugins get a process.
//! The workspace writer owns the registry; a read-only instance can only inspect it.
pub(crate) mod capabilities;
pub(crate) mod catalog;
mod contributions;
mod exchange;
#[cfg(windows)]
mod profile_import;
pub(crate) use contributions::{AGENT_ACTIVITY, Contributions, Setting, Shortcut};
pub(crate) mod events;
mod host;
mod package;
pub(crate) use package::details::{screenshot, storage_size};
mod panel;
mod popup;
mod presentation;
mod registry;
mod runtime;
pub(crate) use runtime::terminal as terminal_stream;
mod services;
mod store;
#[cfg(test)]
mod tests;
pub(crate) mod trust;

pub(crate) use panel::Panel;

const STORE_KEY: Option<&str> = option_env!("CLI_MANAGER_PLUGIN_PUBLIC_KEY");

pub(crate) fn store_configured() -> bool {
    STORE_KEY.is_some_and(|key| !key.trim().is_empty())
}
pub(crate) use registry::Preview;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Resource,
    Declarative,
    Native,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: u32,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    pub description: String,
    pub target: String,
    pub entry: String,
    #[serde(default)]
    pub meta: Metadata,
    #[serde(default)]
    pub contributes: Contributions,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional: Vec<String>,
    #[serde(deserialize_with = "package::unique_strings")]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Metadata {
    pub author: String,
    pub category: String,
    pub keywords: Vec<String>,
    pub changelog: String,
    pub license: String,
    pub repository: String,
    pub issues: String,
    pub min_host: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub max_host: String,
    pub screenshot: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "presentation::Locales::is_empty")]
    pub locales: presentation::Locales,
}

impl Metadata {
    pub(super) fn validate(&self) -> anyhow::Result<()> {
        use anyhow::ensure;
        use contributions::label;
        let valid_link = |s: &str| {
            s.is_empty()
                || (s.starts_with("https://github.com/")
                    && label(s, 320)
                    && url::Url::parse(s).is_ok_and(|u| {
                        u.host_str() == Some("github.com")
                            && u.path_segments()
                                .is_some_and(|p| p.filter(|s| !s.is_empty()).count() >= 2)
                    }))
        };
        ensure!(
            (self.author.is_empty() || label(&self.author, 120))
                && (self.license.is_empty() || label(&self.license, 96))
                && self.changelog.len() <= 4096
                && self
                    .changelog
                    .lines()
                    .all(|s| s.is_empty() || label(s, 4096))
                && self.keywords.len() <= 16
                && self.keywords.iter().all(|k| label(k, 64))
                && matches!(
                    self.category.as_str(),
                    "" | "development"
                        | "productivity"
                        | "appearance"
                        | "system"
                        | "vcs"
                        | "ai"
                        | "other"
                )
                && valid_link(&self.repository)
                && valid_link(&self.issues),
            "插件市场信息无效 / Invalid plugin metadata"
        );
        let version = |s: &str| -> anyhow::Result<Option<semver::Version>> {
            ensure!(s.len() <= 64, "无效的宿主版本 / Invalid host version");
            Ok((!s.is_empty())
                .then(|| semver::Version::parse(s))
                .transpose()?)
        };
        if let (Some(min), Some(max)) = (version(&self.min_host)?, version(&self.max_host)?) {
            ensure!(
                min.cmp_precedence(&max).is_le(),
                "宿主版本范围无效 / Invalid host version range"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Disabled,
    Ready,
    Running(u32),
    Failed(String),
    Blocked(String),
}

#[derive(Debug, Clone)]
pub(crate) struct LogEntry {
    pub time: String,
    pub zh: &'static str,
    pub en: &'static str,
    pub pid: Option<u32>,
}
impl LogEntry {
    pub(crate) fn display(&self, lang: crate::model::Language) -> String {
        let suffix = self
            .pid
            .map(|pid| format!(" · PID {pid}"))
            .unwrap_or_default();
        format!("{} · {}{suffix}", self.time, lang.t(self.zh, self.en))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub origin: trust::Origin,
    pub manifest: Manifest,
    pub enabled: bool,
    pub status: Status,
    pub values: BTreeMap<String, serde_json::Value>,
    pub previous: Option<Manifest>,
    pub startup_ms: Option<u64>,
    pub log: Vec<LogEntry>,
    pub usage: Option<(u64, Option<f32>)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Trust(trust::Change),
    Refresh,
    Install,
    Enable(String),
    Disable(String),
    Uninstall(String),
    Start(String),
    Stop(String),
    Restart(String),
    Rollback(String),
    Ping(String),
    Configure(String, String, bool),
    SetField(String, String, serde_json::Value),
    ResetFields(String),
}
