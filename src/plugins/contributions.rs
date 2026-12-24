//! Data-only declarations. No plugin string is evaluated as shell input.
use super::{Item, Kind, Panel, Status};
use crate::model::Language;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Contributions {
    pub commands: Vec<Command>,
    pub menus: Vec<Menu>,
    pub settings: Vec<Setting>,
    pub status_bar: Option<StatusBar>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    pub id: String,
    pub title: String,
    pub action: Operation,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Operation {
    Notify(String),
    Toggle(String),
    Native,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Menu {
    pub location: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setting {
    pub key: String,
    pub title: String,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct StatusBar {
    pub text: String,
    pub command: String,
    #[serde(default)]
    pub setting: Option<String>,
    #[serde(default)]
    pub off_text: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Shortcut {
    pub glyph: &'static str,
    pub(super) confirmed: bool,
    pub plugin: String,
    pub version: String,
    pub command: String,
    pub title: String,
    pub name: String,
}

pub(crate) const AGENT_ACTIVITY: &str = "host.agentActivity";

fn key(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(super) fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len()<=max && !s.chars().any(|c| c.is_control() ||
        matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Contributions {
    pub(super) fn validate(&self, kind: Kind) -> Result<()> {
        ensure!(
            kind != Kind::Resource || self == &Self::default(),
            "资源包不能注册命令 / Resource packages cannot register actions"
        );
        ensure!(
            self.commands.len() <= 24 && self.settings.len() <= 24 && self.menus.len() <= 8,
            "扩展项超限 / Too many contributions"
        );
        let mut keys = HashSet::new();
        for s in &self.settings {
            ensure!(
                s.key != AGENT_ACTIVITY || (kind == Kind::Native && !s.default),
                "智能体状态仅供原生插件手动开启 / Agent activity must be opt-in and native"
            );
            ensure!(
                key(&s.key) && keys.insert(&s.key) && label(&s.title, 144),
                "无效或重复的插件设置 / Invalid or duplicate setting"
            );
        }
        let mut commands = HashSet::new();
        for c in &self.commands {
            ensure!(
                key(&c.id) && commands.insert(&c.id) && label(&c.title, 120),
                "无效或重复命令 / Invalid or duplicate command"
            );
            let valid = match &c.action {
                Operation::Toggle(k) => k != AGENT_ACTIVITY && keys.contains(k),
                Operation::Notify(text) => label(text, 360),
                Operation::Native => kind == Kind::Native,
            };
            ensure!(valid, "无效的命令动作 / Invalid command action");
        }
        let mut menus = HashSet::new();
        for m in &self.menus {
            ensure!(
                matches!(m.location.as_str(), "file.context" | "terminal.context")
                    && commands.contains(&m.command)
                    && menus.insert((&m.location, &m.command)),
                "无效的菜单声明 / Invalid menu registration"
            );
        }
        if let Some(s) = &self.status_bar {
            ensure!(
                commands.contains(&s.command)
                    && label(&s.text, 60)
                    && match (&s.setting, &s.off_text) {
                        (None, None) => true,
                        (Some(k), Some(text)) => keys.contains(k) && label(text, 60),
                        _ => false,
                    },
                "无效的状态栏声明 / Invalid status item"
            );
        }
        Ok(())
    }
}

impl Item {
    pub fn active(&self) -> bool {
        self.enabled
            && match self.status {
                Status::Running(_) => true,
                Status::Ready => self.manifest.kind != Kind::Native,
                _ => false,
            }
    }
    pub fn shortcut(&self, command: &Command, lang: Language) -> Shortcut {
        Shortcut {
            plugin: self.manifest.id.clone(),
            version: self.manifest.version.clone(),
            command: command.id.clone(),
            title: self
                .manifest
                .localized(lang, &format!("command.{}", command.id), &command.title)
                .to_owned(),
            name: self.manifest.display_name(lang).to_owned(),
            glyph: self.manifest.glyph("Puzzle"),
            confirmed: false,
        }
    }
}

impl Panel {
    pub(crate) fn commands_at(&self, location: &str, lang: Language) -> Vec<Shortcut> {
        let mut out = Vec::new();
        for item in self.items.iter().filter(|i| i.active()) {
            let c = &item.manifest.contributes;
            if location == "statusBar" && c.status_bar.is_none() {
                continue;
            }
            for command in &c.commands {
                if location == "statusBar" {
                    if let Some(s) = &c.status_bar
                        && s.command == command.id
                    {
                        let mut shortcut = item.shortcut(command, lang);
                        shortcut.title = if s
                            .setting
                            .as_ref()
                            .is_some_and(|k| item.values.get(k) == Some(&false))
                        {
                            item.manifest.localized(
                                lang,
                                "status.offText",
                                s.off_text.as_ref().unwrap_or(&s.text),
                            )
                        } else {
                            item.manifest.localized(lang, "status.text", &s.text)
                        }
                        .to_owned();
                        out.push(shortcut);
                    }
                } else if location == "palette"
                    || c.menus
                        .iter()
                        .any(|m| m.location == location && m.command == command.id)
                {
                    out.push(item.shortcut(command, lang));
                }
            }
        }
        out
    }
}
