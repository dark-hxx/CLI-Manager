//! 主题包声明：只有颜色。宿主按名字取色并补齐没写的部分，不执行样式表，也不加载图片或字体。
use super::{key, label};
use crate::{
    settings::{contrast_ratio as ratio, mix, terminal::TerminalPalette},
    style::Theme,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::collections::BTreeMap;

pub(super) const MAX_THEMES: usize = 64;
const REQUIRED: [&str; 3] = ["background", "text", "primary"];
const COLORS: [&str; 19] = [
    "background",
    "sidebar",
    "navigation",
    "panel",
    "raised",
    "border",
    "hover",
    "pressed",
    "text",
    "secondary",
    "muted",
    "accent",
    "active",
    "primary",
    "primaryHover",
    "onPrimary",
    "error",
    "success",
    "info",
];
/// 顺序与 `Theme::syntax` 一致。
const SYNTAX: [&str; 8] = [
    "keyword", "type", "function", "number", "string", "comment", "property", "operator",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Color(u32);

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:06x}", self.0))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        raw.strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(Self)
            .ok_or_else(|| D::Error::custom("expected a #rrggbb color"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tone {
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThemeSpec {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    appearance: Tone,
    colors: BTreeMap<String, Color>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    syntax: BTreeMap<String, Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal: Option<Terminal>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminal {
    background: Color,
    foreground: Color,
    cursor: Color,
    selection: Color,
    ansi: [Color; 16],
}

impl ThemeSpec {
    pub(crate) fn light(&self) -> bool {
        self.appearance == Tone::Light
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            key(&self.id)
                && label(&self.title, 120)
                && (self.description.is_empty() || label(&self.description, 360)),
            "主题名称无效 / Invalid theme name"
        );
        for name in REQUIRED {
            self.colors
                .get(name)
                .with_context(|| format!("主题缺少颜色 {name} / Missing theme color"))?;
        }
        ensure!(
            self.colors.keys().all(|k| COLORS.contains(&k.as_str()))
                && self.syntax.keys().all(|k| SYNTAX.contains(&k.as_str())),
            "主题含未知颜色名 / Unknown theme color"
        );
        let p = self.theme();
        ensure!(
            p.light_surface() == self.light(),
            "主题的深浅与背景色不符 / Appearance does not match the background"
        );
        // 看不清正文或按钮的主题装上之后很难自己改回来，直接拒绝。
        ensure!(
            [p.bg, p.panel, p.rail].iter().all(|bg| {
                ratio(p.text, *bg) >= 4.5 && ratio(p.sub, *bg) >= 3. && ratio(p.muted, *bg) >= 2.5
            }) && ratio(p.on_primary, p.primary) >= 3.,
            "主题的文字与背景对比度不足 / Theme text is hard to read"
        );
        if let Some(t) = &self.terminal {
            ensure!(
                ratio(t.foreground.0, t.background.0) >= 4.5,
                "主题的终端文字与背景对比度不足 / Terminal text is hard to read"
            );
        }
        Ok(())
    }

    /// 只写了背景、文字和强调色也能用，其余从这三个颜色推出来。
    pub(crate) fn theme(&self) -> Theme {
        let light = self.light();
        let get = |name: &str| self.colors.get(name).map(|c| c.0);
        let base = Theme::new(light);
        let bg = get("background").unwrap_or(base.bg);
        let text = get("text").unwrap_or(base.text);
        let primary = get("primary").unwrap_or(base.primary);
        let panel = get("panel").unwrap_or(if light {
            mix(bg, 0xffffff, 60)
        } else {
            mix(bg, text, 6)
        });
        let mut syntax = base.syntax;
        for (slot, name) in syntax.iter_mut().zip(SYNTAX) {
            if let Some(c) = self.syntax.get(name) {
                *slot = c.0;
            }
        }
        Theme {
            bg,
            text,
            primary,
            panel,
            syntax,
            rail: get("sidebar").unwrap_or(mix(bg, text, 3)),
            nav: get("navigation").unwrap_or(mix(bg, text, 5)),
            raised: get("raised").unwrap_or(mix(bg, text, 9)),
            line: get("border").unwrap_or(mix(bg, text, 14)),
            hover: get("hover").unwrap_or(mix(panel, text, 7)),
            pressed: get("pressed").unwrap_or(mix(panel, text, 12)),
            active: get("active").unwrap_or(mix(panel, primary, 20)),
            sub: get("secondary").unwrap_or(mix(bg, text, 80)),
            muted: get("muted").unwrap_or(mix(bg, text, 62)),
            accent: get("accent").unwrap_or(if ratio(primary, bg) < 4.5 {
                mix(primary, text, 30)
            } else {
                primary
            }),
            primary_hover: get("primaryHover").unwrap_or(mix(
                primary,
                if light { 0 } else { 0xffffff },
                12,
            )),
            on_primary: get("onPrimary").unwrap_or(if ratio(primary, 0xffffff) >= 4. {
                0xffffff
            } else {
                0x101113
            }),
            red: get("error").unwrap_or(base.red),
            green: get("success").unwrap_or(base.green),
            blue: get("info").unwrap_or(base.blue),
            ..base
        }
    }

    pub(crate) fn terminal(&self) -> TerminalPalette {
        let Some(t) = &self.terminal else {
            return TerminalPalette::matching(self.theme());
        };
        TerminalPalette {
            background: t.background.0,
            foreground: t.foreground.0,
            cursor: t.cursor.0,
            selection: t.selection.0,
            ansi: t.ansi.map(|c| c.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Language::{Chinese, English},
        plugins::Manifest,
    };
    use serde_json::{Value, json};

    fn package() -> Value {
        json!({
            "id":"demo.theme","name":"Paper","type":"resource","version":"1.0.0",
            "target":"universal","apiVersion":1,"entry":"theme.json","files":{},
            "requires":["ui.themes.v1"],
            "meta":{"locales":{"zh-CN":{"theme.paper":"纸","themeDesc.paper":"米色"}}},
            "contributes":{"themes":[{
                "id":"paper","title":"Paper","description":"Cream","appearance":"light",
                "colors":{"background":"#fbf7ef","text":"#2b2621","primary":"#8a4b2f"}
            }]}
        })
    }

    fn check(v: &Value) -> Result<Manifest> {
        let m: Manifest = serde_json::from_value(v.clone())?;
        m.contributes.validate(m.kind)?;
        m.validate_declarations()?;
        m.validate_presentation()?;
        m.compatible()?;
        Ok(m)
    }

    #[test]
    fn three_colors_are_enough_and_the_rest_is_derived() -> Result<()> {
        let m = check(&package())?;
        assert_eq!(m, serde_json::from_slice(&serde_json::to_vec(&m)?)?);
        assert_eq!(m.localized(Chinese, "theme.paper", "Paper"), "纸");
        assert_eq!(m.localized(English, "theme.paper", "Paper"), "Paper");
        let spec = &m.contributes.themes[0];
        let p = spec.theme();
        assert_eq!((p.bg, p.text, p.primary), (0xfbf7ef, 0x2b2621, 0x8a4b2f));
        assert_eq!(p.on_primary, 0xffffff);
        assert!(p.panel != p.hover && p.hover != p.pressed && p.pressed != p.active);
        assert_eq!(p.syntax, Theme::new(true).syntax);
        let terminal = spec.terminal();
        assert_eq!((terminal.background, terminal.foreground), (p.bg, p.text));
        Ok(())
    }

    #[test]
    fn unreadable_mislabelled_or_undeclared_themes_are_rejected() {
        let broken: [fn(&mut Value); 10] = [
            |v| v["contributes"]["themes"][0]["colors"]["text"] = json!("#e8e0d0"),
            |v| v["contributes"]["themes"][0]["colors"]["onPrimary"] = json!("#8a5b3f"),
            |v| v["contributes"]["themes"][0]["appearance"] = json!("dark"),
            |v| v["contributes"]["themes"][0]["colors"]["shadow"] = json!("#000000"),
            |v| v["contributes"]["themes"][0]["colors"]["panel"] = json!("url(x)"),
            |v| {
                v["contributes"]["themes"][0]["colors"]
                    .as_object_mut()
                    .unwrap()
                    .remove("primary");
            },
            |v| {
                let copy = v["contributes"]["themes"][0].clone();
                v["contributes"]["themes"]
                    .as_array_mut()
                    .unwrap()
                    .push(copy);
            },
            |v| v["requires"] = json!([]),
            |v| {
                v["requires"] = json!([]);
                v["optional"] = json!(["ui.themes.v1"]);
            },
            |v| v["meta"]["locales"]["zh-CN"]["theme.other"] = json!("别的"),
        ];
        for (i, change) in broken.into_iter().enumerate() {
            let mut v = package();
            change(&mut v);
            assert!(check(&v).is_err(), "case {i}");
        }
        // 资源包可以带主题，仍然不能注册命令。
        let mut v = package();
        v["contributes"]["commands"] = json!([{"id":"x","title":"X","action":{"notify":"x"}}]);
        assert!(check(&v).is_err());
        v["type"] = json!("declarative");
        assert!(check(&v).is_ok());
    }
}
