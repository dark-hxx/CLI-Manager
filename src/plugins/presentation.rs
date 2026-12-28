//! Resolve display-only values without changing signed manifests or registry identity.
use super::{
    AGENT_ACTIVITY, Manifest,
    contributions::{Operation, label},
    package,
};
use crate::{
    model::Language,
    style::{self, Theme},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Locales {
    #[serde(
        rename = "zh-CN",
        deserialize_with = "package::unique_strings",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    zh: BTreeMap<String, String>,
    #[serde(
        rename = "en-US",
        deserialize_with = "package::unique_strings",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    en: BTreeMap<String, String>,
}

impl Locales {
    pub(super) fn is_empty(&self) -> bool {
        self.zh.is_empty() && self.en.is_empty()
    }
}

pub(super) fn glyph(key: &str) -> Option<&'static str> {
    Some(match key {
        "package" => "Package",
        "settings" => style::GEAR,
        "terminal" => style::TERMINAL,
        "folder" => style::FOLDER,
        "code" => style::CODE,
        "branch" => style::BRANCH,
        "palette" => style::PALETTE,
        "layers" => style::LAYERS,
        "bot" => "Bot",
        "zap" => "Zap",
        "server" => "Server",
        "activity" => "Activity",
        _ => return None,
    })
}

impl Manifest {
    pub(super) fn validate_presentation(&self) -> Result<()> {
        ensure!(
            self.meta.icon.is_empty() || glyph(&self.meta.icon).is_some(),
            "未知插件图标 / Unknown plugin icon"
        );
        let c = &self.contributes;
        let locales = &self.meta.locales;
        for (key, value) in locales.zh.iter().chain(&locales.en) {
            let max = match key.as_str() {
                "name" => 192,
                "description" => 2048,
                "status.text" if c.status_bar.is_some() => 60,
                "status.offText" if c.status_bar.as_ref().is_some_and(|s| s.off_text.is_some()) => {
                    60
                }
                _ => match key.split_once('.') {
                    Some(("setting", id))
                        if id != AGENT_ACTIVITY && c.settings.iter().any(|s| s.key == id) =>
                    {
                        144
                    }
                    Some(("command", id)) if c.commands.iter().any(|s| s.id == id) => 120,
                    Some(("theme", id)) if c.themes.iter().any(|s| s.id == id) => 120,
                    Some(("themeDesc", id)) if c.themes.iter().any(|s| s.id == id) => 360,
                    Some(("notify", id))
                        if c.commands
                            .iter()
                            .any(|s| s.id == id && matches!(s.action, Operation::Notify(_))) =>
                    {
                        360
                    }
                    _ => c.setting_label_limit(key).unwrap_or(0),
                },
            };
            ensure!(
                label(value, max),
                "无效的插件翻译 / Invalid plugin translation"
            );
        }
        Ok(())
    }

    pub(crate) fn glyph(&self, fallback: &'static str) -> &'static str {
        glyph(&self.meta.icon).unwrap_or(fallback)
    }

    pub(crate) fn localized<'a>(&'a self, lang: Language, key: &str, fallback: &'a str) -> &'a str {
        let locales = &self.meta.locales;
        let table = match lang {
            Language::Chinese => &locales.zh,
            Language::English => &locales.en,
        };
        table.get(key).map_or(fallback, String::as_str)
    }

    pub(crate) fn display_name(&self, lang: Language) -> &str {
        self.localized(lang, "name", &self.name)
    }
    pub(crate) fn description(&self, lang: Language) -> &str {
        self.localized(lang, "description", &self.description)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Presentation {
    pub lang: Language,
    pub theme: Theme,
    pub font: String,
    pub size: u8,
}

impl Presentation {
    pub(super) fn snapshot(&self) -> Value {
        let p = self.theme;
        let rgb = |color: u32| format!("#{color:06x}");
        json!({
            "locale":self.lang.t("zh-CN","en-US"),
            "light":p.light_surface(),
            "iconStyle": if p.classic {"classic"} else {"modern"},
            "fontFamily":self.font,
            "fontSize":self.size,
            "buttonHeight":style::BUTTON_HEIGHT,
            "buttonRadius":style::BUTTON_RADIUS,
            "buttonGap":style::BUTTON_GAP,
            "colors":{
                "background":rgb(p.bg),"panel":rgb(p.panel),"raised":rgb(p.raised),
                "border":rgb(p.line),"hover":rgb(p.hover),"pressed":rgb(p.pressed),
                "text":rgb(p.text),"secondary":rgb(p.sub),"muted":rgb(p.muted),
                "accent":rgb(p.accent),"active":rgb(p.active),"primary":rgb(p.primary),
                "primaryHover":rgb(p.primary_hover),"onPrimary":rgb(p.on_primary),
                "error":rgb(p.red),"success":rgb(p.green),"info":rgb(p.blue)
            }
        })
    }
}
