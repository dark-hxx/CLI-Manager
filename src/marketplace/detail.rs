use super::*;
use crate::plugins::Kind;

impl Workspace {
    pub(super) fn market_install_button(
        &self,
        candidate: &Candidate,
        installed: Option<&Item>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let candidate = candidate.clone();
        let updating = installed.is_some();
        let title = if updating {
            self.t("更新", "Update")
        } else {
            self.t("安装", "Install")
        };
        button(
            p.primary(format!(
                "market-add-{}-{}",
                candidate.manifest.id, candidate.manifest.version
            ))
            .child(title),
            !self.plugins.busy && self.workspace_writable() && self.plugins.confirm.is_none(),
            cx,
            move |ui, cx| {
                ui.market.rollback = None;
                ui.plugin_candidate(candidate.clone(), cx);
            },
        )
    }

    pub(super) fn market_detail(&self, id: &str, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let item = self.plugins.items.iter().find(|it| it.manifest.id == id);
        let cat = self.plugins.catalog.as_ref();
        let latest = cat.and_then(|c| c.versions(id).next());
        let selectable = match item {
            Some(it) => cat.and_then(|c| c.update_for(it)),
            None => latest,
        };
        let current = item.map(|it| &it.manifest);
        let shown = if self.market.tab == Tab::Installed {
            current.or_else(|| latest.map(|c| &c.manifest))
        } else {
            latest.map(|c| &c.manifest).or(current)
        };
        let Some(m) = shown else {
            return message(
                self.t(
                    "插件不在当前列表中，请返回或刷新。",
                    "This item is no longer available. Go back or refresh.",
                ),
                p.sub,
                p,
            );
        };
        let mut view = col().gap(px(12.)).min_w_0().flex_none();
        if let Some(it) = item {
            view = view.child(self.local_plugin_card(it, p, width, cx));
        }
        if let Some(candidate) = selectable {
            let pkg = &candidate.manifest;
            let mut hero = card(p)
                .p(px(16.))
                .gap(px(9.))
                .border_color(rgb(mix(p.line, p.accent, 42)))
                .child(
                    row()
                        .gap(px(9.))
                        .child(p.home(pkg.glyph("Package"), 18., p.accent))
                        .child(
                            text(pkg.display_name(self.lang()), 15., p.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(self.market_install_button(candidate, item, p, cx)),
                );
            let version = if let Some(old) = current {
                format!(
                    "{}  ·  v{} → v{}",
                    self.t("可用更新", "Available update"),
                    old.version,
                    pkg.version
                )
            } else {
                format!("{}  ·  v{}", self.local_plugin_kind(pkg.kind), pkg.version)
            };
            hero = hero.child(text(version, 12., p.accent)).child(
                text(
                    if candidate.online() {
                        candidate.size_label()
                    } else {
                        candidate.source()
                    },
                    12.,
                    p.muted,
                )
                .truncate()
                .id("market-pkg-path")
                .tooltip(p.tip(candidate.source())),
            );
            if item.is_some_and(|it| matches!(it.status, Status::Running(_))) {
                hero = hero.child(message(
                    self.t(
                        "更新只重启此插件，不重启应用。",
                        "Only this plugin restarts during update.",
                    ),
                    p.blue,
                    p,
                ));
            }
            view = view.child(hero);
        } else if let (Some(candidate), Some(it)) = (latest, item)
            && !candidate.same_source(it)
        {
            view = view.child(message(
                self.t("签名来源不同，不能直接更新。如需切换来源，请先卸载旧插件（保留数据），再核对来源并安装。","Different signer. To switch sources, uninstall the plugin (data retained), then review and install the new package."),
                p.accent,
                p,
            ));
        } else if let Some(candidate) = latest
            && let Some(current) = current
            && candidate.manifest.kind != current.kind
        {
            view = view.child(message(
                self.t(
                    "目录项与已安装插件类型不同，无法更新。",
                    "The catalog and installed plugin types differ. Update blocked.",
                ),
                p.red,
                p,
            ));
        }
        let installed = current == Some(m);
        if installed && !self.market.management && self.market.rollback.is_none() {
            return view;
        }
        if self.market.tab != Tab::Installed || !installed {
            view = view.child(self.market_metadata(m, installed, p, cx));
        }
        if let Some(repo) = latest.and_then(Candidate::author_repository) {
            view = view.child(self.market_author(repo, p, cx));
        }
        if let Some(info) = self.plugin_notices(m, p) {
            view = view.child(card(p).p(px(14.)).child(info));
        }
        if !m.meta.screenshot.is_empty() {
            view = view.child(self.market_media(m, p, cx));
        }
        if !m.meta.changelog.is_empty()
            && cat.is_none_or(|c| c.versions(id).all(|v| &v.manifest != m))
        {
            view = view.child(
                card(p)
                    .p(px(14.))
                    .gap(px(8.))
                    .child(
                        text(
                            self.t("当前版本更新日志", "Current release notes"),
                            13.,
                            p.text,
                        )
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .child(text(&m.meta.changelog, 12., p.sub)),
            );
        }
        if let Some(it) = item
            && let Some(prev) = &it.previous
        {
            view = view.child(self.market_previous(it, prev, p, cx));
        }
        if let Some(cat) = cat
            && latest.is_some()
        {
            let mut history = card(p).p(px(14.)).gap(px(10.)).child(
                text(
                    self.t("版本历史与更新日志", "Versions & release notes"),
                    14.,
                    p.text,
                )
                .font_weight(FontWeight::MEDIUM),
            );
            for entry in cat.versions(id) {
                let manifest = &entry.manifest;
                let mut head = row().gap(px(8.)).child(
                    text(format!("v{}", manifest.version), 13., p.text)
                        .min_w_0()
                        .truncate(),
                );
                if current == Some(manifest) {
                    head = head.child(p.badge(self.t("已安装", "Installed")));
                } else if current.is_some_and(|old| old.version == manifest.version) {
                    head = head.child(text(
                        self.t("同版本内容不同", "Different contents"),
                        12.,
                        p.red,
                    ));
                } else if can_choose(current, manifest)
                    && item.is_none_or(|it| entry.same_source(it))
                    && selectable.is_none_or(|c| c.manifest != *manifest)
                {
                    head = head
                        .child(row().flex_1())
                        .child(self.market_install_button(entry, item, p, cx));
                }
                history = history.child(
                    col()
                        .gap(px(6.))
                        .pt(px(9.))
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .child(head)
                        .when(!manifest.meta.changelog.is_empty(), |d| {
                            d.child(text(&manifest.meta.changelog, 12., p.sub))
                        }),
                );
            }
            view = view.child(history);
        }
        view
    }

    fn market_author(&self, repository: &str, p: Theme, cx: &Context<Self>) -> Div {
        let url = format!("https://github.com/{repository}");
        card(p)
            .p(px(14.))
            .gap(px(9.))
            .child(message(
                self.t(
                    "社区插件由作者自己发布，源码没有经过官方审核。安装前请确认你信任作者。",
                    "Community plugins are published by their authors and not reviewed by us. Make sure you trust the author.",
                ),
                p.accent,
                p,
            ))
            .child(row().child(button(
                p.button("market-author", "")
                    .child(text(repository.to_owned(), 12., p.text))
                    .child(icon(EXTERNAL, 13., p.sub))
                    .tooltip(p.tip(url.clone())),
                true,
                cx,
                move |_, cx| cx.open_url(&url),
            )))
    }

    fn market_metadata(&self, m: &Manifest, installed: bool, p: Theme, cx: &Context<Self>) -> Div {
        let meta = &m.meta;
        let key = category(m);
        let (_, _, zh, en) = CATEGORIES
            .iter()
            .copied()
            .find(|c| c.0 == key)
            .unwrap_or(CATEGORIES[7]);
        let mut tags = row()
            .gap(px(6.))
            .flex_wrap()
            .child(p.badge(self.t(zh, en)))
            .child(p.badge(m.target.clone()))
            .child(p.badge(format!("API {}", m.api_version)));
        if !meta.min_host.is_empty() {
            tags = tags.child(p.badge(format!("CLI-Manager ≥ {}", meta.min_host)));
        }
        if !meta.license.is_empty() {
            tags = tags.child(p.badge(meta.license.clone()));
        }
        let mut info = card(p)
            .p(px(14.))
            .gap(px(9.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(9.))
                    .child(
                        text(self.t("插件信息", "About"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(!installed, |r| {
                        r.child(text(format!("v{}", m.version), 12., p.muted))
                    })
                    .when(!meta.author.is_empty(), |d| {
                        d.child(icon("UserRound", 14., p.sub))
                            .child(text(&meta.author, 12., p.sub).truncate())
                    }),
            )
            .child(text(&m.id, 12., p.muted))
            .child(tags)
            .when(!installed && !m.description(self.lang()).is_empty(), |d| {
                d.child(text(m.description(self.lang()), 13., p.text))
            });
        if !meta.keywords.is_empty() {
            info = info.child(text(
                format!("#{}", meta.keywords.join("   #")),
                12.,
                p.blue,
            ));
        }
        let permissions = if m.kind == Kind::Native {
            self.t(
                "原生程序使用当前用户的系统权限，不受沙箱保护。",
                "Native process runs with your account permissions, outside a sandbox.",
            )
        } else {
            self.t(
                "无需额外宿主权限，不执行原生程序。",
                "No extra host permissions or native process.",
            )
        };
        info = info.child(message(
            permissions,
            if m.kind == Kind::Native {
                p.accent
            } else {
                p.blue
            },
            p,
        ));
        let contributions = &m.contributes;
        let mut features = row().gap(px(6.)).flex_wrap();
        let commands = contributions
            .commands
            .iter()
            .map(|c| m.localized(self.lang(), &format!("command.{}", c.id), &c.title))
            .collect::<Vec<_>>();
        for (label, n) in [
            (self.t("命令", "Commands"), commands.len()),
            (self.t("设置", "Settings"), contributions.settings.len()),
            (self.t("菜单", "Menus"), contributions.menus.len()),
            (
                self.t("状态栏", "Status bar"),
                usize::from(contributions.status_bar.is_some()),
            ),
        ] {
            if n > 0 {
                features = features.child(p.badge(format!("{label} {n}")));
            }
        }
        if !installed && (!commands.is_empty() || !contributions.settings.is_empty()) {
            info = info.child(features).when(!commands.is_empty(), |d| {
                d.child(text(commands.join("  ·  "), 12., p.sub))
            });
        }
        if !meta.repository.is_empty() || !meta.issues.is_empty() {
            let mut links = row().gap(px(8.)).flex_wrap();
            for (key, label, url) in [
                ("repo", self.t("源代码", "Source"), &meta.repository),
                ("issues", self.t("问题反馈", "Issues"), &meta.issues),
            ] {
                if !url.is_empty() {
                    let url = url.clone();
                    links = links.child(button(
                        p.button(format!("market-{key}"), label)
                            .child(icon(EXTERNAL, 13., p.sub))
                            .tooltip(p.tip(url.clone())),
                        true,
                        cx,
                        move |_, cx| cx.open_url(&url),
                    ));
                }
            }
            info = info.child(links);
        }
        info
    }

    fn market_previous(
        &self,
        item: &Item,
        previous: &Manifest,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let versions = (item.manifest.version.clone(), previous.version.clone());
        let asking = self.market.rollback.as_ref() == Some(&versions);
        let running = matches!(item.status, Status::Running(_));
        let ready = !running
            && !self.plugins.busy
            && self.workspace_writable()
            && self.plugins.confirm.is_none();
        let id = item.manifest.id.clone();
        let mut actions = row()
            .gap(px(9.))
            .flex_wrap()
            .child(icon("RotateCcw", 15., p.sub))
            .child(text(
                format!(
                    "{}  ·  v{}",
                    self.t("保留版本", "Retained release"),
                    previous.version
                ),
                13.,
                p.sub,
            ))
            .child(row().flex_1());
        if asking {
            actions = actions
                .child(button(
                    p.button("market-rollback-cancel", self.t("取消", "Cancel")),
                    true,
                    cx,
                    |ui, _| ui.market.rollback = None,
                ))
                .child(button(
                    p.button("market-rollback-ok", self.t("确认回退", "Confirm rollback"))
                        .text_color(rgb(p.red)),
                    ready,
                    cx,
                    move |ui, cx| {
                        ui.market.rollback = None;
                        ui.plugin_action(Action::Rollback(id.clone()), cx);
                    },
                ));
        } else {
            actions = actions.child(button(
                p.button("market-rollback", self.t("回退", "Roll back")),
                ready,
                cx,
                move |ui, _| ui.market.rollback = Some(versions.clone()),
            ));
        }
        card(p).p(px(14.)).gap(px(9.)).child(actions)
            .when(asking,|d|d.child(message(self.t("回退将禁用插件并保留插件数据。请确认旧版兼容当前数据。","Rollback disables the plugin and keeps its data. Ensure the previous release can read that data."),p.accent,p)))
            .when(running,|d|d.child(text(self.t("停止运行后可以回退。","Stop the plugin to roll back."),12.,p.muted)))
    }
}

pub(super) fn can_choose(current: Option<&Manifest>, candidate: &Manifest) -> bool {
    let Some(current) = current else {
        return true;
    };
    current.id == candidate.id
        && current.kind == candidate.kind
        && matches!((semver::Version::parse(&candidate.version),semver::Version::parse(&current.version)),
        (Ok(next),Ok(old)) if next.cmp_precedence(&old).is_gt())
}
