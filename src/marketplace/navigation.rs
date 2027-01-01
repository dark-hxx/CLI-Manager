use super::*;
use gpui::{MouseButton, MouseDownEvent};

const INSTALL: [(&str, &str, &str, &str); 3] = [
    ("file", "Package", "安装插件包…", "Install package…"),
    ("folder", FOLDER, "选择本地目录…", "Choose local folder…"),
    (
        "trust",
        "ShieldAlert",
        "开发者与信任…",
        "Developer & trust…",
    ),
];

impl Market {
    pub(super) fn move_menu(&mut self, menu: Menu, key: &str) {
        let count = match menu {
            Menu::Install => INSTALL.len(),
            Menu::Category => CATEGORIES.len(),
            Menu::Publisher => PUBLISHERS.len(),
        };
        self.highlight = match key {
            "home" => 0,
            "end" => count - 1,
            "up" => (self.highlight + count - 1) % count,
            _ => (self.highlight + 1) % count,
        };
    }
}

impl Workspace {
    /// 从主题商店过来：直接列出市场里的外观主题。
    pub(crate) fn browse_theme_packs(&mut self, cx: &mut Context<Self>) {
        self.section = crate::settings::Section::Plugins;
        self.switch_plugin_tab(Tab::Explore, cx);
        self.market.category = "appearance";
        cx.notify();
    }

    pub(super) fn switch_plugin_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.plugins.preview.is_some() || self.picking {
            return;
        }
        self.plugins.confirm = None;
        self.market.menu = None;
        if self.plugins.transferring() {
            self.plugins.cancel_transfer();
        } else if self.plugins.busy {
            return;
        }
        if tab == Tab::Installed {
            self.market.open_installed();
        } else {
            self.market.open_explore();
            if self.workspace_writable()
                && self.plugins.store_configured()
                && self.plugins.needs_sync()
            {
                self.plugin_online(cx);
            }
        }
    }

    pub(super) fn market_header(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let idle = !self.plugins.busy && !self.picking && self.plugins.preview.is_none();
        let mut tabs = row()
            .flex_none()
            .gap(px(if width < 460. { 10. } else { 22. }));
        for (tab, id, label) in [
            (
                Tab::Installed,
                "plugins-installed",
                self.t("已安装", "Installed"),
            ),
            (
                Tab::Explore,
                "plugins-market",
                self.t("插件市场", "Marketplace"),
            ),
        ] {
            let active = tab == self.market.tab;
            let tint = if active { p.accent } else { p.sub };
            let tab_button = row()
                .id(id)
                .h(px(46.))
                .flex_none()
                .gap(px(7.))
                .cursor_pointer()
                .border_b_2()
                .border_color(if active {
                    rgb(p.accent)
                } else {
                    gpui::transparent_black().into()
                })
                .text_color(rgb(tint))
                .text_size(gpui::rems(13. / 16.))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .hover(move |s| s.text_color(rgb(p.accent)))
                .child(label)
                .when(tab == Tab::Installed, |d| {
                    d.child(p.badge(self.plugins.items.len().to_string()))
                });
            tabs = tabs.child(button(
                tab_button,
                idle || self.plugins.transferring(),
                cx,
                move |ui, cx| {
                    if ui.market.tab != tab || ui.market.detail.is_some() || ui.market.trust_open {
                        ui.switch_plugin_tab(tab, cx);
                    }
                },
            ));
        }
        let transfer = self.plugins.transferring();
        let mut actions = row().flex_none().gap(px(8.));
        if self.plugins.busy {
            let label = if self.plugins.cancelling() {
                self.t("正在取消…", "Cancelling…")
            } else if transfer {
                self.t("正在获取并验证…", "Fetching and verifying…")
            } else {
                self.t("处理中…", "Working…")
            };
            actions = actions
                .child(text(label, 12., p.muted))
                .when(transfer, |d| {
                    d.child(button(
                        p.icon_button("market-cancel-sync", CROSS)
                            .tooltip(p.tip(self.t("取消传输", "Cancel transfer"))),
                        !self.plugins.cancelling(),
                        cx,
                        |ui, _| ui.plugins.cancel_transfer(),
                    ))
                });
        } else if !self.market.trust_open
            && self.market.detail.is_none()
            && self.plugins.preview.is_none()
        {
            let checking = self.market.tab == Tab::Installed
                && self.workspace_writable()
                && !self.plugins.items.is_empty();
            let label = if !checking {
                self.t("刷新插件和当前目录", "Refresh plugins and catalog")
            } else if self
                .plugins
                .catalog
                .as_ref()
                .is_some_and(|c| c.serial.is_none())
            {
                self.t("检查全部更新（本地）", "Check all (local)")
            } else if self.plugins.store_configured() {
                self.t("检查全部更新", "Check all for updates")
            } else {
                self.t("从目录检查更新", "Check a local folder")
            };
            let refresh = if checking && width >= 600. {
                p.button("market-refresh", "")
                    .child(icon(REFRESH, 14., p.sub))
                    .child(label)
            } else {
                p.icon_button("market-refresh", REFRESH)
            };
            actions = actions
                .child(self.market_dropdown(Menu::Install, p, width < 485., cx))
                .child(button(
                    refresh.tooltip(p.tip(label)),
                    idle,
                    cx,
                    move |ui, cx| {
                        if checking
                            || (ui.workspace_writable()
                                && (ui.plugins.catalog.is_some() || ui.plugins.store_configured()))
                        {
                            ui.plugin_check_updates(None, cx)
                        } else {
                            ui.plugin_action(Action::Refresh, cx)
                        }
                    },
                ))
                .child(button(
                    p.icon_button("market-settings", GEAR)
                        .tooltip(p.tip(self.t("插件市场设置", "Marketplace settings"))),
                    idle && self.plugins.confirm.is_none(),
                    cx,
                    |ui, _| ui.open_market_source(),
                ));
        }
        row()
            .flex_none()
            .min_w_0()
            .mx(self.settings_gutter())
            .mb(px(16.))
            .border_b_1()
            .border_color(rgb(p.line))
            .justify_between()
            .gap(px(6.))
            .when(width < 410. || (self.plugins.busy && width < 460.), |d| {
                d.flex_wrap().pb(px(6.))
            })
            .child(tabs)
            .child(actions)
    }

    pub(super) fn market_filters(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let installed = self.market.tab == Tab::Installed;
        let updates = self
            .plugins
            .items
            .iter()
            .filter(|item| {
                self.plugins
                    .catalog
                    .as_ref()
                    .is_some_and(|cat| cat.update_for(item).is_some())
            })
            .count();
        let mut tools = row().flex_none().gap(px(8.));
        if !installed {
            let community = self
                .plugins
                .catalog
                .as_ref()
                .is_some_and(|c| c.entries.iter().any(Candidate::community));
            tools = tools
                .when(community, |d| {
                    d.child(self.market_dropdown(Menu::Publisher, p, width < 560., cx))
                })
                .child(self.market_dropdown(Menu::Category, p, false, cx));
        } else if updates > 0 || self.market.updates_only {
            tools = tools.child(button(
                p.button("plugins-updates", "")
                    .h(px(34.))
                    .rounded(px(8.))
                    .when(self.market.updates_only, |d| {
                        d.bg(rgb(p.active)).border_color(rgb(p.accent))
                    })
                    .child(icon("Download", 14., p.accent))
                    .child(self.t("可更新", "Updates"))
                    .child(p.badge(updates.to_string())),
                true,
                cx,
                |ui, _| {
                    ui.market.updates_only = !ui.market.updates_only;
                    ui.market.search_changed();
                },
            ));
        }
        row()
            .min_w_0()
            .flex_none()
            .gap(px(10.))
            .px(self.settings_gutter())
            .pb(px(16.))
            .when(width < 355., |d| d.flex_col().items_start())
            .child(
                self.market_search(p, cx)
                    .min_w_0()
                    .when(width >= 355., |d| d.flex_1())
                    .when(width < 355., |d| d.w_full()),
            )
            .child(tools)
    }

    pub(super) fn choose_market_option(
        &mut self,
        menu: Menu,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.market.menu = None;
        match menu {
            Menu::Category => {
                self.market.category = CATEGORIES[index].0;
                self.market.search_changed();
            }
            Menu::Publisher => {
                self.market.publisher = PUBLISHERS[index].0;
                self.market.search_changed();
            }
            Menu::Install if index == 0 => self.plugin_import(cx),
            Menu::Install if index == 1 => self.plugin_directory(cx),
            Menu::Install => {
                self.market.focused = false;
                self.market.trust_open = true;
                self.market.pending_trust = None;
                self.market.detail_scroll = ScrollHandle::default();
                self.plugins.error = None;
            }
        }
    }

    fn market_dropdown(&self, menu: Menu, p: Theme, compact: bool, cx: &Context<Self>) -> Div {
        let install = menu == Menu::Install;
        let (options, chosen) = match menu {
            Menu::Install => (&INSTALL[..], ""),
            Menu::Category => (&CATEGORIES[..], self.market.category),
            Menu::Publisher => (&PUBLISHERS[..], self.market.publisher),
        };
        let selected = options
            .iter()
            .position(|c| c.0 == chosen)
            .unwrap_or_default();
        let (_, glyph, zh, en) = options[selected];
        let label = if install {
            self.t("本地安装", "Install locally")
        } else {
            self.t(zh, en)
        };
        let trigger = if install {
            p.primary("plugins-install")
                .child(icon(ADD, 15., p.on_primary))
        } else {
            p.button(
                match menu {
                    Menu::Publisher => "plugins-publisher",
                    _ => "plugins-category",
                },
                "",
            )
            .child(icon(glyph, 14., p.sub))
        };
        let open = self.market.menu == Some(menu);
        let button = button(
            trigger
                .h(px(32.))
                .rounded(px(8.))
                .when(!compact, |d| d.child(label))
                .child(icon(
                    if open { "ChevronUp" } else { DOWN },
                    13.,
                    if install { p.on_primary } else { p.sub },
                ))
                .tooltip(p.tip(label)),
            !install || (self.workspace_writable() && !self.picking && !self.plugins.busy),
            cx,
            move |ui, _| {
                ui.market.menu = (!open).then_some(menu);
                ui.market.highlight = selected;
            },
        );
        let mut host = row().relative().flex_none().child(button);
        if open {
            let list = p
                .floating_menu("plugin-options")
                .w(px(208.))
                .max_h(px(268.))
                .overflow_y_scroll()
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if ui.market.menu == Some(menu) {
                        ui.market.menu = None;
                        cx.notify();
                    }
                }))
                .children(
                    options
                        .iter()
                        .enumerate()
                        .map(|(index, &(_, glyph, zh, en))| {
                            let current = !install && selected == index;
                            let color = if current { p.accent } else { p.text };
                            let candidate = self.market.highlight == index;
                            option_row(("plugin-option", index), candidate, p)
                                .child(icon(glyph, 15., color))
                                .child(text(self.t(zh, en), 12., color).flex_1())
                                .when(current, |d| d.child(icon(CHECK, 14., p.accent)))
                                .on_mouse_move(cx.listener(move |ui, _, _, cx| {
                                    if ui.market.highlight != index {
                                        ui.market.highlight = index;
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.choose_market_option(menu, index, cx);
                                    cx.notify();
                                }))
                        }),
                );
            host = host.child(
                div().absolute().top(px(36.)).right_0().child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .position_mode(gpui::AnchoredPositionMode::Local)
                            .snap_to_window_with_margin(px(8.))
                            .child(list),
                    )
                    .with_priority(4),
                ),
            );
        }
        host
    }

    pub(super) fn market_search(&self, p: Theme, cx: &Context<Self>) -> Div {
        let placeholder = if self.market.tab == Tab::Installed {
            self.t("搜索已安装插件", "Search installed plugins")
        } else {
            self.t(
                "搜索名称、作者、ID 或关键词",
                "Search name, author, ID or keywords",
            )
        };
        let line = &self.market.search;
        let field = if self.market.focused {
            self.line_field(line, placeholder, p, cx)
                .border_0()
                .px(px(0.))
        } else {
            let empty = line.query.is_empty();
            text(
                if empty { placeholder } else { &line.query },
                13.,
                if empty { p.muted } else { p.text },
            )
            .min_w_0()
            .flex_1()
            .truncate()
        };
        row()
            .h(px(36.))
            .flex_none()
            .rounded(px(10.))
            .px(px(9.))
            .gap(px(8.))
            .border_1()
            .border_color(rgb(if self.market.focused {
                p.accent
            } else {
                p.line
            }))
            .bg(rgb(p.panel))
            .child(icon(SEARCH, 16., p.muted))
            .child(
                row()
                    .id("market-search")
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .child(field)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, e: &MouseDownEvent, window, cx| {
                            window.focus(&ui.focus, cx);
                            if !ui.market.focused {
                                ui.market.focused = true;
                                ui.market.search.press(e.position);
                            }
                            cx.notify();
                        }),
                    ),
            )
            .when(!line.query.is_empty(), |d| {
                d.child(button(
                    p.icon_button("market-clear", CROSS)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search"))),
                    true,
                    cx,
                    |ui, _| {
                        ui.market.search = Line::default();
                        ui.market.focused = true;
                        ui.market.search_changed();
                    },
                ))
            })
    }
}
