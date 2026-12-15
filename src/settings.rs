mod appearance;
mod controls;
mod general;
mod integration;
mod palettes;
mod status_bar;
pub(crate) use palettes::ratio as contrast_ratio;
mod shortcuts;
pub(crate) mod terminal;
use crate::{
    editor::tool_icon,
    model::Tool,
    style::*,
    workspace::{Confirm, Page, Workspace},
};
pub use appearance::{Appearance, Preferences};
use gpui::{Div, FontWeight, Keystroke, div, prelude::*, px, rgb, rgba};
pub(crate) use integration::Event;

const PACKAGE: &str = "M12 2 3 7v10l9 5 9-5V7z M3 7l9 5 9-5 M12 12v10";
const PIECE: &str = "M3 4h6a3 3 0 1 1 6 0h5v6a3 3 0 1 1 0 6v5h-6a3 3 0 1 0-6 0H3v-6a3 3 0 1 0 0-6z";
const INFO: &str = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 8h.1 M11 11h1v5h1";

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Terminal,
    Shortcuts,
    Templates,
    Providers,
    Extensions,
    Pricing,
    Ssh,
    Proxy,
    Backup,
    Sessions,
    Hooks,
    Statusline,
    Workspace,
    InfoBar,
    Developer,
    About,
}

impl Workspace {
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Sessions {
            self.open_sessions(None, cx);
        } else {
            self.navigate(Page::Settings, cx);
        }
    }

    pub(crate) fn refresh_settings_section(&mut self, cx: &mut Context<Self>) {
        match self.section {
            Section::General => self.refresh_data_storage(cx),
            Section::Extensions => self.resolve_extension_homes(),
            Section::Terminal if self.prefs.appearance.terminal.expanded[1] => self.scan_shells(cx),
            _ => {}
        }
    }

    fn section_name(&self, section: Section) -> &'static str {
        match section {
            Section::General => self.t("通用", "General"),
            Section::Terminal => self.t("终端", "Terminal"),
            Section::Shortcuts => self.t("快捷键", "Keyboard shortcuts"),
            Section::Templates => self.t("命令模板", "Command templates"),
            Section::Providers => self.t("供应商", "Providers"),
            Section::Extensions => self.t("MCP 与 Skills", "MCP & Skills"),
            Section::Pricing => self.t("模型价格", "Model pricing"),
            Section::Ssh => self.t("SSH 主机", "SSH hosts"),
            Section::Proxy => self.t("代理配置", "Proxy"),
            Section::Backup => self.t("同步与备份", "Sync & backup"),
            Section::Sessions => self.t("历史会话", "Session history"),
            Section::Hooks => "Hook",
            Section::Statusline => self.t("状态栏", "CLI status line"),
            Section::Workspace => self.t("侧边栏", "Sidebar"),
            Section::InfoBar => self.t("终端信息栏", "Terminal info bar"),
            Section::Developer => self.t("开发者", "Developer"),
            Section::About => self.t("关于", "About"),
        }
    }

    pub fn settings_sidebar(&self, p: Theme, cx: &Context<Self>) -> Div {
        let group = |label| {
            text(label, 11., p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(7.))
                .mb(px(2.))
                .pl(px(10.))
                .flex_none()
        };
        let item = |section, glyph, tint: u32| {
            let active = self.section == section;
            row()
                .id(("settings-nav", section as usize))
                .relative()
                .h(px(32.))
                .px(px(10.))
                .gap(px(9.))
                .rounded(px(7.))
                .cursor_pointer()
                .flex_none()
                .text_size(px(13.))
                .text_color(rgb(if active { p.text } else { p.sub }))
                .when(active, |el| {
                    el.bg(rgb(p.hover)).font_weight(FontWeight::MEDIUM).child(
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
                .when(self.prefs.appearance.general.classic, |el| {
                    el.child(icon(glyph, 16., p.sub))
                })
                .when(!self.prefs.appearance.general.classic, |el| {
                    el.child(
                        row()
                            .size(px(17.))
                            .flex_none()
                            .justify_center()
                            .rounded(px(5.))
                            .bg(rgba((tint << 8) | if active { 0x38 } else { 0x1e }))
                            .border_1()
                            .border_color(rgba((tint << 8) | 0x3c))
                            .child(icon(
                                if section == Section::Terminal {
                                    "M3 5h18v14H3z M7 9l3 3-3 3 M13 15h4"
                                } else {
                                    glyph
                                },
                                14.,
                                tint,
                            )),
                    )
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
        let light = self.prefs.light;
        let purple = if light { 0x7851b4 } else { 0xc4a5eb };
        let gold = if light { 0x955916 } else { 0xefbb7b };
        let slate = if light { 0x536379 } else { 0xa4b0c3 };
        col()
            .w(px(212.))
            .h_full()
            .flex_none()
            .bg(rgb(p.nav))
            .border_r_1()
            .border_color(rgb(p.line))
            .px(px(10.))
            .pt(px(18.))
            .pb(px(12.))
            .gap(px(10.))
            .child(
                text(self.t("设置", "Settings"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_none()
                    .pl(px(10.)),
            )
            .child(
                col()
                    .id("settings-navigation")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .gap(px(2.))
                    .child(group(self.t("基础偏好", "Preferences")).mt(px(2.)))
                    .child(item(Section::General, GEAR, slate))
                    .child(item(Section::Terminal, TERMINAL, slate))
                    .child(item(
                        Section::Shortcuts,
                        COMMAND,
                        if light { 0x5b51b0 } else { 0xafa7ed },
                    ))
                    .child(item(Section::Templates, FILE, gold))
                    .child(group(self.t("AI 与扩展", "AI & extensions")))
                    .child(item(Section::Providers, PACKAGE, purple))
                    .child(item(Section::Extensions, PIECE, gold))
                    .child(item(
                        Section::Pricing,
                        "M12 3v18 M17 7h-7a3 3 0 0 0 0 6h4a3 3 0 0 1 0 6H6",
                        p.green,
                    ))
                    .child(group(self.t("连接与数据", "Connections & data")))
                    .child(item(Section::Ssh, TERMINAL, p.blue))
                    .child(item(Section::Proxy, TRANSFER, purple))
                    .child(item(Section::Backup, REFRESH, p.green))
                    .child(item(Section::Sessions, HISTORY, gold))
                    .child(group(self.t("工作区与集成", "Workspace")))
                    .child(item(Section::Hooks, BRANCH, purple))
                    .child(item(
                        Section::Statusline,
                        "M3 5h18v14H3z M3 14h18 M7 9h4",
                        p.green,
                    ))
                    .child(item(Section::Workspace, PANEL, slate))
                    .child(item(Section::InfoBar, SLIDERS, p.blue))
                    .child(group(self.t("系统", "System")))
                    .child(item(Section::Developer, CODE, gold))
                    .child(item(Section::About, INFO, p.blue)),
            )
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
            .px(px(36.))
            .pt(px(18.))
            .pb(px(14.))
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(p.line))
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
            .bg(rgb(p.bg))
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
                let menu = col()
                    .id("default-shell-options")
                    .w(px(240.))
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        ui.catalog.shell_choice = None;
                        cx.notify();
                    }))
                    .occlude()
                    .bg(rgb(p.panel))
                    .rounded_lg()
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .p(px(4.))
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
            .px(px(36.))
            .py(px(20.))
            .min_h_0()
            .flex_1();
        let setting = |title: &str| {
            row()
                .h(px(58.))
                .flex_none()
                .rounded_lg()
                .px(px(16.))
                .mb(px(8.))
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .gap(px(7.))
                .child(text(title, 14., p.text).flex_1().min_w_0().truncate())
        };
        let area = width - px(212.);
        let (description, body) = match self.section {
            Section::General => return self.general_settings(p, area, cx),
            Section::Terminal => return self.terminal_settings(p, width.into(), cx),
            Section::Shortcuts => return self.shortcuts_page(p, cx),
            Section::Workspace => (
                self.t(
                    "调整项目树与右侧工具面板。隐藏入口后仍可使用快捷键。",
                    "Customize the tree and panels. Hidden tools remain accessible by shortcut.",
                ),
                body.child(
                    setting(self.t("侧栏宽度 · 左 / 右", "Panel widths · left / right"))
                        .child(p.badge(format!(
                            "{} / {} px",
                            self.prefs.left_width, self.prefs.right_width
                        )))
                        .child(p.button("reset-widths", self.t("还原", "Reset")).on_click(
                            cx.listener(|ui, _, _, cx| {
                                let defaults = crate::model::Settings::default();
                                ui.prefs.left_width = defaults.left_width;
                                ui.prefs.right_width = defaults.right_width;
                                ui.save();
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    setting(self.t("启动记录", "Launch history"))
                        .child(p.badge(format!("{} / 50", self.prefs.history.len())))
                        .child(
                            p.button("history", self.t("查看", "View")).on_click(
                                cx.listener(|ui, _, _, cx| ui.navigate(Page::History, cx)),
                            ),
                        )
                        .when(!self.prefs.history.is_empty(), |el| {
                            el.child(
                                p.button("clear", self.t("清空", "Clear")).on_click(
                                    cx.listener(|ui, _, _, cx| ui.ask(Confirm::Clear, cx)),
                                ),
                            )
                        }),
                )
                .child(self.sidebar_settings(p, cx))
                .child(
                    text(
                        self.t(
                            "拖动分隔线调节宽度。窄窗会暂时收起项目栏。",
                            "Drag to resize. Narrow windows hide the project list.",
                        ),
                        13.,
                        p.muted,
                    )
                    .mt(px(14.)),
                ),
            ),
            Section::About => (
                self.t(
                    "查看版本与应用信息。",
                    "Version and application information.",
                ),
                body.gap(px(14.))
                    .pt(px(16.))
                    .child(
                        row().gap(px(12.)).child(logo(38., p.accent)).child(
                            text(
                                concat!("FarDock   ", env!("CARGO_PKG_VERSION")),
                                20.,
                                p.text,
                            )
                            .font_weight(FontWeight::SEMIBOLD),
                        ),
                    )
                    .child(text(
                        self.t(
                            "原生多项目终端工作台 · Rust + GPUI",
                            "Native multi-project terminal workspace · Rust + GPUI",
                        ),
                        14.,
                        p.sub,
                    ))
                    .child(text(
                        self.t(
                            "使用本机安装的 Shell 和 AI CLI，不保存终端正文。",
                            "Uses local tools. Terminal output is not saved.",
                        ),
                        13.,
                        p.muted,
                    )),
            ),
            Section::Pricing => return self.pricing_page(p, area.into(), cx),
            Section::Ssh | Section::Proxy => return self.connection_page(p, cx),
            Section::Sessions => return self.sessions_page(p, height, cx),
            Section::Backup => return self.backup_page(p, cx),
            Section::Hooks | Section::InfoBar | Section::Statusline | Section::Developer => {
                self.integration_body(body, area.into(), p, cx)
            }
            Section::Providers => return self.provider_catalog(p, area.into(), cx),
            Section::Templates => return self.templates_page(p, area, cx),
            Section::Extensions => return self.extensions_page(p, area.into(), cx),
        };
        col()
            .flex_1()
            .min_h_0()
            .child(self.settings_heading(self.section_name(self.section), description, p, cx))
            .child(body)
    }
}
