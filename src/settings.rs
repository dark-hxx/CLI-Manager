mod about;
mod app_memory;
mod appearance;
mod controls;
mod conversation;
mod conversation_preview;
mod general;
pub(crate) use general::{
    DEFAULT_COMPONENT_DOWNLOAD_TIMEOUT, MAX_COMPONENT_DOWNLOAD_TIMEOUT,
    MIN_COMPONENT_DOWNLOAD_TIMEOUT,
};
mod info_settings;
mod integration;
mod legacy;
mod local_plugins;
pub(crate) mod native;
mod palettes;
mod quota_bar;
mod remote_stats;
mod remote_usage;
mod sidebar;
use sidebar::CompositionFocus;
pub(crate) use sidebar::SideView;
mod status_bar;
pub(crate) use status_bar::compact_tokens;
pub(crate) mod statusline;
pub(crate) use palettes::{mix, ratio as contrast_ratio};
mod shortcuts;
pub(crate) mod terminal;
mod themes;
use crate::{
    editor::tool_icon,
    model::Tool,
    style::*,
    workspace::{Page, Workspace},
};
pub use appearance::{Appearance, Preferences};
pub(crate) use conversation::{
    ChatWidth, Conversation, FooterItem, MAX_CUSTOM_WIDTH, MIN_CUSTOM_WIDTH, ProcessDensity,
};
use gpui::{Div, FontWeight, Keystroke, div, prelude::*, px, rgb};
pub(crate) use integration::notification_tab;
pub(crate) use integration::{Event, HookEditor, HookModule, HookStatus};

const NAVIGATION_WIDTH: f32 = 232.;

fn page_gutter(viewport: f32) -> f32 {
    (viewport * 0.03).clamp(24., 40.)
}

fn palette_columns(width: f32, minimum: f32) -> u16 {
    ((width + 10.) / (minimum + 10.)).floor().clamp(1., 6.) as u16
}

impl Theme {
    pub(crate) fn settings_surface(mut self) -> Self {
        let light = self.light_surface();
        if light {
            self.nav = mix(self.nav, self.rail, 55);
            self.bg = mix(self.bg, self.panel, 90);
            self.rail = mix(self.bg, self.text, 4);
        } else {
            self.nav = mix(self.bg, self.text, 2);
            self.panel = mix(self.bg, self.text, 5);
            self.rail = mix(self.bg, self.text, 3);
        }
        self.line = mix(self.panel, self.text, if light { 13 } else { 14 });
        self.hover = mix(self.panel, self.text, if light { 4 } else { 6 });
        self.raised = mix(self.panel, self.text, 5);
        self.pressed = mix(self.panel, self.text, 11);
        self
    }

    fn settings_border(self) -> u32 {
        mix(
            self.panel,
            self.text,
            if self.light_surface() { 9 } else { 10 },
        )
    }

    fn settings_divider(self) -> u32 {
        mix(
            self.panel,
            self.text,
            if self.light_surface() { 6 } else { 7 },
        )
    }

    pub(super) fn settings_card_shadow(self) -> Vec<gpui::BoxShadow> {
        let (blur, alpha) = if self.light_surface() {
            (2., 0x0a)
        } else {
            (3., 0x38)
        };
        vec![gpui::BoxShadow {
            color: gpui::rgba(alpha).into(),
            offset: gpui::point(px(0.), px(1.)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    fn settings_card(self) -> Div {
        col()
            .flex_none()
            .min_w_0()
            .rounded(px(10.))
            .bg(rgb(self.panel))
            .border_1()
            .border_color(rgb(self.settings_border()))
            .shadow(self.settings_card_shadow())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Themes,
    Terminal,
    Conversation,
    Shortcuts,
    Templates,
    Providers,
    Pricing,
    Proxy,
    Backup,
    Sessions,
    Hooks,
    Statusline,
    Workspace,
    InfoBar,
    Plugins,
    Developer,
    About,
}

impl Workspace {
    pub(crate) fn prepare_settings(&mut self, width: f32, cx: &mut Context<Self>) {
        let active = (self.page == Page::Settings).then_some(self.section);
        if active == Some(Section::Providers) {
            self.prepare_common(width - NAVIGATION_WIDTH);
        }
        self.preferences.gutter = page_gutter(width);
        if active != self.preferences.active_section {
            if self.preferences.active_section == Some(Section::Plugins) {
                self.plugins.leave(cx);
                self.market.open_installed();
            }
            self.preferences.active_section = active;
            if let Some(section) = active {
                let groups = [
                    Section::General,
                    Section::Providers,
                    Section::Proxy,
                    Section::Hooks,
                    Section::Developer,
                ];
                let index = section as usize
                    + groups
                        .iter()
                        .filter(|&&first| first as usize <= section as usize)
                        .count();
                self.preferences.navigation.scroll_to_item(index);
            }
        }
    }

    pub(crate) fn settings_gutter(&self) -> gpui::Pixels {
        px(self.preferences.gutter)
    }

    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, cx);
    }

    pub(crate) fn leave_settings_for(&mut self, section: Option<Section>, cx: &mut Context<Self>) {
        if !self.can_leave_provider_editor(cx) {
            return;
        }
        match section {
            None => self.navigate(Page::Desk, cx),
            Some(section) => {
                self.reset_input();
                self.section = section;
                self.refresh_settings_section(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn refresh_settings_section(&mut self, cx: &mut Context<Self>) {
        match self.section {
            Section::Providers => self.scan_global(cx),
            Section::Sessions => {
                self.prefs.session_sources.adopt_defaults();
                self.reset_naming_panel();
                if crate::session_history::ARCHIVE_AVAILABLE {
                    self.refresh_history_backups(cx);
                }
            }
            Section::General => self.refresh_data_storage(cx),
            Section::Plugins => self.plugin_action(crate::plugins::Action::Refresh, cx),
            Section::Proxy => {
                *self.proxy_panel = crate::connections::ProxyPanel::new(&self.prefs.connections)
            }
            Section::Hooks => self.refresh_hook_status(cx),
            Section::Terminal if self.prefs.appearance.terminal.expanded[1] => self.scan_shells(cx),
            _ => {}
        }
    }

    fn section_name(&self, section: Section) -> &'static str {
        match section {
            Section::General => self.t("通用", "General"),
            Section::Themes => self.t("主题商店", "Themes"),
            Section::Terminal => self.t("终端", "Terminal"),
            Section::Conversation => self.t("对话模式", "Conversation"),
            Section::Shortcuts => self.t("快捷键", "Keyboard shortcuts"),
            Section::Templates => self.t("命令模板", "Command templates"),
            Section::Providers => self.t("供应商", "Providers"),
            Section::Pricing => self.t("模型价格", "Model pricing"),
            Section::Proxy => self.t("代理配置", "Proxy"),
            Section::Backup => self.t("同步与备份", "Sync & backup"),
            Section::Sessions => self.t("历史会话", "Session history"),
            Section::Hooks => "Hook",
            Section::Statusline => self.t("状态栏", "CLI status line"),
            Section::Workspace => self.t("侧边栏", "Sidebar"),
            Section::InfoBar => self.t("终端信息栏", "Terminal info bar"),
            Section::Plugins => self.t("插件", "Plugins"),
            Section::Developer => self.t("开发者", "Developer"),
            Section::About => self.t("关于", "About"),
        }
    }

    pub fn settings_sidebar(&self, p: Theme, cx: &Context<Self>) -> Div {
        let group = |label| {
            text(label, 11., p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(12.))
                .mb(px(4.))
                .pl(px(10.))
                .flex_none()
        };
        let item = |section, glyph| {
            let active = self.section == section;
            row()
                .id(("settings-nav", section as usize))
                .relative()
                .min_h(px(32.))
                .py(px(6.))
                .px(px(10.))
                .gap(px(9.))
                .rounded(px(7.))
                .cursor_pointer()
                .flex_none()
                .text_size(px(13.))
                .text_color(rgb(if active { p.text } else { p.sub }))
                .when(active, |el| {
                    el.bg(rgb(mix(
                        p.nav,
                        p.text,
                        if p.light_surface() { 7 } else { 9 },
                    )))
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(7.))
                            .bottom(px(7.))
                            .w(px(2.5))
                            .rounded_full()
                            .bg(rgb(p.primary)),
                    )
                })
                .when(!active, |el| {
                    el.hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
                })
                .child(if active && p.classic {
                    p.status(glyph, 18., p.accent)
                } else {
                    p.symbol(glyph, 18.)
                })
                .child(
                    text(
                        match section {
                            Section::Templates if self.prefs.appearance.general.size >= 16 => {
                                self.t("命令模板", "Templates")
                            }
                            Section::Shortcuts if self.prefs.appearance.general.size >= 16 => {
                                self.t("快捷键", "Shortcuts")
                            }
                            _ => self.section_name(section),
                        },
                        13.,
                        if active { p.text } else { p.sub },
                    )
                    .min_w_0()
                    .truncate(),
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.leave_settings_for(Some(section), cx);
                }))
        };
        col()
            .relative()
            .w(px(NAVIGATION_WIDTH))
            .h_full()
            .flex_none()
            .bg(rgb(p.nav))
            .border_r_1()
            .border_color(rgb(p.settings_border()))
            .pt(px(18.))
            .pb(px(12.))
            .gap(px(10.))
            .child(
                text(self.t("设置", "Settings"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_none()
                    .pl(px(20.)),
            )
            .child(
                col()
                    .id("settings-navigation")
                    .track_scroll(&self.preferences.navigation)
                    .px(px(12.))
                    .py(px(2.))
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .gap(px(2.))
                    .child(group(self.t("基础偏好", "Preferences")).mt(px(2.)))
                    .child(item(Section::General, symbols::GENERAL))
                    .child(item(Section::Themes, symbols::PALETTE))
                    .child(item(Section::Terminal, symbols::TERMINAL))
                    .child(item(Section::Conversation, symbols::BOT))
                    .child(item(Section::Shortcuts, symbols::KEYS))
                    .child(item(Section::Templates, symbols::TEMPLATE))
                    .child(group(self.t("AI 与模型", "AI & models")))
                    .child(item(
                        Section::Providers,
                        symbols::PROVIDERS.classic("Sparkles"),
                    ))
                    .child(item(Section::Pricing, symbols::COINS))
                    .child(group(self.t("连接与数据", "Connections & data")))
                    .child(item(Section::Proxy, symbols::GLOBE))
                    .child(item(Section::Backup, symbols::SYNC))
                    .child(item(Section::Sessions, symbols::HISTORY.classic("History")))
                    .child(group(self.t("工作区与集成", "Workspace")))
                    .child(item(Section::Hooks, symbols::HOOKS))
                    .child(item(Section::Statusline, symbols::STATUS))
                    .child(item(Section::Workspace, symbols::LEFT))
                    .child(item(Section::InfoBar, symbols::TERM_INFO))
                    .child(item(Section::Plugins, symbols::LAYERS))
                    .children(
                        self.plugins
                            .commands_at("sidebar", self.lang())
                            .into_iter()
                            .take(4)
                            .enumerate()
                            .map(|(i, s)| {
                                let glyph = s.glyph;
                                let title = s.title.clone();
                                let tip = format!("{} · {}", s.title, s.name);
                                row()
                                    .id(("settings-plugin-nav", i))
                                    .relative()
                                    .min_h(px(32.))
                                    .py(px(6.))
                                    .px(px(10.))
                                    .gap(px(9.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .flex_none()
                                    .text_size(px(13.))
                                    .text_color(rgb(p.sub))
                                    .hover(move |st| st.bg(rgb(p.hover)).text_color(rgb(p.text)))
                                    .tooltip(p.tip(tip))
                                    .child(p.home(glyph, 17., p.sub))
                                    .child(text(title, 13., p.sub).min_w_0().truncate())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.invoke_plugin(s.clone(), cx);
                                    }))
                            }),
                    )
                    .child(group(self.t("系统", "System")))
                    .child(item(Section::Developer, symbols::DEVELOPER))
                    .child(item(Section::About, symbols::ABOUT)),
            )
            .child(scroll_hint(&self.preferences.navigation, p))
    }

    pub(crate) fn settings_heading(
        &self,
        title: &'static str,
        description: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        col()
            .flex_none()
            .px(self.settings_gutter())
            .pt(px(18.))
            .pb(px(14.))
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(p.settings_divider()))
            .child(
                row()
                    .items_start()
                    .gap(px(20.))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(4.))
                            .child(
                                text(title, 20., p.text)
                                    .line_height(gpui::rems(26. / 16.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(description, 12., p.sub).line_height(gpui::rems(18. / 16.)),
                            ),
                    )
                    .child(
                        p.icon_button("settings-close", CROSS)
                            .size(px(30.))
                            .rounded(px(7.))
                            .tooltip(p.tip(self.t("返回工作台  Esc", "Back to workspace  Esc")))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.leave_settings_for(None, cx);
                            })),
                    ),
            )
    }

    fn choose_default_shell(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.catalog.shell_choice = None;
        if self.prefs.shell != tool && self.prefs.shell_enabled(tool) && self.provider_writable(cx)
        {
            self.prefs.shell = tool;
            self.save();
        }
        cx.notify();
    }

    pub(crate) fn default_shell_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.prefs.appearance.terminal.expanded[0] {
            return false;
        }
        let shells: Vec<_> = self.prefs.enabled_shells().collect();
        let name = key.key.as_str();
        if let Some(choice) = self.catalog.shell_choice {
            let index = shells
                .iter()
                .position(|&tool| tool == choice)
                .unwrap_or_default();
            match name {
                "up" => {
                    self.catalog.shell_choice =
                        Some(shells[(index + shells.len() - 1) % shells.len()])
                }
                "down" => self.catalog.shell_choice = Some(shells[(index + 1) % shells.len()]),
                "home" => self.catalog.shell_choice = shells.first().copied(),
                "end" => self.catalog.shell_choice = shells.last().copied(),
                "enter" | "space" => self.choose_default_shell(choice, cx),
                "escape" | "tab" => self.catalog.shell_choice = None,
                _ => return true,
            }
        } else if (name == "down" && key.modifiers.alt)
            || (name == "enter" && !key.modifiers.control && !key.modifiers.alt)
        {
            self.catalog.shell_choice = Some(self.prefs.shell);
        } else {
            return false;
        }
        self.scroll_shell_choice();
        cx.notify();
        true
    }

    fn scroll_shell_choice(&self) {
        if let Some(choice) = self.catalog.shell_choice
            && let Some(index) = self.prefs.enabled_shells().position(|s| s == choice)
        {
            self.preferences
                .terminal_edit
                .shell_scroll
                .scroll_to_item(index);
        }
    }

    fn default_shell_picker(&self, p: Theme, cx: &Context<Self>) -> Div {
        let current = self.prefs.shell;
        let open = self.catalog.shell_choice;
        let trigger = row()
            .id("default-shell")
            .h(px(32.))
            .px(px(12.))
            .gap(px(9.))
            .cursor_pointer()
            .rounded(px(7.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(if open.is_some() { p.accent } else { p.line }))
            .hover(move |s| s.border_color(rgb(p.muted)))
            .child(tool_icon(current, p))
            .child(
                text(self.prefs.tool_label(current).to_owned(), 13., p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(icon(DOWN, 15., p.muted))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ui, _: &gpui::MouseDownEvent, _, cx| {
                    ui.catalog.shell_choice = open.is_none().then_some(current);
                    ui.scroll_shell_choice();
                    cx.notify();
                }),
            );
        col()
            .relative()
            .w(px(240.))
            .flex_none()
            .child(trigger)
            .when_some(open, |el, choice| {
                let menu = p
                    .floating_menu("default-shell-options")
                    .w(px(240.))
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        ui.catalog.shell_choice = None;
                        cx.notify();
                    }))
                    .track_scroll(&self.preferences.terminal_edit.shell_scroll)
                    .max_h(px(230.))
                    .overflow_y_scroll()
                    .children(
                        self.prefs
                            .enabled_shells()
                            .enumerate()
                            .map(|(index, shell)| {
                                row()
                                    .id(("default-shell-option", index))
                                    .flex_none()
                                    .h(px(32.))
                                    .gap(px(9.))
                                    .px(px(8.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(shell == choice, |el| el.bg(rgb(p.hover)))
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .child(tool_icon(shell, p))
                                    .child(
                                        text(self.prefs.tool_label(shell).to_owned(), 13., p.text)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                    )
                                    .when(shell == current, |el| {
                                        el.child(icon(CHECK, 15., p.accent))
                                    })
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.choose_default_shell(shell, cx)
                                    }))
                            }),
                    );
                el.child(controls::floating(menu))
            })
    }

    pub fn settings(
        &self,
        p: Theme,
        width: gpui::Pixels,
        height: gpui::Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let body = col()
            .id(("settings-body", self.section as usize))
            .overflow_y_scroll()
            .px(self.settings_gutter())
            .pt(px(20.))
            .pb(px(44.))
            .min_w_0()
            .min_h_0()
            .flex_1();
        let area = width - px(NAVIGATION_WIDTH);
        let (description, body) = match self.section {
            Section::General => return self.general_settings(p, cx),
            Section::Themes => return self.theme_store(p, area.into(), cx),
            Section::Plugins => return self.plugin_settings(p, area.into(), cx),
            Section::Terminal => return self.terminal_settings(p, area.into(), cx),
            Section::Conversation => return self.conversation_page(p, area.into(), cx),
            Section::Shortcuts => return self.shortcuts_page(p, cx),
            Section::Workspace => (
                self.t(
                    "配置侧边栏行为、终端侧边面板皮肤与实时统计卡片。",
                    "Customize sidebar layout, cards and tools.",
                ),
                body.track_scroll(&self.preferences.sidebar_scroll)
                    .on_drag_move(cx.listener(Self::sidebar_drag_scroll))
                    .child(self.sidebar_settings(
                        (f32::from(area) - 2. * self.preferences.gutter).max(0.),
                        p,
                        cx,
                    )),
            ),
            Section::About => return self.about_settings(p, area, cx),
            Section::Pricing => return self.pricing_page(p, area.into(), cx),
            Section::Proxy => {
                return self.proxy_page(p, f32::from(area - self.settings_gutter() * 2.), cx);
            }
            Section::Sessions => return self.sessions_page(p, height, cx),
            Section::Backup => return self.backup_page(p, cx),
            Section::Hooks | Section::InfoBar | Section::Statusline | Section::Developer => {
                self.integration_body(body, area.into(), p, cx)
            }
            Section::Providers => return self.provider_catalog(p, area.into(), height.into(), cx),
            Section::Templates => return self.templates_page(p, area, cx),
        };
        col()
            .flex_1()
            .min_h_0()
            .child(self.settings_heading(self.section_name(self.section), description, p, cx))
            .when(self.section == Section::Statusline, |el| {
                el.child(
                    row()
                        .h(px(52.))
                        .flex_none()
                        .px(self.settings_gutter())
                        .border_b_1()
                        .border_color(rgb(p.line))
                        .child(self.status_search_box(p, cx).max_w(px(340.))),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_grid_accounts_for_navigation_card_insets_and_gaps() {
        assert_eq!(page_gutter(720.), 24.);
        assert_eq!(page_gutter(1600.), 40.);
        let content = |width| width - NAVIGATION_WIDTH - 2. * page_gutter(width) - 34.;
        assert_eq!(palette_columns(content(820.), 220.), 2);
        assert_eq!(palette_columns(content(1200.), 220.), 3);
        assert_eq!(palette_columns(439., 215.), 1);
        assert_eq!(palette_columns(440., 215.), 2);
        assert_eq!(palette_columns(content(3840.), 215.), 6);
    }
}
