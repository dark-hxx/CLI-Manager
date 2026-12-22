mod storage;
pub(super) use storage::Storage;

use super::{
    Section,
    palettes::{DARK, LIGHT, mix, ratio},
};
use crate::{model::Language, style::*, workspace::Workspace};
use gpui::{Context, Div, FontWeight, Pixels, Window, WindowAppearance, div, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

// Retain a custom color across theme switches, but never render unreadable body text.
const MIN_APPLY_CONTRAST: f64 = 1.6;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct General {
    pub restore_tabs: bool,
    pub auto_restore_tabs: bool,
    pub auto_language: bool,
    pub follow: bool,
    pub classic: bool,
    pub size: u8,
    pub face: Option<String>,
    pub mono_face: Option<String>,
    pub color: Option<u32>,
    pub(super) dark: usize,
    pub(super) light: usize,
}
impl Default for General {
    fn default() -> Self {
        Self {
            restore_tabs: true,
            auto_restore_tabs: false,
            auto_language: false,
            follow: false,
            classic: false,
            size: 13,
            face: None,
            mono_face: None,
            color: None,
            dark: 5,
            light: 0,
        }
    }
}

pub(super) fn font_name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 256
        && !name.starts_with('@')
        && !name.chars().any(char::is_control)
}

impl General {
    pub fn valid(&self) -> bool {
        self.dark < DARK.len()
            && self.light < LIGHT.len()
            && (11..=18).contains(&self.size)
            && self.face.as_deref().is_none_or(font_name_ok)
            && self.mono_face.as_deref().is_none_or(font_name_ok)
            && self.color.is_none_or(|c| c <= 0xffffff)
    }
    fn base_theme(&self, light: bool) -> Theme {
        if light {
            LIGHT[self.light].theme(true)
        } else {
            DARK[self.dark].theme(false)
        }
    }
    pub fn theme(&self, light: bool) -> Theme {
        let mut p = self.base_theme(light);
        p.classic = self.classic;
        if let Some(c) = self.color.filter(|&c| ratio(c, p.bg) >= MIN_APPLY_CONTRAST) {
            p.text = c;
        }
        p
    }
    fn choose(&mut self, light: bool, i: usize) {
        if light {
            self.light = i;
        } else {
            self.dark = i;
        }
    }
    pub(crate) fn set_palettes(&mut self, light: Option<usize>, dark: Option<usize>) {
        if let Some(index) = light.filter(|&i| i < LIGHT.len()) {
            self.light = index;
        }
        if let Some(index) = dark.filter(|&i| i < DARK.len()) {
            self.dark = index;
        }
    }
    pub(crate) fn set_face(&mut self, face: Option<String>) {
        if let Some(name) = face.filter(|value| font_name_ok(value)) {
            self.face = Some(name);
        }
    }
    #[cfg(test)]
    pub(crate) fn palettes(&self) -> (usize, usize) {
        (self.light, self.dark)
    }
}

fn is_light(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Light | WindowAppearance::VibrantLight
    )
}

fn group(title: &str, p: Theme, content: Div) -> Div {
    col()
        .flex_none()
        .gap(px(8.))
        .child(text(title, 12., p.muted).font_weight(FontWeight::SEMIBOLD))
        .child(p.settings_card().px(px(16.)).py(px(4.)).child(content))
}
fn setting(title: &str, description: &str, p: Theme) -> Div {
    row()
        .min_w_0()
        .py(px(12.))
        .gap_x(px(24.))
        .gap_y(px(10.))
        .flex_wrap()
        .justify_between()
        .flex_none()
        .child(
            col()
                .flex_1()
                .flex_basis(px(240.))
                .min_w_0()
                .gap(px(4.))
                .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
                .when(!description.is_empty(), |el| {
                    el.child(text(description, 12., p.muted).line_height(gpui::rems(18. / 16.)))
                }),
        )
}
fn separator(p: Theme) -> Div {
    div()
        .h(px(1.))
        .w_full()
        .flex_none()
        .bg(rgb(p.settings_divider()))
}
impl Workspace {
    pub(crate) fn configure_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.controls.system_light = is_light(window);
        self.resolve_appearance();
        cx.observe_window_appearance(window, |ui, window, cx| {
            ui.preferences.controls.system_light = is_light(window);
            if ui.prefs.appearance.general.follow {
                ui.resolve_appearance();
                cx.notify();
            }
        })
        .detach();
        let text_system = cx.text_system().clone();
        let fonts = cx.background_spawn(async move {
            let mut names = text_system.all_font_names();
            names.retain(|n| font_name_ok(n));
            names.sort_by_cached_key(|n| n.to_lowercase());
            names
        });
        cx.spawn(async move |this, cx| {
            let names = fonts.await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.controls.set_fonts(names);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn resolve_appearance(&mut self) {
        let a = &self.prefs.appearance.general;
        if a.auto_language {
            self.prefs.lang = crate::platform::system_language();
        }
        if a.follow {
            self.prefs.light = self.preferences.controls.system_light;
        }
    }
    fn theme_choice(&self, p: Theme, cx: &Context<Self>) -> Div {
        let follow = self.prefs.appearance.general.follow;
        row()
            .flex_none()
            .rounded(px(8.))
            .p(px(3.))
            .bg(rgb(if self.prefs.light {
                mix(p.bg, p.text, 7)
            } else {
                mix(p.bg, 0, 30)
            }))
            .border_1()
            .border_color(rgb(p.line))
            .children(
                [
                    self.t("浅色", "Light"),
                    self.t("深色", "Dark"),
                    self.t("跟随系统", "System"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, title)| {
                    let selected = if follow {
                        i == 2
                    } else {
                        i == usize::from(!self.prefs.light)
                    };
                    p.button(("mode", i), title)
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(6.))
                        .text_size(gpui::rems(13. / 16.))
                        .bg(gpui::transparent_black())
                        .border_color(gpui::transparent_black())
                        .text_color(rgb(p.muted))
                        .when(selected, |el| {
                            el.bg(rgb(mix(p.panel, p.primary, 10)))
                                .shadow_sm()
                                .border_color(rgb(mix(p.line, p.primary, 42)))
                                .text_color(rgb(p.accent))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.provider_writable(cx) {
                                return;
                            }
                            ui.prefs.appearance.general.follow = i == 2;
                            if i != 2 {
                                ui.prefs.light = i == 0;
                            }
                            ui.resolve_appearance();
                            ui.save();
                            cx.notify();
                        }))
                }),
            )
    }
    fn palette_grid(&self, light: bool, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let sets = if light { &LIGHT } else { &DARK };
        let general = &self.prefs.appearance.general;
        let title = if light {
            self.t("亮色配色", "Light palettes")
        } else {
            self.t("暗色配色", "Dark palettes")
        };
        let inner = width - 2. * self.preferences.gutter - 34.;
        let cols = usize::from(super::palette_columns(inner, 220.));
        col()
            .flex_none()
            .gap(px(10.))
            .py(px(12.))
            .child(text(title, 12., p.muted))
            .children(sets.chunks(cols).enumerate().map(|(r, chunk)| {
                row()
                    .items_stretch()
                    .gap(px(10.))
                    .children(chunk.iter().enumerate().map(|(c, set)| {
                        let i = r * cols + c;
                        let chosen = i == if light { general.light } else { general.dark }
                            && self.prefs.appearance.accent == 0;
                        col()
                            .id((
                                if light {
                                    "day-palette"
                                } else {
                                    "night-palette"
                                },
                                i,
                            ))
                            .min_w_0()
                            .flex_1()
                            .p(px(10.))
                            .cursor_pointer()
                            .bg(rgb(if chosen { p.hover } else { p.panel }))
                            .border_1()
                            .border_color(rgb(if chosen {
                                mix(p.line, p.primary, 60)
                            } else {
                                p.settings_border()
                            }))
                            .rounded(px(9.))
                            .when(chosen, |card| card.shadow_sm())
                            .hover(move |el| {
                                el.bg(rgb(p.hover)).border_color(rgb(if chosen {
                                    p.primary
                                } else {
                                    p.line
                                }))
                            })
                            .active(move |style| style.bg(rgb(p.pressed)))
                            .child(set.preview(self.lang(), light, chosen, p))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                ui.prefs.appearance.general.choose(light, i);
                                ui.prefs.appearance.accent = 0;
                                ui.save();
                                cx.notify();
                            }))
                    }))
                    .children((chunk.len()..cols).map(|_| div().flex_1().px(px(10.))))
            }))
    }

    pub(crate) fn switch_view(
        &self,
        id: impl Into<gpui::ElementId>,
        on: bool,
        p: Theme,
    ) -> gpui::Stateful<Div> {
        row()
            .id(id)
            .w(px(38.))
            .h(px(20.))
            .px(px(3.))
            .rounded_full()
            .cursor_pointer()
            .bg(rgb(if on {
                p.primary
            } else {
                mix(p.panel, p.text, 18)
            }))
            .when(on, |el| el.justify_end())
            .child(
                row()
                    .size(px(14.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .shadow_sm(),
            )
    }

    pub(super) fn preference_switch(
        &self,
        id: impl Into<gpui::ElementId>,
        on: bool,
        p: Theme,
        change: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.switch_view(id, on, p)
            .on_click(cx.listener(move |ui, _, _, cx| {
                if !ui.provider_writable(cx) {
                    return;
                }
                change(ui, cx);
                ui.save();
                cx.notify();
            }))
    }

    pub(super) fn general_settings(&self, p: Theme, width: Pixels, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let g = &a.general;
        let base = g.base_theme(self.prefs.light);
        let heading = self.settings_heading(
            self.t("通用设置", "General settings"),
            self.t(
                "配置应用主题、配色、界面字体与全局偏好。",
                "Theme, palettes, interface fonts and global preferences.",
            ),
            p,
            cx,
        );
        let fonts = match self.preferences.controls.font_count() {
            Some(0) => self
                .t(
                    "没有读到系统字体，保留当前选择。",
                    "No system fonts found. Keeping the current selection.",
                )
                .to_owned(),
            Some(n) => format!(
                "{} {n} {}",
                self.t("已读取", "Found"),
                self.t(
                    "个系统字体。终端字体在「终端」中单独配置。",
                    "system fonts. Set terminal fonts separately in Terminal."
                )
            ),
            None => self
                .t("正在读取系统字体…", "Reading system fonts…")
                .to_owned(),
        };
        let color = g.color.unwrap_or(base.text);
        let source = if g.color.is_some() {
            self.t("当前自定义", "Custom")
        } else {
            self.t("主题默认", "Theme default")
        };
        let contrast = ratio(color, p.bg);
        let color_note: String = if self.preferences.controls.invalid_color() {
            self.t(
                "请输入 #RRGGBB，或清空后按 Enter 跟随主题。",
                "Enter #RRGGBB, or clear and press Enter to follow the theme.",
            )
            .into()
        } else if g.color.is_some() && contrast < MIN_APPLY_CONTRAST {
            self.t(
                "颜色与背景过于接近，已保留选择，当前使用主题文字颜色。",
                "Too close to the background. Color saved; using theme text for now.",
            )
            .into()
        } else if g.color.is_some() && contrast < 4.5 {
            format!(
                "{} {contrast:.2}:1",
                self.t("文字与背景对比度偏低", "Low text contrast")
            )
        } else {
            self.t(
                "仅更改界面正文，清空后跟随主题。",
                "Body text only. Clear to use the theme.",
            )
            .into()
        };
        let color_hint = format!("{source} #{color:06x} · {color_note}");
        let language_hint = self.t(
            "首次安装默认按系统地区推荐；手动选择后会持久保存。",
            "Defaults to your system language. Manual choices are remembered.",
        );
        let icon_hint = self.t(
            "首页与设置页使用精致功能图标，模型和品牌图标保持不变；关闭后恢复经典图标。",
            "Use color icons on the workspace and settings pages. Brand icons stay unchanged.",
        );
        let size_hint = self.t(
            "影响除内置终端外的应用界面；终端字号仍在「终端」中单独配置。",
            "Applies to app text. Terminal output has its own size.",
        );
        let appearance = col()
            .child(
                setting(self.t("界面语言", "Language"), language_hint, p)
                    .child(self.language_dropdown(p, cx)),
            )
            .child(separator(p))
            .child(setting(self.t("应用主题", "App theme"), "", p).child(self.theme_choice(p, cx)))
            .child(separator(p))
            .child(
                setting(self.t("精致图标", "Refined icons"), icon_hint, p).child(
                    self.preference_switch(
                        "fine-icons",
                        !g.classic,
                        p,
                        |ui, _| {
                            let classic = &mut ui.prefs.appearance.general.classic;
                            *classic = !*classic;
                        },
                        cx,
                    ),
                ),
            )
            .when(g.follow || self.prefs.light, |el| {
                el.child(separator(p))
                    .child(self.palette_grid(true, width.into(), p, cx))
            })
            .when(g.follow || !self.prefs.light, |el| {
                el.child(separator(p))
                    .child(self.palette_grid(false, width.into(), p, cx))
            })
            .child(separator(p))
            .child(
                setting(self.t("应用字体", "App font"), &fonts, p)
                    .child(self.font_dropdown(false, p, cx)),
            )
            .child(separator(p))
            .child(
                setting(self.t("应用字体大小", "App font size"), size_hint, p)
                    .child(self.font_size_control(false, p, cx)),
            )
            .child(separator(p))
            .child(
                setting(self.t("应用字体颜色", "App text color"), &color_hint, p)
                    .child(self.text_color_field(base.text, p, cx)),
            );
        let usage = setting(
            self.t("显示统计按钮", "Show statistics"),
            self.t(
                "在右侧工具栏显示实时统计入口。",
                "Show the statistics button on the right toolbar.",
            ),
            p,
        )
        .child(self.preference_switch(
            "show-stats",
            a.stats_visible(),
            p,
            |ui, cx| {
                if !ui.prefs.appearance.toggle_stats() {
                    ui.show(ui.t("请至少保留一项", "Keep at least one item"), cx);
                }
            },
            cx,
        ));
        let memory_hint = match (self.lang(), a.low_memory) {
            (Language::Chinese, true) => format!(
                "新终端最多保留 {} 行回滚记录。关闭后恢复「终端」中设置的 {} 行，不改变已有会话。",
                a.scrollback(),
                a.terminal.scrollback
            ),
            (Language::Chinese, false) => format!(
                "新终端当前最多保留 {} 行回滚记录。开启后限制为 1,000 行以减少内存占用，不改变已有会话。",
                a.scrollback()
            ),
            (Language::English, true) => format!(
                "New terminals keep up to {} lines. Turn off to restore the Terminal setting ({} lines). Open sessions are unaffected.",
                a.scrollback(),
                a.terminal.scrollback
            ),
            (Language::English, false) => format!(
                "New terminals keep up to {} lines. Turn on to limit scrollback to 1,000 lines and save memory. Open sessions are unaffected.",
                a.scrollback()
            ),
        };
        let perf = setting(self.t("低内存模式", "Low memory mode"), &memory_hint, p).child(
            self.preference_switch(
                "general-memory",
                a.low_memory,
                p,
                |ui, _| {
                    let v = &mut ui.prefs.appearance.low_memory;
                    *v = !*v;
                },
                cx,
            ),
        );
        let restore = setting(
            self.t("恢复上次终端会话", "Restore terminal sessions"),
            self.t(
                "正常退出时保留活动标签，下次启动可重新打开。",
                "Keep open tabs on normal exit so they can be reopened at startup.",
            ),
            p,
        )
        .child(self.preference_switch(
            "restore-tabs",
            g.restore_tabs,
            p,
            |ui, _| {
                let g = &mut ui.prefs.appearance.general;
                g.restore_tabs = !g.restore_tabs;
                g.auto_restore_tabs = false;
            },
            cx,
        ));
        let sessions = col().child(restore).when(g.restore_tabs, |el| {
            let auto = setting(
                self.t("自动恢复", "Restore automatically"),
                self.t(
                    "跳过询问，重新启动标签，包括启动命令、参数和 SSH 连接。",
                    "Skip the prompt and relaunch tabs, including startup commands, arguments and SSH connections.",
                ),
                p,
            ).child(self.preference_switch("restore-tabs-auto", g.auto_restore_tabs, p, |ui, _| {
                let g = &mut ui.prefs.appearance.general;
                g.auto_restore_tabs = !g.auto_restore_tabs;
            }, cx));
            el.child(separator(p)).child(auto)
        });
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(heading)
            .child(
                col()
                    .id("general-scroll")
                    .track_scroll(&self.preferences.general_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(self.settings_gutter())
                    .pt(px(20.))
                    .pb(px(44.))
                    .gap(px(22.))
                    .child(group(self.t("外观", "Appearance"), p, appearance))
                    .child(group(
                        self.t("用量分析", "Usage analysis"),
                        p,
                        col().child(usage),
                    ))
                    .child(group(self.t("性能", "Performance"), p, col().child(perf)))
                    .when(Self::CAN_REOPEN_TABS, |el| {
                        el.child(group(self.t("终端会话", "Terminal sessions"), p, sessions))
                    })
                    .child(group(
                        self.t("数据存储", "Data storage"),
                        p,
                        self.data_storage(p, cx),
                    )),
            )
            .child(scroll_hint(&self.preferences.general_scroll, p))
    }
}

#[cfg(test)]
mod tests {
    use super::General;
    use crate::model::Settings;
    #[test]
    fn code_daylight_is_only_the_default_for_unset_light_palettes() -> anyhow::Result<()> {
        let fresh = Settings::default();
        let missing = Settings::from_bytes(br#"{"version":9,"appearance":{"general":{}}}"#)?;
        for settings in [fresh, missing] {
            let light = settings.appearance.theme(true);
            assert_eq!(light.bg, 0xf5f7fa);
            assert_eq!(light.primary, 0x0969da);
            assert_eq!(settings.appearance.theme(false).bg, 0x171616);
        }
        let saved = Settings::from_bytes(br#"{"version":9,"appearance":{"general":{"light":5}}}"#)?;
        assert_eq!(saved.appearance.theme(true).bg, 0xf7f6f4);
        Ok(())
    }

    #[test]
    fn existing_preferences_keep_explicit_language_and_legacy_accent() -> anyhow::Result<()> {
        let settings = Settings::from_bytes(
            br#"{"version":7,"lang":"English","appearance":{"accent":2,"ui":1}}"#,
        )?;
        let a = &settings.appearance;
        assert!(!a.general.auto_language);
        assert!(a.general.restore_tabs && !a.general.auto_restore_tabs);
        #[cfg(target_os = "macos")]
        assert_eq!(a.ui_font(), "PingFang SC");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(a.ui_font(), "Microsoft YaHei UI");
        assert_eq!(a.theme(false).primary, 0x21745d);
        Ok(())
    }

    #[test]
    fn both_palettes_and_fonts_survive_restart_without_touching_terminal_size() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let file = root.path().join("workspace.json");
        let mut prefs = Settings::load(&file)?;
        let g = &mut prefs.appearance.general;
        assert!(g.auto_language);
        g.follow = true;
        g.choose(false, 7);
        g.choose(true, 3);
        g.size = 17;
        g.classic = true;
        g.face = Some("Example Face".into());
        g.color = Some(0x8192ab);
        prefs.save(&file)?;
        let saved = Settings::load(&file)?;
        let a = saved.appearance;
        assert_eq!(saved.font_size, crate::model::DEFAULT_FONT_SIZE);
        assert_eq!(a.ui_font(), "Example Face");
        assert!(a.general.follow && a.general.classic);
        assert_eq!(a.general.size, 17);
        assert_eq!(a.theme(false).bg, 0x24292f);
        assert_eq!(a.theme(true).bg, 0xf9f9fb);
        assert_eq!(a.theme(false).text, 0x8192ab);
        Ok(())
    }
    #[test]
    fn theme_switch_suspends_but_does_not_discard_unreadable_text_color() {
        let mut g = General::default();
        let dark = g.theme(false);
        g.color = Some(dark.bg);
        assert_eq!(g.theme(false).text, dark.text);
        assert_eq!(g.theme(true).text, dark.bg);
        assert_eq!(g.color, Some(dark.bg));
    }

    #[test]
    fn rejects_unknown_palettes_and_unsafe_font_values() {
        for bad in [
            r#"{"light":12}"#,
            r#"{"dark":27}"#,
            r#"{"size":19}"#,
            r#"{"color":16777216}"#,
            r#"{"face":"bad\nfont"}"#,
        ] {
            let raw = format!(r#"{{"version":7,"appearance":{{"general":{bad}}}}}"#);
            assert!(Settings::from_bytes(raw.as_bytes()).is_err());
        }
    }
}
