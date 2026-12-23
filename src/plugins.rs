//! Local package management. Only explicitly started native plugins get a process.
//! The workspace writer owns the registry; a read-only instance can only inspect it.
mod contributions;
pub(crate) use contributions::{Contributions, Shortcut};
mod host;
mod package;
mod panel;
mod registry;
mod runtime;
#[cfg(test)]
mod tests;

pub(crate) use panel::Panel;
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
    pub contributes: Contributions,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(deserialize_with = "package::unique_files")]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Disabled,
    Ready,
    Running(u32),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub manifest: Manifest,
    pub enabled: bool,
    pub status: Status,
    pub values: BTreeMap<String, bool>,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Refresh,
    Install,
    Enable(String),
    Disable(String),
    Uninstall(String),
    Start(String),
    Stop(String),
    Ping(String),
    Configure(String, String, bool),
}
