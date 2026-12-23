use super::*;

const PAGE_SIZE: usize = 18;

pub(super) fn matches_search(m: &Manifest, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {}",
        m.name,
        m.id,
        m.description,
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
        .child(icon(glyph, 20., color))
}

impl Workspace {
    fn market_results(&self) -> Vec<&Manifest> {
        let query = self.market.search.query.trim().to_lowercase();
        let cat = self.plugins.catalog.as_ref();
        let mut list: Vec<&Manifest> = match self.market.tab {
            Tab::Explore => cat
                .into_iter()
                .flat_map(|c| c.latest())
                .map(|it| &it.manifest)
                .collect(),
            Tab::Installed => self.plugins.items.iter().map(|it| &it.manifest).collect(),
            Tab::Updates => self
                .plugins
                .items
                .iter()
                .filter_map(|it| cat?.update(&it.manifest))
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
        let title = match self.market.tab {
            Tab::Explore if cat.is_some_and(|c| c.serial.is_some()) => {
                self.t("在线目录", "Online catalog")
            }
            Tab::Explore => self.t("本地目录", "Local catalog"),
            Tab::Installed => self.t("已安装", "Installed"),
            Tab::Updates => self.t("可用更新", "Available updates"),
        };
        let mut view = col().flex_none().min_w_0().gap(px(12.));
        let mut heading = row()
            .gap(px(8.))
            .child(text(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(p.badge(list.len().to_string()));
        if self.market.tab != Tab::Installed
            && let Some(cat) = cat
        {
            let path = cat.serial.map_or_else(
                || cat.directory.display().to_string(),
                |serial| format!("GAMPA228/FarDock · #{serial}"),
            );
            heading = heading
                .child(row().flex_1())
                .child(icon(
                    if cat.serial.is_some() {
                        "Globe"
                    } else {
                        FOLDER
                    },
                    14.,
                    p.muted,
                ))
                .child(
                    text(&path, 12., p.muted)
                        .min_w_0()
                        .truncate()
                        .id("market-path")
                        .tooltip(p.tip(path)),
                );
        }
        view = view.child(heading);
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
        if list.is_empty() {
            let missing = self.market.tab != Tab::Installed && cat.is_none();
            let filtered =
                !self.market.search.query.trim().is_empty() || !self.market.category.is_empty();
            let (glyph, label, hint) = if self.plugins.busy {
                (REFRESH, self.t("正在读取插件…", "Reading plugins…"), "")
            } else if missing {
                (
                    "FolderOpen",
                    self.t("选择插件来源", "Choose a catalog"),
                    self.t(
                        "点击在线目录从 GitHub 获取签名目录，或选择含 .fdplug 的本地文件夹。",
                        "Sync the signed GitHub catalog or select a local folder of .fdplug packages.",
                    ),
                )
            } else if filtered {
                (
                    SEARCH,
                    self.t("没有匹配的插件", "No matches"),
                    self.t(
                        "换个关键词，或清除筛选条件。",
                        "Try another keyword or clear the filters.",
                    ),
                )
            } else {
                match self.market.tab {
                    Tab::Explore => (
                        "Package",
                        self.t("目录中没有可用插件", "No compatible packages"),
                        self.t(
                            "尝试刷新，或切换插件来源。",
                            "Try refreshing or changing the catalog source.",
                        ),
                    ),
                    Tab::Installed => (
                        "Puzzle",
                        self.t("尚未安装插件", "No plugins installed"),
                        self.t(
                            "从探索页选择插件，或直接安装本地文件。",
                            "Browse Explore or install a package from disk.",
                        ),
                    ),
                    Tab::Updates => (
                        "CircleCheck",
                        self.t("未发现可用更新", "No updates found"),
                        self.t(
                            "只比较所选目录中的兼容版本。",
                            "Only compatible versions in this catalog are compared.",
                        ),
                    ),
                }
            };
            let mut empty = card(p)
                .items_center()
                .gap(px(10.))
                .p(px(28.))
                .child(icon(glyph, 32., p.accent))
                .child(text(label, 15., p.text).font_weight(FontWeight::SEMIBOLD))
                .when(!hint.is_empty(), |d| d.child(text(hint, 13., p.sub)));
            if !self.plugins.busy {
                if !missing && filtered {
                    empty = empty.child(button(
                        p.button("market-reset", self.t("清除筛选", "Clear filters")),
                        true,
                        cx,
                        |ui, _| {
                            ui.market.search = Line::default();
                            ui.market.category = "";
                            ui.market.search_changed();
                        },
                    ));
                } else if self.workspace_writable() {
                    let installed = self.market.tab == Tab::Installed;
                    let action = if installed {
                        self.t("本地安装", "Install file")
                    } else {
                        self.t("选择目录", "Choose folder")
                    };
                    empty = empty.child(button(
                        p.primary("market-empty-action").child(action),
                        !self.picking,
                        cx,
                        move |ui, cx| {
                            if installed {
                                ui.plugin_import(cx)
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
        let columns = (width / 314.).floor().clamp(1., 3.) as usize;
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

    fn market_tile(&self, m: &Manifest, p: Theme, cx: &Context<Self>) -> Div {
        let installed = self.plugins.items.iter().find(|it| it.manifest.id == m.id);
        let cat = self.plugins.catalog.as_ref();
        let candidate = if let Some(item) = installed {
            cat.and_then(|c| c.update(&item.manifest))
        } else {
            cat.and_then(|c| c.versions(&m.id).next())
        };
        let id = m.id.clone();
        let mut actions = row()
            .gap(px(6.))
            .flex_wrap()
            .child(p.badge(self.local_plugin_kind(m.kind)));
        if let Some(item) = installed {
            let (label, color) = match item.status {
                Status::Disabled => (self.t("禁用", "Disabled"), p.muted),
                Status::Ready => (self.t("启用", "Enabled"), p.blue),
                Status::Running(_) => (self.t("运行中", "Running"), p.green),
                Status::Blocked(_) => (self.t("已阻止", "Blocked"), p.red),
                Status::Failed(_) => (self.t("异常", "Error"), p.red),
            };
            actions = actions.child(dot(color)).child(text(label, 11., color));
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
        let focus = id.clone();
        actions = actions.child(button(
            p.button(format!("market-info-{id}"), self.t("详情", "Details")),
            true,
            cx,
            move |ui, _| ui.market.select(&focus),
        ));
        if let Some(candidate) = candidate {
            actions = actions.child(self.market_install_button(candidate, installed, p, cx));
        }
        let heading = button(
            col()
                .id(format!("market-tile-{id}"))
                .cursor_pointer()
                .gap(px(10.))
                .flex_1()
                .tooltip(p.tip(self.t("查看详情", "View details")))
                .child(
                    row().gap(px(10.)).child(emblem(m, p)).child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                text(&m.name, 14., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(
                                text(format!("{author}  ·  {version}"), 12., p.muted).truncate(),
                            ),
                    ),
                )
                .child(
                    text(
                        if m.description.is_empty() {
                            &m.id
                        } else {
                            &m.description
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
