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
    // 没有主题的插件不写这个字段，旧宿主才读得懂它们的登记。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<ThemeSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    pub id: String,
    pub title: String,
    pub action: Operation,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Operation {
    Notify(String),
    Toggle(String),
    Native,
    Terminal,
    /// 早期对话模式插件的命令。只为读懂旧的登记，已不再执行。
    View(String),
    #[serde(untagged)]
    OpenPanel(PanelAction),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PanelAction {
    #[serde(rename = "type")]
    kind: String,
    panel: String,
    presentation: String,
    reuse: String,
    activation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Menu {
    pub location: String,
    pub command: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    default_visible: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    order: Option<i32>,
}

#[cfg(test)]
mod tests;

mod mounts;
pub(crate) use mounts::CARD;

mod settings;
pub(crate) use settings::Setting;

mod themes;
pub(crate) use themes::ThemeSpec;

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
    // Only shortcuts emitted by a registered mount can trigger activation.
    pub(super) location: Option<&'static str>,
    pub plugin: String,
    pub version: String,
    pub command: String,
    pub title: String,
    #[allow(dead_code)]
    status_action: Option<String>,
    pub name: String,
}

impl Shortcut {
    #[cfg(test)]
    pub(crate) fn status_tooltip(&self, lang: Language, enabled: bool) -> String {
        if !enabled {
            return format!(
                "{}\n{}",
                self.name,
                lang.t("暂不可用", "Currently unavailable")
            );
        }
        let action = self.status_action.as_deref().unwrap_or(&self.title);
        format!("{}\n{}{action}", self.name, lang.t("点击", "Click: "))
    }
}

pub(crate) const AGENT_ACTIVITY: &str = "host.agentActivity";
/// 用户是否允许插件替对端设备修改项目树，由宿主保存，插件不能自己声明或改动。
pub(crate) const PROJECTS_WRITE: &str = "host.projectsWrite";

fn key(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(crate) fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len()<=max && !s.chars().any(|c| c.is_control() ||
        matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Command {
    pub(super) fn singleton(&self) -> Option<&str> {
        match &self.action {
            Operation::OpenPanel(p) if p.reuse == "singleton" => Some(&p.panel),
            _ => None,
        }
    }
    pub(crate) fn terminal(&self) -> bool {
        self.action == Operation::Terminal
    }
}

impl Contributions {
    pub(super) fn validate(&self, kind: Kind) -> Result<()> {
        ensure!(
            kind != Kind::Resource
                || (self.commands.is_empty()
                    && self.menus.is_empty()
                    && self.settings.is_empty()
                    && self.status_bar.is_none()),
            "资源包不能注册命令 / Resource packages cannot register actions"
        );
        ensure!(
            self.themes.len() <= themes::MAX_THEMES,
            "主题数量超限 / Too many themes"
        );
        let mut names = HashSet::new();
        for theme in &self.themes {
            theme.validate()?;
            ensure!(names.insert(&theme.id), "主题编号重复 / Duplicate theme id");
        }
        ensure!(
            self.commands.len() <= 24 && self.settings.len() <= 24 && self.menus.len() <= 8,
            "扩展项超限 / Too many contributions"
        );
        let mut keys = HashSet::new();
        let mut switches = HashSet::new();
        for s in &self.settings {
            ensure!(
                key(&s.key) && keys.insert(&s.key) && s.valid(kind),
                "无效或重复的插件设置 / Invalid or duplicate setting"
            );
            if s.default.is_boolean() {
                switches.insert(&s.key);
            }
        }
        let mut commands = HashSet::new();
        for c in &self.commands {
            ensure!(
                key(&c.id)
                    && commands.insert(&c.id)
                    && label(&c.title, 120)
                    && c.icon
                        .as_ref()
                        .is_none_or(|i| super::presentation::glyph(i).is_some()),
                "无效或重复命令 / Invalid or duplicate command"
            );
            let valid = match &c.action {
                Operation::Toggle(k) => k != AGENT_ACTIVITY && switches.contains(k),
                Operation::Notify(text) => label(text, 360),
                Operation::Native => kind == Kind::Native,
                Operation::OpenPanel(action) => {
                    kind == Kind::Native
                        && action.kind == "open-panel"
                        && key(&action.panel)
                        && action.presentation == "panel"
                        && matches!(action.reuse.as_str(), "singleton" | "new")
                        && matches!(action.activation.as_str(), "onDemand" | "manual")
                }
                Operation::Terminal => kind == Kind::Native && c.confirm,
                Operation::View(name) => name == "conversation" && !c.confirm,
            };
            ensure!(valid, "无效的命令动作 / Invalid command action");
        }
        let mut menus = HashSet::new();
        for m in &self.menus {
            ensure!(
                matches!(
                    m.location.as_str(),
                    "file.context"
                        | "terminal.context"
                        | CARD
                        | "palette"
                        | "plugin-menu"
                        | "sidebar"
                ) && commands.contains(&m.command)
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
                        (Some(k), Some(text)) => switches.contains(k) && label(text, 60),
                        _ => false,
                    },
                "无效的状态栏声明 / Invalid status item"
            );
        }
        Ok(())
    }
}

impl Item {
    pub(crate) fn needs_activity_grant(&self) -> bool {
        self.manifest.needs_grant(
            self.values
                .get(AGENT_ACTIVITY)
                .and_then(serde_json::Value::as_bool)
                == Some(true),
        )
    }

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
            status_action: None,
            title: self
                .manifest
                .localized(lang, &format!("command.{}", command.id), &command.title)
                .to_owned(),
            name: self.manifest.display_name(lang).to_owned(),
            glyph: command
                .icon
                .as_deref()
                .and_then(super::presentation::glyph)
                .unwrap_or_else(|| self.manifest.glyph("Puzzle")),
            confirmed: false,
            location: None,
        }
    }
}
