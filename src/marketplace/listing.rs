use super::*;
use crate::plugins::{CheckPhase, catalog::UpdateStatus};

const PAGE_SIZE: usize = 18;

pub(super) fn matches_search(m: &Manifest, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {} {} {} {} {}",
        m.name,
        m.id,
        m.description,
        m.display_name(crate::model::Language::Chinese),
        m.display_name(crate::model::Language::English),
        m.description(crate::model::Language::Chinese),
        m.description(crate::model::Language::English),
        m.meta.author,
        m.meta.keywords.join(" ")
    )
    .to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

fn emblem(m: &Manifest, p: Theme) -> Div {
    let category = category(m);
    let glyph = CATEGORIES
        .iter()
        .find(|c| c.0 == category)
        .map_or("Package", |c| c.1);
    let color = match category {
        "appearance" | "productivity" => p.accent,
        "ai" | "development" => p.blue,
        "vcs" | "system" => p.green,
        _ => p.sub,
    };
    row()
        .size(px(38.))
        .flex_none()
        .rounded(px(10.))
        .justify_center()
        .bg(sheen(mix(p.panel, color, 20), mix(p.panel, color, 8)))
        .child(p.home(m.glyph(glyph), 20., color))
}

impl Workspace {
    fn market_results(&self) -> Vec<&Manifest> {
        let query = self.market.search.query.trim().to_lowercase();
        let cat = self.plugins.catalog.as_ref();
        let mut list: Vec<&Manifest> = match self.market.tab {
            Tab::Explore => cat
                .into_iter()
                .flat_map(|c| c.latest())
                .filter(|it| match self.market.publisher {
                    "" => true,
                    publisher => it.community() == (publisher == "community"),
                })
                .map(|it| &it.manifest)
                .collect(),
            Tab::Installed => self
                .plugins
                .items
                .iter()
                .filter(|it| {
                    !self.market.updates_only || cat.is_some_and(|c| c.update_for(it).is_some())
                })
                .map(|it| &it.manifest)
                .collect(),
        };
        list.retain(|m| {
            (self.market.category.is_empty() || category(m) == self.market.category)
                && matches_search(m, &query)
        });
        list
    }

    pub(crate) fn market_open_first(&mut self, cx: &mut Context<Self>) {
        if self.market.detail.is_some() || self.plugins.preview.is_some() {
            return;
        }
        let list = self.market_results();
        let offset = self
            .market
            .page
            .min(list.len().saturating_sub(1) / PAGE_SIZE)
            * PAGE_SIZE;
        if let Some(id) = list.get(offset).map(|m| m.id.clone()) {
            self.market.select(&id);
            self.preedit.clear();
            cx.notify();
        }
    }

    pub(super) fn market_listing(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let list = self.market_results();
        let cat = self.plugins.catalog.as_ref();
        let mut view = col().flex_none().min_w_0().gap(px(12.));
        let installed = self.market.tab == Tab::Installed;
        if !installed && let Some(cat) = cat {
            let online = cat.serial.is_some();
            let source = cat.serial.map_or_else(
                || cat.directory.display().to_string(),
                |serial| format!("{} · #{serial}", self.plugins.source.repository),
            );
            view = view.child(
                row()
                    .min_w_0()
                    .gap(px(8.))
                    .child(icon(if online { "Globe" } else { FOLDER }, 14., p.muted))
                    .child(
                        text(
                            if !online {
                                self.t("本地目录", "Local catalog")
                            } else if cat.offline {
                                self.t("在线市场 · 离线缓存", "Marketplace · Offline cache")
                            } else {
                                self.t("在线市场", "Marketplace")
                            },
                            12.,
                            p.muted,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .id("market-path")
                        .tooltip(p.tip(source)),
                    )
                    .when(!online && self.plugins.store_configured(), |d| {
                        d.child(button(
                            p.button(
                                "market-online",
                                self.t("切换到在线目录", "Use online catalog"),
                            ),
                            self.workspace_writable() && !self.plugins.busy,
                            cx,
                            |ui, cx| ui.plugin_online(cx),
                        ))
                    }),
            );
        }
        if self.market.tab != Tab::Installed
            && let Some(cat) = cat
            && !cat.warnings.is_empty()
        {
            view = view.child(
                col()
                    .id("market-warnings")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .gap(px(4.))
                    .children(
                        cat.warnings
                            .iter()
                            .map(|warning| message(warning, p.accent, p)),
                    ),
            );
        }
        if !installed && let Some(cat) = cat {
            if cat.community_stale {
                view = view.child(message(
                    self.t(
                        "暂时读不到社区目录，社区插件可能不是最新的。",
                        "The community directory is unavailable. Community plugins may be out of date.",
                    ),
                    p.accent,
                    p,
                ));
            }
            if cat.newer > 0 {
                view = view.child(message(
                    self.t(
                        "有插件需要更新 CLI-Manager 才能安装，这里没有列出。",
                        "Some plugins need a newer CLI-Manager and are not listed.",
                    ),
                    p.blue,
                    p,
                ));
            }
        }
        if list.is_empty() {
            let filtered = !self.market.search.query.trim().is_empty()
                || !self.market.category.is_empty()
                || !self.market.publisher.is_empty()
                || self.market.updates_only;
            let waiting = self.plugins.busy;
            let missing = !installed && cat.is_none();
            let (glyph, label, hint) = if waiting {
                (REFRESH, self.t("正在读取插件…", "Reading plugins…"), "")
            } else if missing && !self.plugins.store_configured() {
                (
                    "FolderOpen",
                    self.t("从本地目录浏览插件", "Browse a local catalog"),
                    self.t(
                        "请在右上角设置市场来源，或选择包含 .fdplug 插件包的目录。",
                        "Configure a marketplace in settings or choose a folder of .fdplug files.",
                    ),
                )
            } else if missing {
                (
                    "Globe",
                    self.t("尚未加载在线目录", "Catalog not loaded"),
                    self.t(
                        "可刷新重试，或从本地安装菜单选择目录。",
                        "Refresh to retry or choose a folder under Install locally.",
                    ),
                )
            } else if filtered {
                (
                    SEARCH,
                    self.t("没有匹配的插件", "No matching plugins"),
                    self.t(
                        "换个关键词，或清除筛选条件。",
                        "Try another keyword or clear your filters.",
                    ),
                )
            } else if installed {
                (
                    "Puzzle",
                    self.t("尚未安装插件", "No plugins installed"),
                    self.t(
                        "浏览插件市场，或从本地安装。",
                        "Browse the marketplace or install a local package.",
                    ),
                )
            } else {
                (
                    "Package",
                    self.t("目录中没有可用插件", "No compatible packages"),
                    self.t(
                        "尝试刷新，或切换插件来源。",
                        "Try refreshing or changing the catalog source.",
                    ),
                )
            };
            let mut empty = col()
                .items_center()
                .gap(px(10.))
                .py(px(42.))
                .px(px(12.))
                .child(
                    row()
                        .size(px(56.))
                        .rounded_full()
                        .justify_center()
                        .bg(rgb(mix(p.bg, p.accent, 10)))
                        .child(icon(glyph, 27., p.accent)),
                )
                .child(text(label, 15., p.text).font_weight(FontWeight::SEMIBOLD))
                .when(!hint.is_empty(), |d| {
                    d.child(text(hint, 13., p.sub).text_center())
                });
            if !waiting {
                if filtered && !missing {
                    empty = empty.child(button(
                        p.button("market-reset", self.t("清除筛选", "Clear filters")),
                        true,
                        cx,
                        |ui, _| {
                            ui.market.search = Line::default();
                            ui.market.category = "";
                            ui.market.publisher = "";
                            ui.market.updates_only = false;
                            ui.market.search_changed();
                        },
                    ));
                } else if installed {
                    empty = empty.child(button(
                        p.primary("market-browse")
                            .mt(px(6.))
                            .h(px(32.))
                            .child(self.t("浏览插件市场", "Browse marketplace")),
                        !self.picking,
                        cx,
                        |ui, cx| ui.switch_plugin_tab(Tab::Explore, cx),
                    ));
                } else if self.workspace_writable() {
                    let online = missing && self.plugins.store_configured();
                    empty = empty.child(button(
                        p.button(
                            "market-source",
                            if online {
                                self.t("重新加载", "Retry")
                            } else {
                                self.t("选择本地目录", "Choose local folder")
                            },
                        ),
                        !self.picking,
                        cx,
                        move |ui, cx| {
                            if online {
                                ui.plugin_online(cx)
                            } else {
                                ui.plugin_directory(cx)
                            }
                        },
                    ));
                }
            }
            return view.child(empty);
        }
        let page = self.market.page.min((list.len() - 1) / PAGE_SIZE);
        let pages = list.len().div_ceil(PAGE_SIZE);
        let tile_width = if installed { 350. } else { 314. };
        let columns = (width / tile_width).floor().clamp(1., 6.) as usize;
        let start = page * PAGE_SIZE;
        for chunk in list[start..list.len().min(start + PAGE_SIZE)].chunks(columns) {
            let mut line = row().gap(px(12.)).items_stretch().flex_none().min_w_0();
            for m in chunk {
                line = line.child(self.market_tile(m, p, cx).flex_1());
            }
            for _ in chunk.len()..columns {
                line = line.child(div().flex_1());
            }
            view = view.child(line);
        }
        view.when(pages > 1, |d| {
            d.child(
                row()
                    .gap(px(12.))
                    .justify_center()
                    .child(button(
                        p.icon_button("market-prev", "ChevronLeft"),
                        page > 0,
                        cx,
                        move |ui, _| {
                            ui.market.page = page.saturating_sub(1);
                            ui.market.list_scroll = ScrollHandle::default();
                        },
                    ))
                    .child(text(format!("{} / {pages}", page + 1), 12., p.sub))
                    .child(button(
                        p.icon_button("market-next", CHEVRON),
                        page + 1 < pages,
                        cx,
                        move |ui, _| {
                            ui.market.page = page + 1;
                            ui.market.list_scroll = ScrollHandle::default();
                        },
                    )),
            )
        })
    }

    fn market_update_action(
        &self,
        item: &Item,
        candidate: Option<&Candidate>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = item.manifest.id.clone();
        let phase = self.plugins.check_phase(&id);
        let catalog = self.plugins.catalog.as_ref();
        let hint = if catalog.is_some_and(|cat| cat.serial.is_none()) {
            self.t("重新扫描本地插件目录", "Rescan the local plugin folder")
        } else if self.plugins.store_configured() {
            self.t("从在线市场检查更新", "Check the online marketplace")
        } else {
            self.t("选择本地插件目录", "Choose a local plugin folder")
        };
        let (label, tip, color) = match phase {
            Some(CheckPhase::Checking) => (self.t("检查中…", "Checking…"), hint, p.sub),
            Some(CheckPhase::Retry) => (self.t("重新检查", "Retry"), hint, p.red),
            _ if let Some(new) = candidate => {
                return self.market_install_button(new, Some(item), p, cx);
            }
            Some(CheckPhase::Checked) => match catalog.map(|cat| cat.no_update_reason(item)) {
                Some(UpdateStatus::Current) => (self.t("已是最新", "Up to date"), hint, p.green),
                Some(UpdateStatus::DifferentSource) => (
                    self.t("来源不同", "Other source"),
                    self.t("签名来源不同，无法直接更新。点击重新检查", "Different signer. Cannot upgrade directly. Click to recheck."), p.accent),
                Some(UpdateStatus::Incompatible) => (
                    self.t("不兼容", "Incompatible"),
                    self.t("无适配当前平台、主程序或插件类型的更新。点击重新检查", "No compatible upgrade for this platform, app or plugin type. Click to recheck."), p.accent),
                Some(UpdateStatus::Missing) => (
                    self.t("目录未收录", "Not listed"),
                    self.t("当前来源没有此插件，点击重新检查", "Not listed in this catalog. Click to recheck."), p.sub),
                _ => (self.t("重新检查", "Retry"),
                    self.t("目录检查不完整，请到插件市场查看详情", "Incomplete check. See Marketplace for details."), p.accent),
            },
            None => (self.t("检查更新", "Check updates"), hint, p.text),
        };
        button(
            p.button(format!("market-check-{id}"), label)
                .text_color(rgb(color))
                .tooltip(p.tip(tip)),
            self.workspace_writable()
                && !self.plugins.busy
                && !self.picking
                && self.plugins.confirm.is_none(),
            cx,
            move |ui, cx| ui.plugin_check_updates(Some(id.clone()), cx),
        )
    }

    fn market_tile(&self, m: &Manifest, p: Theme, cx: &Context<Self>) -> Div {
        let installed = self.plugins.items.iter().find(|it| it.manifest.id == m.id);
        let cat = self.plugins.catalog.as_ref();
        let candidate = if let Some(item) = installed {
            cat.and_then(|c| c.update_for(item))
        } else {
            cat.and_then(|c| c.versions(&m.id).next())
        };
        let id = m.id.clone();
        let mut actions = row().gap(px(6.)).flex_wrap();
        let origin = match (self.market.tab, installed) {
            (Tab::Installed, Some(item)) => Some(item.origin),
            _ => cat.and_then(|c| c.versions(&m.id).next()).map(|c| c.origin),
        };
        if let Some(label) = origin.and_then(|origin| self.plugin_publisher(&m.id, origin)) {
            actions = actions.child(p.badge(label));
        }
        if installed.is_none() {
            actions = actions.child(p.badge(self.local_plugin_kind(m.kind)));
        }
        if let Some(item) = installed {
            let (label, color) = self.plugin_status_label(item, p);
            if self.market.tab == Tab::Installed {
                actions = actions.child(self.plugin_toggle(item, p, cx));
            } else {
                actions = actions.child(dot(color));
            }
            actions = actions.child(text(label, 11., color));
        }
        let author = if m.meta.author.is_empty() {
            &m.id
        } else {
            &m.meta.author
        };
        let version = match (installed, candidate) {
            (Some(it), Some(new)) => {
                format!("v{} → v{}", it.manifest.version, new.manifest.version)
            }
            _ => format!("v{}", m.version),
        };
        actions = actions.child(row().flex_1());
        let show_actions = installed.is_some_and(|item| item.has_shortcuts("plugin-menu"))
            && self.market.tab == Tab::Installed
            && self.workspace_writable()
            && self.plugins.confirm.is_none()
            && !self.plugins.busy;
        if show_actions {
            let owner = id.clone();
            actions = actions.child(
                p.icon_button(format!("plugin-actions-{id}"), "Ellipsis")
                    .tooltip(p.tip(self.t("插件操作", "Plugin actions")))
                    .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, _, cx| {
                        ui.open_plugin_menu(&owner, e.position(), cx)
                    })),
            );
        }
        let mut controls = row().gap(px(6.)).flex_wrap();
        if self.market.tab == Tab::Installed
            && let Some(item) = installed
        {
            controls = controls
                .children(self.plugin_card_buttons(item, p, cx))
                .child(self.market_update_action(item, candidate, p, cx));
        }
        let focus = id.clone();
        controls = controls.child(button(
            p.button(
                format!("market-info-{id}"),
                if installed.is_some() {
                    self.t("管理", "Manage")
                } else {
                    self.t("详情", "Details")
                },
            ),
            true,
            cx,
            move |ui, _| ui.market.select(&focus),
        ));
        if self.market.tab == Tab::Explore
            && let Some(candidate) = candidate
        {
            controls = controls.child(self.market_install_button(candidate, installed, p, cx));
        }
        actions = actions.child(controls);
        let heading = button(
            col()
                .id(format!("market-tile-{id}"))
                .when(show_actions, |tile| {
                    let owner = id.clone();
                    tile.on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |ui, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            ui.open_plugin_menu(&owner, e.position, cx);
                        }),
                    )
                })
                .cursor_pointer()
                .gap(px(10.))
                .min_h(px(86.))
                .flex_1()
                .tooltip(p.tip(self.t("查看详情", "View details")))
                .child(
                    row().gap(px(10.)).child(emblem(m, p)).child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                text(m.display_name(self.lang()), 14., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .child(text(author, 12., p.muted).min_w_0().truncate())
                                    .child(
                                        text(
                                            version,
                                            12.,
                                            if installed.is_some() && candidate.is_some() {
                                                p.accent
                                            } else {
                                                p.muted
                                            },
                                        )
                                        .min_w_0()
                                        .truncate(),
                                    ),
                            ),
                    ),
                )
                .child(
                    text(
                        if m.description(self.lang()).is_empty() {
                            m.id.as_str()
                        } else {
                            m.description(self.lang())
                        },
                        12.,
                        p.sub,
                    )
                    .line_clamp(2),
                ),
            true,
            cx,
            move |ui, _| ui.market.select(&id),
        );
        card(p)
            .p(px(14.))
            .gap(px(12.))
            .hover(move |s| s.border_color(rgb(mix(p.line, p.accent, 44))))
            .child(heading)
            .child(actions)
    }
}
