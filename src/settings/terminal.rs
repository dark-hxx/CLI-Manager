//! 终端设置与实时预览。主题与运行中的网格共用解析，默认 Shell 和回滚量只影响新进程。
mod fields;
mod palette;
mod preview;
mod shells;
mod splits;

use super::{Appearance, Section};
use crate::{
    editor::tool_icon,
    find::Line,
    model::Tool,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{Div, FontWeight, div, prelude::*, px, rgb};
pub(crate) use palette::TerminalPalette;
use palette::{Group, PRESETS, Preset};
use serde::{Deserialize, Serialize};
pub(crate) use splits::SplitSettings;
use std::sync::Arc;

pub(super) fn preview_presets() -> impl Iterator<Item = (&'static str, TerminalPalette)> {
    PRESETS.iter().map(|preset| (preset.name, preset.palette()))
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TerminalStyle {
    preset: Option<String>,
    follow: bool,
    foreground: Option<u32>,
    background: Option<u32>,
    cursor: Option<u32>,
    pub(crate) confirm_tab_close: bool,
    #[serde(default = "default_true")]
    pub(crate) auto_tab_title: bool,
    pub(crate) tab_hover: bool,
    #[serde(skip_serializing_if = "crate::terminal_view::Backdrop::empty")]
    pub(crate) backdrop: crate::terminal_view::Backdrop,
    pub(crate) scrollback: usize,
    pub(crate) bundled_conpty: bool,
    // 旧版按三个固定位置读写折叠状态，分屏区单独保存以兼容旧工作区。
    pub(super) expanded: [bool; 3],
    splits_expanded: bool,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            preset: None,
            follow: false,
            foreground: None,
            background: None,
            cursor: None,
            confirm_tab_close: false,
            auto_tab_title: true,
            tab_hover: true,
            backdrop: Default::default(),
            scrollback: 6000,
            bundled_conpty: true,
            expanded: [true, false, true],
            splits_expanded: false,
        }
    }
}

impl TerminalStyle {
    pub(super) fn follows_theme(&self) -> bool {
        self.follow
    }

    pub(super) fn follow_theme(&mut self, on: bool) {
        self.follow = on;
    }

    pub(super) fn use_initial_preset(&mut self) {
        self.preset = Some("Windows Terminal Campbell".into());
    }

    pub(crate) fn import_theme(&mut self, mode: Option<&str>, name: Option<&str>) -> bool {
        if matches!(mode, Some("system" | "follow-app")) || name == Some("auto") {
            self.follow = true;
            return true;
        }
        let Some(name) = name else {
            return mode.is_none();
        };
        let normalize = |s: &str| {
            s.to_lowercase()
                .replace('é', "e")
                .replace([' ', '-', '_'], "")
        };
        let id = normalize(name);
        let Some(theme) = PRESETS.iter().find(|theme| normalize(theme.name) == id) else {
            return false;
        };
        self.follow = false;
        self.preset = Some(theme.name.into());
        true
    }

    pub(crate) fn import_sections(&mut self, sections: &serde_json::Value) {
        for (field, key) in self
            .expanded
            .iter_mut()
            .zip(["behavior", "shells", "themes"])
        {
            if let Some(value) = sections[key].as_bool() {
                *field = value;
            }
        }
        if let Some(value) = sections["paneMarker"].as_bool() {
            self.splits_expanded = value;
        }
    }

    pub(crate) fn import_foreground(&mut self, color: Option<u32>) {
        self.foreground = color;
    }

    pub(super) fn valid(&self) -> bool {
        (1000..=50000).contains(&self.scrollback)
            && self.backdrop.valid()
            && self
                .preset
                .as_ref()
                .is_none_or(|name| PRESETS.iter().any(|t| t.name == *name))
            && [self.foreground, self.cursor, self.background]
                .into_iter()
                .flatten()
                .all(|v| v <= 0xffffff)
    }
}

#[test]
fn bundled_conpty_defaults_on_and_respects_saved_choice() {
    let mut style: TerminalStyle = serde_json::from_str("{}").unwrap();
    assert!(style.bundled_conpty);
    style.bundled_conpty = false;
    let saved = serde_json::to_vec(&style).unwrap();
    assert!(
        !serde_json::from_slice::<TerminalStyle>(&saved)
            .unwrap()
            .bundled_conpty
    );
}

#[test]
fn auto_tab_title_defaults_on_and_round_trips() {
    let mut style: TerminalStyle = serde_json::from_str("{}").unwrap();
    assert!(style.auto_tab_title);
    for enabled in [false, true] {
        style.auto_tab_title = enabled;
        style = serde_json::from_slice(&serde_json::to_vec(&style).unwrap()).unwrap();
        assert_eq!(style.auto_tab_title, enabled);
    }
}

#[test]
fn terminal_close_confirmation_is_opt_in_and_round_trips() {
    let mut style: TerminalStyle = serde_json::from_str(r#"{"tab_hover":false}"#).unwrap();
    assert!(!style.confirm_tab_close);
    for enabled in [true, false] {
        style.confirm_tab_close = enabled;
        style = serde_json::from_slice(&serde_json::to_vec(&style).unwrap()).unwrap();
        assert_eq!(style.confirm_tab_close, enabled);
        assert!(!style.tab_hover);
    }
}

#[test]
fn legacy_background_and_terminal_defaults_survive_v7() {
    for (i, expected) in [crate::terminal::BG, 0x0d1117, 0x16141e, 0x002b36]
        .into_iter()
        .enumerate()
    {
        let mut a: Appearance = serde_json::from_value(serde_json::json!({"palette":i})).unwrap();
        assert_eq!(a.background(true), expected);
        assert_eq!(
            a.terminal_palette(false).ansi,
            std::array::from_fn(crate::terminal::indexed)
        );
        assert_eq!(a.scrollback(), 6000);
        a.terminal.scrollback = 50000;
        assert_eq!(a.scrollback(), 50000);
        a.low_memory = true;
        assert_eq!(a.scrollback(), 1000);
        a.terminal.scrollback = 50001;
        assert!(!a.valid());
    }
}

#[test]
fn named_presets_and_overrides_survive_reload_and_follow_appearance() {
    let mut names = std::collections::HashSet::new();
    let mut a = Appearance::default();
    for item in PRESETS {
        assert!(names.insert(item.name));
        a.terminal.preset = Some(item.name.to_string());
        let loaded: Appearance = serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        assert!(loaded.valid());
        assert_eq!(
            loaded.terminal_palette(!item.light).ansi,
            item.palette().ansi
        );
        assert_eq!(loaded.background(!item.light), item.background);
    }
    a.terminal.follow = true;
    assert_ne!(a.background(true), a.background(false));
    a.terminal.foreground = Some(0xabcdef);
    assert_eq!(a.terminal_palette(false).foreground, 0xabcdef);
    a.terminal.foreground = Some(0x1000000);
    assert!(!a.valid());
}

#[derive(Default)]
pub(crate) struct EditState {
    field: Option<fields::Field>,
    filter: Line,
    draft: Line,
    shells: Vec<(Tool, bool)>,
    pub(super) shell_scroll: gpui::ScrollHandle,
    shell_name: Line,
    shell_path: Line,
    shell_error: Option<String>,
    checking: Option<Arc<()>>,
    removing: Option<Tool>,
    scanning: Option<Arc<()>>,
    scrollback_drag: Option<(f32, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TermSection {
    Behavior = 0,
    Shells = 1,
    Themes = 2,
    Splits = 3,
}

impl Workspace {
    pub(crate) fn edit_style(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut TerminalStyle),
    ) {
        if self.provider_writable(cx) {
            edit(&mut self.prefs.appearance.terminal);
            self.save();
            cx.notify();
        }
    }

    fn term_section(
        &self,
        section: TermSection,
        title: &'static str,
        body: impl FnOnce() -> Div,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let style = &self.prefs.appearance.terminal;
        let open = match section {
            TermSection::Splits => style.splits_expanded,
            _ => style.expanded[section as usize],
        };
        p.settings_card()
            .child(
                row()
                    .id(("terminal-section", section as usize))
                    .cursor_pointer()
                    .gap(px(12.))
                    .min_h(px(43.))
                    .px(px(16.))
                    .rounded(px(9.))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .child(
                        text(title, 13., p.text)
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(icon(if open { DOWN } else { CHEVRON }, 15., p.muted))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if section == TermSection::Behavior {
                            ui.catalog.shell_choice = None;
                        }
                        if section == TermSection::Shells {
                            let edit = &mut ui.preferences.terminal_edit;
                            edit.removing = None;
                            edit.checking = None;
                            if !open && edit.shells.is_empty() && edit.scanning.is_none() {
                                ui.scan_shells(cx);
                            }
                        }
                        ui.edit_style(cx, |s| match section {
                            TermSection::Splits => s.splits_expanded = !open,
                            _ => s.expanded[section as usize] = !open,
                        });
                    })),
            )
            .when(open, |el| {
                el.child(
                    body()
                        .flex_none()
                        .border_t_1()
                        .border_color(rgb(p.settings_divider()))
                        .pt(px(4.))
                        .pb(px(8.))
                        .px(px(16.)),
                )
            })
    }

    pub(crate) fn term_row(&self, label: &str, description: &str, p: Theme) -> Div {
        row()
            .gap_x(px(24.))
            .gap_y(px(10.))
            .flex_wrap()
            .justify_between()
            .flex_none()
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(p.settings_divider()))
            .child(
                col()
                    .gap(px(3.))
                    .min_w_0()
                    .flex_1()
                    .flex_basis(px(240.))
                    .child(text(label, 13., p.text).font_weight(FontWeight::MEDIUM))
                    .when(!description.is_empty(), |el| {
                        el.child(text(description, 12., p.muted).line_height(gpui::rems(17. / 16.)))
                    }),
            )
    }

    #[cfg(windows)]
    fn conpty_control(&self, p: Theme, cx: &Context<Self>) -> Div {
        use crate::platform::conpty::{self, Status};

        let enabled = self.prefs.appearance.terminal.bundled_conpty;
        let description = match conpty::status(enabled) {
            Status::Restart => self.t(
                "已更改。退出并重新打开应用后生效。",
                "Restart the app to apply this change.",
            ),
            Status::Fallback => self.t(
                "随附的 ConPTY 未能加载，本次使用默认终端运行时。",
                "Bundled ConPTY could not load. Using the default runtime for this session.",
            ),
            Status::Ready => self.t(
                "使用新版 ConPTY 和 OpenConsole 改善 Codex 回滚和重绘。重启后生效。",
                "Use bundled ConPTY and OpenConsole to improve Codex scrollback and redraws. Restart to apply.",
            ),
        };
        self.term_row(
            self.t("Windows 终端兼容修复", "Windows terminal compatibility"),
            description,
            p,
        )
        .child(self.preference_switch(
            "bundled-conpty",
            enabled,
            p,
            move |ui, _| ui.prefs.appearance.terminal.bundled_conpty = !enabled,
            cx,
        ))
    }

    fn behavior(&self, p: Theme, cx: &Context<Self>) -> Div {
        let hover = self.prefs.appearance.terminal.tab_hover;
        let auto_title = self.prefs.appearance.terminal.auto_tab_title;
        let confirm = self.prefs.appearance.terminal.confirm_tab_close;
        #[cfg(windows)]
        let compatibility = Some(self.conpty_control(p, cx));
        #[cfg(not(windows))]
        let compatibility = None::<Div>;
        col()
            .child(
                self.term_row(
                    self.t("终端字体大小", "Terminal font size"),
                    self.t(
                        "仅影响内置终端，不改变应用界面字体。",
                        "Built-in terminals only; the app font is not affected.",
                    ),
                    p,
                )
                .child(self.font_size_control(true, p, cx)),
            )
            .child(self.scrollback_control(p, cx))
            .children(compatibility)
            .child(
                self.term_row(
                    self.t("终端字体族", "Terminal font family"),
                    self.t(
                        "建议使用等宽字体，以保持列对齐。",
                        "Choose a monospace font for column alignment.",
                    ),
                    p,
                )
                .child(self.font_dropdown(true, p, cx)),
            )
            .children(
                [
                    fields::Field::Foreground,
                    fields::Field::Cursor,
                    fields::Field::Background,
                ]
                .map(|f| self.color_control(f, p, cx)),
            )
            .child(self.backdrop_settings(p, cx))
            .child(
                self.term_row(
                    self.t("默认 Shell", "Default shell"),
                    self.t(
                        "项目指定的 Shell 优先；只应用到新标签。",
                        "Applies to new tabs unless the project specifies a shell.",
                    ),
                    p,
                )
                .child(self.default_shell_picker(p, cx)),
            )
            .child(
                self.term_row(
                    self.t(
                        "关闭终端标签页前确认",
                        "Confirm before closing terminal tabs",
                    ),
                    self.t(
                        "关闭单个或多个标签、停止目录内终端时先确认，避免误关。",
                        "Ask before closing tabs or stopping terminals in a folder.",
                    ),
                    p,
                )
                .child(self.preference_switch(
                    "confirm-tab-close",
                    confirm,
                    p,
                    move |ui, _| ui.prefs.appearance.terminal.confirm_tab_close = !confirm,
                    cx,
                )),
            )
            .child(
                self.term_row(
                    self.t(
                        "自动以对话标题命名标签",
                        "Auto-rename tabs from session title",
                    ),
                    self.t(
                        "自动读取 Claude Code、Codex 与 Antigravity CLI 的对话标题并更新标签；手动重命名后优先保留自定义名称。",
                        "Automatically use conversation titles from Claude Code, Codex and Antigravity CLI. Manual renames take priority.",
                    ),
                    p,
                )
                .child(self.preference_switch(
                    "auto-tab-title-setting",
                    auto_title,
                    p,
                    move |ui, _| {
                        ui.prefs.appearance.terminal.auto_tab_title = !auto_title;
                    },
                    cx,
                )),
            )
            .child(
                self.term_row(
                    self.t("标签悬停信息", "Tab hover details"),
                    self.t(
                        "指向标签时查看项目和会话信息。",
                        "Show project and session details when hovering a tab.",
                    ),
                    p,
                )
                .border_b_0()
                .child(self.preference_switch(
                    "tab-hover-setting",
                    hover,
                    p,
                    move |ui, _| {
                        ui.prefs.appearance.terminal.tab_hover = !hover;
                    },
                    cx,
                )),
            )
    }

    fn preset_label(&self, item: &Preset) -> &'static str {
        let zh = match item.name {
            "Code Midnight" => "Code 深空",
            "Code Daylight" => "Code 晴昼",
            "Nord Frost" => "Nord 极夜",
            "Nord Snow" => "Nord 雪原",
            "Rosé Moon" => "Rosé 松月",
            "Rosé Dawn" => "Rosé 晨曦",
            _ => item.name,
        };
        self.t(zh, item.name)
    }

    fn theme_card(
        &self,
        item: &'static Preset,
        index: usize,
        selected: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = item.palette();
        let colors = [
            item.background,
            item.foreground,
            palette.ansi[1],
            palette.ansi[2],
            palette.ansi[4],
            palette.ansi[6],
        ];
        col()
            .id(("term-preset", index))
            .min_w_0()
            .gap(px(7.))
            .p(px(9.))
            .cursor_pointer()
            .rounded_lg()
            .border_1()
            .bg(rgb(if selected { p.hover } else { p.panel }))
            .border_color(rgb(if selected {
                super::mix(p.line, p.primary, 60)
            } else {
                p.settings_border()
            }))
            .hover(move |s| s.border_color(rgb(p.accent)))
            .child(
                row()
                    .h(px(32.))
                    .rounded_md()
                    .px(px(8.))
                    .gap(px(6.))
                    .bg(rgb(item.background))
                    .font_family(crate::platform::CODE_FONT)
                    .child(text("❯", 13., palette.ansi[2]))
                    .child(text("cli", 13., item.foreground))
                    .child(text("main", 13., palette.ansi[6])),
            )
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        text(self.preset_label(item), 13., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when(selected, |el| {
                        el.child(
                            row()
                                .size(px(16.))
                                .rounded_full()
                                .justify_center()
                                .bg(rgb(p.primary))
                                .child(icon(CHECK, 11., p.on_primary)),
                        )
                    }),
            )
            .child(row().gap(px(4.)).children(colors.map(|color| {
                div()
                    .size(px(14.))
                    .rounded(px(4.))
                    .bg(rgb(color))
                    .border_1()
                    .border_color(rgb(p.line))
            })))
            .tooltip(p.tip(item.name))
            .on_click(cx.listener(move |ui, _, _, cx| ui.select_theme(Some(item.name), cx)))
    }

    fn select_theme(&mut self, preset: Option<&'static str>, cx: &mut Context<Self>) {
        self.edit_style(cx, |style| {
            style.follow = preset.is_none();
            style.preset = preset.map(str::to_owned);
        });
    }

    fn theme_library(&self, width: f32, wide: bool, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let selected = a.terminal_preset();
        let follow = a.terminal.follow;
        let light = selected.light;
        let query = self
            .preferences
            .terminal_edit
            .filter
            .query
            .trim()
            .to_lowercase()
            .replace('é', "e");
        let modes = [
            (Some(true), self.t("浅色", "Light")),
            (Some(false), self.t("深色", "Dark")),
            (None, self.t("跟随应用", "Follow app")),
        ];
        let controls = row()
            .flex_none()
            .gap(px(10.))
            .justify_between()
            .child(p.segmented().children(modes.into_iter().enumerate().map(
                |(i, (mode, label))| {
                    let current = if follow {
                        mode.is_none()
                    } else {
                        mode == Some(light)
                    };
                    p.segment(("term-tone", i), label, current)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !current {
                                let name = mode
                                    .map(|light| if light { "Code Daylight" } else { "One Dark" });
                                ui.select_theme(name, cx);
                            }
                        }))
                },
            )))
            .child(self.theme_search(p, cx));
        let mut body = col().py(px(13.)).gap(px(13.)).child(controls);
        if !wide {
            body = body.child(self.terminal_preview(false, p, cx));
        }
        if follow {
            let name = a.general.choice(self.prefs.light).name(self.lang());
            return body.child(
                super::general::setting(
                    &format!(
                        "{} · {name}",
                        self.t("跟随应用主题", "Following the app theme")
                    ),
                    self.t(
                        "终端使用当前主题自带的配色，切换主题时一起改变。",
                        "The terminal uses the colors that come with the current theme.",
                    ),
                    p,
                )
                .child(
                    p.button(
                        "terminal-theme-store",
                        self.t("打开主题商店", "Open theme store"),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.leave_settings_for(Some(Section::Themes), cx);
                    })),
                ),
            );
        }
        let groups = [
            (Group::Cool, self.t("冷色 · 蓝紫", "Cool · Blue & violet")),
            (Group::Warm, self.t("暖色 · 复古", "Warm · Vintage")),
            (Group::Nature, self.t("自然绿", "Nature green")),
            (Group::Soft, self.t("粉紫 · 柔和", "Soft · Pink & violet")),
            (
                Group::Contrast,
                self.t("经典高对比", "Classic high contrast"),
            ),
            (Group::Office, self.t("浅色办公", "Light office")),
        ];
        let mut count = 0;
        let columns = super::palette_columns(width, 215.);
        for (group, label) in groups {
            let rows = PRESETS
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.group == group
                        && item.light == light
                        && (query.is_empty()
                            || [item.name, self.preset_label(item)]
                                .iter()
                                .any(|s| s.to_lowercase().replace('é', "e").contains(&query)))
                })
                .collect::<Vec<_>>();
            count += rows.len();
            if rows.is_empty() {
                continue;
            }
            let grid =
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap(px(9.))
                    .flex_none()
                    .children(rows.into_iter().map(|(i, item)| {
                        self.theme_card(item, i, item.name == selected.name, p, cx)
                    }));
            body = body.child(
                col()
                    .flex_none()
                    .gap(px(7.))
                    .child(text(label, 12., p.sub).font_weight(FontWeight::SEMIBOLD))
                    .child(grid),
            );
        }
        if count == 0 {
            body = body.child(text(
                self.t(
                    "当前分组无匹配主题，请切换明暗或清空搜索。",
                    "No matches. Try the other tone or clear the search.",
                ),
                13.,
                p.muted,
            ));
        }
        body
    }

    pub(super) fn terminal_settings(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let inner = width - 2. * self.preferences.gutter;
        let wide = inner >= 1080.;
        let available = inner - 34. - if wide { 496. } else { 0. };
        let heading = self.settings_heading(
            self.t("终端设置", "Terminal settings"),
            self.t(
                "配置终端行为、分屏、Shell 类型与配色，预览字体和 ANSI 色彩。",
                "Configure terminal behavior, splits, shells and themes. Preview fonts and ANSI colors.",
            ),
            p,
            cx,
        );
        let controls = col()
            .id("term-settings-body")
            .track_scroll(&self.preferences.terminal_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .gap(px(14.))
            .pt(px(20.))
            .pb(px(44.))
            .pl(self.settings_gutter())
            .pr(if wide {
                px(12.)
            } else {
                self.settings_gutter()
            })
            .child(self.term_section(
                TermSection::Behavior,
                self.t("终端行为", "Terminal behavior"),
                || self.behavior(p, cx),
                p,
                cx,
            ))
            .child(self.term_section(
                TermSection::Splits,
                self.t("分屏与状态标记", "Split panes and status markers"),
                || self.split_settings(p, cx),
                p,
                cx,
            ))
            .child(self.term_section(
                TermSection::Shells,
                self.t("Shell / 终端类型", "Shell / Terminal types"),
                || self.shell_choices(p, cx),
                p,
                cx,
            ))
            .child(self.term_section(
                TermSection::Themes,
                self.t("终端主题库", "Terminal theme library"),
                || self.theme_library(available, wide, p, cx),
                p,
                cx,
            ));
        col().flex_1().min_h_0().min_w_0().child(heading).child(
            row()
                .relative()
                .when(wide, |layout| layout.pr(self.settings_gutter()).gap(px(4.)))
                .items_stretch()
                .flex_1()
                .min_h_0()
                .child(controls)
                .child(scroll_hint(&self.preferences.terminal_scroll, p))
                .when(wide, |el| {
                    el.child(
                        col()
                            .w(px(480.))
                            .flex_none()
                            .py(px(18.))
                            .gap(px(10.))
                            .child(
                                text(self.t("终端预览", "Terminal preview"), 13., p.sub)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(self.terminal_preview(true, p, cx)),
                    )
                }),
        )
    }
}
