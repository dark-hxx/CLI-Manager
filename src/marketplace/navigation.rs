use super::*;

impl Workspace {
    pub(super) fn market_header(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let idle = !self.plugins.busy && self.plugins.preview.is_none() && !self.picking;
        let editable = idle && self.workspace_writable();
        let choose = self.t("选择目录", "Choose folder");
        let import = self.t("本地安装", "Install file");
        row()
            .h(px(52.))
            .flex_none()
            .px(px(14.))
            .gap(px(8.))
            .bg(rgb(p.rail))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(icon("Puzzle", 19., p.accent))
            .child(
                text(self.t("插件市场", "Marketplace"), 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            )
            .child(row().min_w_0().flex_1().when(self.plugins.busy, |d| {
                let label = if self.plugins.cancelling() {
                    self.t("正在取消…", "Cancelling…")
                } else if self.plugins.transferring() {
                    self.t("正在获取并验证…", "Fetching and verifying…")
                } else {
                    self.t("处理中…", "Working…")
                };
                d.child(text(label, 12., p.muted).truncate())
            }))
            .when(self.plugins.transferring(), |d| {
                d.child(button(
                    p.button("market-cancel-sync", self.t("取消传输", "Cancel")),
                    !self.plugins.cancelling(),
                    cx,
                    |ui, cx| {
                        ui.plugins.cancel_transfer();
                        cx.notify();
                    },
                ))
            })
            .child(button(
                p.button("market-github", "")
                    .child(icon("Globe", 15., p.accent))
                    .when(width >= 720., |d| d.child(self.t("在线目录", "Online")))
                    .tooltip(p.tip(self.t(
                        "从 GitHub 同步已签名目录，跟随设置中的全局代理",
                        "Sync from GitHub using global proxy settings",
                    ))),
                editable,
                cx,
                |ui, cx| ui.plugin_online(cx),
            ))
            .child(button(
                p.button("market-directory", "")
                    .child(icon("FolderOpen", 15., p.sub))
                    .when(width >= 640., |d| d.child(choose))
                    .tooltip(p.tip(choose)),
                editable,
                cx,
                |ui, cx| ui.plugin_directory(cx),
            ))
            .child(button(
                p.primary("market-install")
                    .child(icon(ADD, 15., p.on_primary))
                    .when(width >= 500., |d| d.child(import))
                    .tooltip(p.tip(import)),
                editable,
                cx,
                |ui, cx| ui.plugin_import(cx),
            ))
            .child(button(
                p.icon_button("market-refresh", REFRESH)
                    .tooltip(p.tip(self.t(
                        "刷新当前来源和已安装插件",
                        "Refresh source and installed plugins",
                    ))),
                idle,
                cx,
                |ui, cx| ui.plugin_refresh_market(cx),
            ))
            .child(button(
                p.icon_button("market-close", CROSS)
                    .tooltip(p.tip(self.t("关闭插件市场", "Close marketplace"))),
                true,
                cx,
                |ui, cx| ui.navigate(Page::Desk, cx),
            ))
    }

    pub(super) fn market_nav(&self, p: Theme, narrow: bool, cx: &Context<Self>) -> Div {
        let state = &self.market;
        let items = &self.plugins.items;
        let updates = items
            .iter()
            .filter(|it| {
                self.plugins
                    .catalog
                    .as_ref()
                    .is_some_and(|cat| cat.update(&it.manifest).is_some())
            })
            .count();
        let nav = |id: String, glyph: &'static str, label: &'static str, selected: bool| {
            row()
                .id(id)
                .flex_none()
                .cursor_pointer()
                .gap(px(8.))
                .px(px(9.))
                .h(px(32.))
                .rounded(px(8.))
                .when(selected, |d| d.bg(rgb(p.active)))
                .when(!selected, |d| d.hover(move |s| s.bg(rgb(p.hover))))
                .child(icon(glyph, 15., if selected { p.accent } else { p.muted }))
                .child(
                    text(label, 13., if selected { p.accent } else { p.sub })
                        .truncate()
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                )
        };
        let tabs = [
            (Tab::Explore, "Puzzle", self.t("探索插件", "Explore"), None),
            (
                Tab::Installed,
                "Package",
                self.t("已安装", "Installed"),
                Some(items.len()),
            ),
            (
                Tab::Updates,
                "Download",
                self.t("可更新", "Updates"),
                Some(updates),
            ),
        ];
        let mut group = if narrow { row().flex_wrap() } else { col() };
        group = group.gap(px(4.)).flex_none();
        for (tab, glyph, label, count) in tabs {
            let b = nav(
                format!("market-nav-{glyph}"),
                glyph,
                label,
                state.tab == tab,
            )
            .when_some(count, |d, n| {
                d.child(row().flex_1()).child(p.badge(n.to_string()))
            });
            group = group.child(button(b, true, cx, move |ui, _| {
                ui.market = Market {
                    tab,
                    ..Market::default()
                };
                ui.plugins.confirm = None;
            }));
        }
        if narrow {
            let index = CATEGORIES
                .iter()
                .position(|c| c.0 == state.category)
                .unwrap_or(0);
            let (_, glyph, zh, en) = CATEGORIES[index];
            group = group.child(button(
                p.button("market-filter", "")
                    .child(icon(glyph, 14., p.sub))
                    .child(self.t(zh, en))
                    .child(icon(
                        if state.filters_open {
                            "ChevronUp"
                        } else {
                            DOWN
                        },
                        12.,
                        p.muted,
                    ))
                    .tooltip(p.tip(self.t("切换分类", "Change category"))),
                true,
                cx,
                move |ui, _| {
                    ui.market.filters_open = !ui.market.filters_open;
                },
            ));
            if !state.filters_open {
                return group;
            }
        }
        let mut categories = if narrow { row().flex_wrap() } else { col() }
            .gap(px(3.))
            .flex_none();
        for (key, glyph, zh, en) in CATEGORIES {
            let b = nav(
                format!("market-category-{key}"),
                glyph,
                self.t(zh, en),
                state.category == key,
            );
            categories = categories.child(button(b, true, cx, move |ui, _| {
                ui.market.category = key;
                ui.market.filters_open = false;
                ui.market.detail = None;
                ui.market.rollback = None;
                ui.plugins.confirm = None;
                ui.market.search_changed();
            }));
        }
        if narrow {
            return col().gap(px(6.)).flex_none().child(group).child(
                col()
                    .id("market-filters")
                    .max_h(px(108.))
                    .overflow_y_scroll()
                    .child(categories),
            );
        }
        col()
            .w(px(180.))
            .flex_none()
            .bg(rgb(p.rail))
            .border_r_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .id("market-nav")
                    .p(px(10.))
                    .overflow_y_scroll()
                    .min_h_0()
                    .gap(px(12.))
                    .child(group)
                    .child(div().h(px(1.)).flex_none().bg(rgb(p.line)))
                    .child(categories),
            )
    }

    pub(super) fn market_search(&self, p: Theme, cx: &Context<Self>) -> Div {
        let placeholder = self.t(
            "搜索名称、作者、ID 或关键词",
            "Search name, author, ID or keywords",
        );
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
                    .on_click(cx.listener(|ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.market.focused = true;
                        cx.notify();
                    })),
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
