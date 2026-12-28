//! 应用主题全部来自主题包插件。内置主题包的数据编进主程序：插件登记读完之前用它，
//! 所选主题被停用或卸载后退回其中的 Claude，界面不会没有颜色。
mod page;

use super::terminal::TerminalPalette;
use crate::{
    model::Language,
    plugins::{Item, Manifest, ThemeSpec},
    style::Theme,
};
use std::{
    fmt,
    sync::{Arc, LazyLock},
};

const BUILTIN: &str = "cli-manager.themes";
/// 新工作区的默认主题，也是所选主题不可用时的后备。
pub(super) const CLAUDE_LIGHT: &str = "cli-manager.themes/claude-light";
pub(super) const CLAUDE_DARK: &str = "cli-manager.themes/claude-dark";

/// 旧版按序号保存配色，顺序不能变。
pub(super) const LEGACY_LIGHT: [&str; 12] = [
    "cli-manager.themes/code-daylight",
    "cli-manager.themes/nord-snow",
    "cli-manager.themes/rose-dawn",
    "cli-manager.themes/warm-paper",
    "cli-manager.themes/cream-green",
    "cli-manager.themes/ink-red",
    "cli-manager.themes/emerald-mist",
    "cli-manager.themes/saas-dashboard",
    "cli-manager.themes/apple-pure",
    "cli-manager.themes/apple-mist",
    "cli-manager.themes/apple-warm",
    "cli-manager.themes/apple-mono",
];
pub(super) const LEGACY_DARK: [&str; 12] = [
    "cli-manager.themes/code-midnight",
    "cli-manager.themes/nord-frost",
    "cli-manager.themes/rose-moon",
    "cli-manager.themes/night-indigo",
    "cli-manager.themes/forest-night",
    "cli-manager.themes/graphite-red",
    "cli-manager.themes/investment-platform",
    "cli-manager.themes/github-dark",
    "cli-manager.themes/catppuccin-mocha",
    "cli-manager.themes/terminal-green",
    "cli-manager.themes/dracula-purple",
    "cli-manager.themes/carbon-black",
];

static EMBEDDED: LazyLock<Catalog> = LazyLock::new(|| {
    Catalog(Arc::new(Themes {
        packs: vec![embedded()],
        loaded: false,
    }))
});

fn embedded() -> Pack {
    let source = || -> serde_json::Result<Manifest> {
        let mut raw: serde_json::Value = serde_json::from_str(include_str!(
            "../../plugin-store/plugins/cli-manager.themes/plugin.json"
        ))?;
        let zh: serde_json::Value = serde_json::from_str(include_str!(
            "../../plugin-store/plugins/cli-manager.themes/locales/zh-CN.json"
        ))?;
        raw["target"] = "universal".into();
        raw["files"] = serde_json::json!({});
        raw["meta"]["locales"] = serde_json::json!({"zh-CN": zh});
        serde_json::from_value(raw)
    };
    // 数据随源码编译，测试保证它能解析。
    Pack::new(&source().expect("embedded theme pack"))
}

pub(super) struct Choice {
    pub key: String,
    pub spec: ThemeSpec,
    pub theme: Theme,
    pub terminal: TerminalPalette,
    /// 中文、英文。
    names: [String; 2],
    notes: [String; 2],
}

pub(super) struct Pack {
    pub id: String,
    pub version: String,
    names: [String; 2],
    pub choices: Vec<Choice>,
}

fn local(pair: &[String; 2], lang: Language) -> &str {
    &pair[usize::from(lang == Language::English)]
}

impl Pack {
    fn new(m: &Manifest) -> Self {
        let both = |key: &str, fallback: &str| {
            [Language::Chinese, Language::English]
                .map(|lang| m.localized(lang, key, fallback).to_owned())
        };
        let choices = m.contributes.themes.iter().map(|spec| Choice {
            key: format!("{}/{}", m.id, spec.id),
            theme: spec.theme(),
            terminal: spec.terminal(),
            names: both(&format!("theme.{}", spec.id), &spec.title),
            notes: both(&format!("themeDesc.{}", spec.id), &spec.description),
            spec: spec.clone(),
        });
        Self {
            id: m.id.clone(),
            version: m.version.clone(),
            names: both("name", &m.name),
            choices: choices.collect(),
        }
    }

    pub(super) fn name(&self, lang: Language) -> &str {
        local(&self.names, lang)
    }
}

impl Choice {
    pub(super) fn name(&self, lang: Language) -> &str {
        local(&self.names, lang)
    }
    pub(super) fn note(&self, lang: Language) -> &str {
        local(&self.notes, lang)
    }
}

pub(super) struct Themes {
    pub packs: Vec<Pack>,
    /// 已按插件登记整理过；之前只有内置主题包。
    loaded: bool,
}

/// 复制设置时共用同一份，不重新解析。
#[derive(Clone)]
pub(super) struct Catalog(Arc<Themes>);

impl Default for Catalog {
    fn default() -> Self {
        EMBEDDED.clone()
    }
}

impl fmt::Debug for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Catalog({} packs)", self.0.packs.len())
    }
}

fn contributors(items: &[Item]) -> impl Iterator<Item = &Manifest> {
    items
        .iter()
        .filter(|item| item.active() && !item.manifest.contributes.themes.is_empty())
        .map(|item| &item.manifest)
}

impl Catalog {
    fn from_items(items: &[Item]) -> Self {
        let mut packs: Vec<_> = contributors(items).map(Pack::new).collect();
        // 内置主题包排在最前；停用后仍留下 Claude，不会一个都选不了。
        packs.sort_by_key(|pack| pack.id != BUILTIN);
        if packs.first().is_none_or(|pack| pack.id != BUILTIN) {
            let mut pack = embedded();
            pack.choices
                .retain(|c| [CLAUDE_LIGHT, CLAUDE_DARK].contains(&c.key.as_str()));
            packs.insert(0, pack);
        }
        Self(Arc::new(Themes {
            packs,
            loaded: true,
        }))
    }

    fn matches(&self, items: &[Item]) -> bool {
        self.0.loaded
            && contributors(items)
                .filter(|m| m.id != BUILTIN)
                .map(|m| (&m.id, &m.version))
                .eq(self
                    .0
                    .packs
                    .iter()
                    .filter(|p| p.id != BUILTIN)
                    .map(|p| (&p.id, &p.version)))
            && contributors(items)
                .find(|m| m.id == BUILTIN)
                .map_or(2, |m| m.contributes.themes.len())
                == self.0.packs[0].choices.len()
    }

    pub(super) fn packs(&self) -> &[Pack] {
        &self.0.packs
    }

    pub(super) fn loaded(&self) -> bool {
        self.0.loaded
    }

    pub(super) fn find(&self, key: &str, light: bool) -> Option<&Choice> {
        self.0
            .packs
            .iter()
            .flat_map(|pack| &pack.choices)
            .find(|c| c.key == key && c.spec.light() == light)
    }

    pub(super) fn fallback(light: bool) -> &'static Choice {
        let key = if light { CLAUDE_LIGHT } else { CLAUDE_DARK };
        EMBEDDED.find(key, light).expect("embedded Claude theme")
    }
}

impl crate::workspace::Workspace {
    /// 插件启用、停用或升级后更新可选主题。没有变化时只比较编号，每帧调用也便宜。
    pub(crate) fn sync_themes(&mut self) {
        let catalog = &mut self.prefs.appearance.general.catalog;
        if self.plugins.loaded() && !catalog.matches(&self.plugins.items) {
            *catalog = Catalog::from_items(&self.plugins.items);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::palettes::mix, super::palettes::ratio, *};
    use crate::plugins::Status;

    fn item(manifest: Manifest, enabled: bool) -> Item {
        Item {
            manifest,
            enabled,
            origin: Default::default(),
            status: if enabled {
                Status::Ready
            } else {
                Status::Disabled
            },
            values: Default::default(),
            previous: None,
            usage: None,
        }
    }

    fn package(id: &str) -> Manifest {
        serde_json::from_value(serde_json::json!({
            "id":id,"name":"Paper","type":"resource","version":"1.0.0",
            "target":"universal","apiVersion":1,"entry":"theme.json","files":{},
            "requires":["ui.themes.v1"],
            "contributes":{"themes":[{"id":"paper","title":"Paper","appearance":"light",
                "colors":{"background":"#fbf7ef","text":"#2b2621","primary":"#8a4b2f"}}]}
        }))
        .unwrap()
    }

    fn builtin() -> Manifest {
        let mut m = package(BUILTIN);
        let pack = embedded();
        m.contributes.themes = pack.choices.into_iter().map(|c| c.spec).collect();
        m
    }

    #[test]
    fn every_legacy_palette_was_ported_and_claude_leads() {
        let catalog = Catalog::default();
        let keys: Vec<_> = catalog.packs()[0]
            .choices
            .iter()
            .map(|c| c.key.as_str())
            .collect();
        assert_eq!(keys[..2], [CLAUDE_LIGHT, CLAUDE_DARK]);
        assert_eq!(keys.len(), 26);
        for (light, legacy) in [(true, LEGACY_LIGHT), (false, LEGACY_DARK)] {
            for key in legacy {
                assert!(catalog.find(key, light).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn packs_follow_the_enabled_plugins_and_claude_always_remains() {
        let paper = "demo.paper/paper";
        let items = [item(package("demo.paper"), true), item(builtin(), true)];
        let all = Catalog::from_items(&items);
        assert!(all.matches(&items) && !Catalog::default().matches(&items));
        assert_eq!(all.packs()[0].id, BUILTIN);
        assert!(all.find(paper, true).is_some() && all.find(paper, false).is_none());

        let items = [item(package("demo.paper"), false), item(builtin(), false)];
        assert!(!all.matches(&items));
        let left = Catalog::from_items(&items);
        assert!(left.matches(&items));
        assert!(left.find(paper, true).is_none());
        assert!(left.find(LEGACY_LIGHT[0], true).is_none());
        for (key, light) in [(CLAUDE_LIGHT, true), (CLAUDE_DARK, false)] {
            assert!(left.find(key, light).is_some());
        }
    }

    #[test]
    fn code_daylight_chrome_and_midnight_use_paired_surfaces() {
        let catalog = Catalog::default();
        let daylight = catalog.find(LEGACY_LIGHT[0], true).unwrap().theme;
        assert_eq!(daylight.panel, 0xffffff);
        assert_eq!(mix(daylight.panel, daylight.line, 24), 0xf3f4f7);
        assert_eq!(mix(daylight.panel, daylight.rail, 82), 0xf3f5f8);
        assert_eq!(daylight.raised, 0xe9edf2);
        assert_eq!(daylight.primary_hover, 0x0755b1);
        let midnight = catalog.find(LEGACY_DARK[0], false).unwrap().theme;
        assert_eq!(midnight.rail, 0x252526);
        assert_eq!(midnight.raised, 0x303033);
        assert_eq!(midnight.on_primary, 0x142438);
    }

    #[test]
    fn white_button_labels_stay_readable_in_both_states() {
        let catalog = Catalog::default();
        for (key, light) in [
            (LEGACY_LIGHT[9], true),
            (CLAUDE_LIGHT, true),
            (CLAUDE_DARK, false),
        ] {
            let p = catalog.find(key, light).unwrap().theme;
            assert_eq!(p.on_primary, 0xffffff);
            assert!(ratio(p.primary, p.on_primary) >= 4.5, "{key}");
            assert!(ratio(p.primary_hover, p.on_primary) >= 4., "{key}");
        }
    }

    #[test]
    fn every_theme_has_a_legible_preview_and_distinct_controls() {
        for c in &Catalog::default().packs()[0].choices {
            c.spec.validate().unwrap();
            let name = c.key.as_str();
            let p = c.theme;
            assert!(ratio(p.text, p.panel) > 5.);
            assert!(ratio(p.primary, p.on_primary) > 3.9, "{name}");
            assert_ne!(p.panel, p.hover);
            assert_ne!(p.hover, p.pressed);
            assert_ne!(p.pressed, p.active);
            assert_ne!(p.primary, p.primary_hover);
            assert_ne!(p.active, p.bg);
            let over = |base, rgba: u32| mix(base, rgba >> 8, (rgba & 255) * 100 / 255);
            for surface in [p.bg, p.rail, p.panel, p.raised] {
                let [track, thumb] = p.segment_colors();
                let track = over(surface, track);
                let thumb = over(track, thumb);
                assert!(ratio(track, surface) > 1.05, "{name}");
                assert!(ratio(track, thumb) > 1.1, "{name}");
                assert!(ratio(p.text, thumb) > 4.5, "{name}");
                assert!(ratio(p.sub, track) > 4., "{name}");
            }
            for color in p.syntax {
                assert!(ratio(color, p.panel) >= 3., "{name} {color:06x}");
            }
        }
    }
}
