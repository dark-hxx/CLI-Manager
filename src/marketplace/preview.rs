//! Keep the marketplace mounted while the user reviews a verified, staged package.
use super::*;
use crate::plugins::{Kind, Preview, events::AGENT, trust::Origin};
use gpui::MouseButton;

impl Market {
    pub(crate) fn prepare_preview(&mut self) {
        self.focused = false;
        self.menu = None;
        self.preview_details = false;
    }
}

fn new_access(old: &Manifest, new: &Manifest) -> bool {
    new.shares_activity()
        && (!old.shares_activity()
            || (new.needs_grant(false) && !old.needs_grant(false))
            || (new.requests(AGENT) && !old.requests(AGENT)))
}

fn compact_update(old: Option<&Item>, m: &Manifest, origin: Origin) -> bool {
    old.is_some_and(|it| {
        it.origin == origin
            && matches!(
                origin,
                Origin::Official | Origin::Community | Origin::User(_)
            )
            && !new_access(&it.manifest, m)
    })
}

impl Workspace {
    fn plugin_update_effect(&self, old: Option<&Item>, m: &Manifest) -> &'static str {
        let Some(item) = old else {
            return self.t(
                "安装后默认禁用，需手动启用。",
                "Disabled until you enable it.",
            );
        };
        if !matches!(item.status, Status::Running(_)) {
            return self.t(
                "保留数据和启用状态，不自动启动。",
                "Keeps data and enabled state without starting.",
            );
        }
        if m.needs_grant(false) {
            return self.t(
                "更新会停止插件。请重新授权后手动启动。",
                "The plugin will stop. Grant access again before starting.",
            );
        }
        if item
            .manifest
            .contributes
            .commands
            .iter()
            .any(|c| c.terminal())
        {
            return self.t(
                "请先断开此插件的终端。更新后重启插件，失败自动回退。",
                "Disconnect its terminals first. The plugin restarts and rolls back on failure.",
            );
        }
        self.t(
            "仅重启此插件，保留数据。启动失败自动回退。",
            "Only this plugin restarts. Data is kept and startup failure rolls back.",
        )
    }

    fn plugin_review_body(&self, m: &Preview, old: Option<&Item>, p: Theme) -> impl IntoElement {
        let expanded = self.market.preview_details;
        let compact = compact_update(old, m, m.origin);
        let native = m.kind == Kind::Native;
        let mut body = col()
            .id("plugin-review-body")
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .pb(px(18.))
            .gap(px(12.));
        if let Some(it) = old
            && m.shares_activity()
        {
            let added = new_access(&it.manifest, m);
            body = body.child(
                text(
                    if added {
                        self.t(
                            "新增授权要求 · 更新不会自动授权",
                            "New access requested · not granted by updating",
                        )
                    } else {
                        self.t(
                            "更新后需重新授权分享状态",
                            "Status sharing needs your approval again",
                        )
                    },
                    13.,
                    if added { p.red } else { p.accent },
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
        }
        body = body.children(self.plugin_notices(m, p));
        if !compact || expanded {
            let source = format!("{} · {}", self.t("来源", "Source"), m.source);
            body = body.child(
                col()
                    .min_w_0()
                    .flex_none()
                    .gap(px(5.))
                    .child(text(source, 12., p.sub))
                    .when(matches!(m.origin, Origin::User(_)), |d| {
                        d.child(text(self.plugin_origin(m.origin, m), 12., p.sub))
                    })
                    .when(expanded, |d| {
                        d.child(text(
                            format!(
                                "{}  ·  {}  ·  {}",
                                m.id,
                                self.local_plugin_kind(m.kind),
                                m.target
                            ),
                            12.,
                            p.sub,
                        ))
                    }),
            );
            if m.origin == Origin::Community {
                body = body.child(message(
                    self.t(
                        "社区插件由作者自己发布，源码没有经过官方审核。请确认你信任来源里的作者。",
                        "Published by its author and not reviewed by us. Make sure you trust the author shown under Source.",
                    ),
                    p.accent,
                    p,
                ));
            }
            if native {
                body = body.child(message(self.t(
                    "原生插件不受沙箱隔离，拥有当前用户的系统权限。请仅安装可信插件。",
                    "Native plugins run outside a sandbox with your privileges. Install only trusted plugins."
                ), if m.origin == Origin::Developer { p.red } else { p.accent }, p));
            } else if old.is_none() {
                body = body.child(text(
                    self.t(
                        "此插件不会启动独立程序。",
                        "This plugin cannot start a separate process.",
                    ),
                    12.,
                    p.sub,
                ));
            }
        }
        if old.is_some() {
            let notes = m.meta.changelog.trim();
            body = body.child(
                col()
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        text(self.t("本次更新", "What's new"), 13., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text(
                        if notes.is_empty() {
                            self.t("开发者未提供更新说明。", "No release notes provided.")
                        } else {
                            notes
                        },
                        13.,
                        p.sub,
                    )),
            );
        } else if !m.description(self.lang()).is_empty() {
            body = body.child(text(m.description(self.lang()), 13., p.sub).flex_none());
        }
        body.child(message(self.plugin_update_effect(old, m), p.blue, p))
    }

    pub(crate) fn local_plugin_preview(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let m = self
            .plugins
            .preview
            .as_ref()
            .filter(|_| self.on_plugin_page())?;
        let old = self.plugins.items.iter().find(|it| it.manifest.id == m.id);
        let unsigned = m.origin == Origin::Developer;
        let (title, confirm, version) = if let Some(it) = old {
            (
                self.t("更新插件", "Update plugin"),
                if unsigned {
                    self.t("仍然更新", "Update anyway")
                } else {
                    self.t("确认更新", "Update")
                },
                format!("v{}  →  v{}", it.manifest.version, m.version),
            )
        } else {
            (
                self.t("安装插件", "Install plugin"),
                if unsigned {
                    self.t("仍然安装", "Install anyway")
                } else {
                    self.t("确认安装", "Install")
                },
                format!("v{}", m.version),
            )
        };
        let header = row()
            .flex_none()
            .gap(px(8.))
            .child(
                text(title, 16., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1(),
            )
            .child(button(
                p.icon_button("plugins-preview-close", CROSS)
                    .tooltip(p.tip(self.t("关闭", "Close"))),
                true,
                cx,
                Self::plugin_cancel,
            ));
        let origin = self.plugin_origin(m.origin, m);
        let verified = matches!(
            m.origin,
            Origin::Official | Origin::Community | Origin::User(_)
        );
        let color = if m.origin == Origin::Community {
            p.accent
        } else if verified {
            p.green
        } else if unsigned {
            p.red
        } else {
            p.sub
        };
        let name = m.display_name(self.lang());
        let identity = row()
            .flex_none()
            .min_w_0()
            .gap(px(11.))
            .child(
                row()
                    .flex_none()
                    .size(px(38.))
                    .justify_center()
                    .rounded(px(10.))
                    .bg(rgb(mix(p.panel, p.accent, 12)))
                    .child(p.home(m.glyph("Package"), 19., p.accent)),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(3.))
                    .child(
                        text(name, 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .id("plugins-preview-name")
                            .tooltip(p.tip(m.id.clone())),
                    )
                    .child(text(version, 12., p.sub)),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(4.))
                    .id("plugins-preview-origin")
                    .tooltip(p.tip(format!("{origin}\n{}", m.source)))
                    .when(verified, |r| r.child(icon(CHECK, 13., color)))
                    .child(text(
                        match m.origin {
                            Origin::Official => self.t("官方签名", "Verified"),
                            Origin::Community => self.t("社区", "Community"),
                            Origin::User(_) => self.t("本地签名", "Local signer"),
                            _ => &origin,
                        },
                        12.,
                        color,
                    )),
            );
        let expanded = self.market.preview_details;
        let actions = row()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .px(px(20.))
            .py(px(14.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(button(
                row()
                    .id("plugins-preview-details")
                    .cursor_pointer()
                    .gap(px(4.))
                    .child(icon(if expanded { DOWN } else { CHEVRON }, 13., p.sub))
                    .child(text(
                        if expanded {
                            self.t("收起详情", "Hide details")
                        } else {
                            self.t("查看详情", "Details")
                        },
                        12.,
                        p.sub,
                    )),
                true,
                cx,
                |ui, _| ui.market.preview_details = !ui.market.preview_details,
            ))
            .child(div().flex_1())
            .child(button(
                p.button("plugins-cancel", self.t("取消", "Cancel")),
                true,
                cx,
                Self::plugin_cancel,
            ))
            .child(button(
                p.primary("plugins-accept").child(confirm),
                !self.plugins.busy && self.workspace_writable() && m.compatible().is_ok(),
                cx,
                |ui, cx| ui.plugin_action(Action::Install, cx),
            ));
        let dialog = card(p)
            .id("plugins-preview")
            .occlude()
            .w(px(480.))
            .max_w_full()
            .max_h_full()
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                col()
                    .flex_none()
                    .p(px(20.))
                    .gap(px(16.))
                    .child(header)
                    .child(identity),
            )
            .child(self.plugin_review_body(m, old, p))
            .child(actions);
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .p(px(16.))
                .bg(gpui::rgba(0x00000070))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.plugin_cancel(cx);
                    }),
                )
                .child(dialog),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_same_signer_updates_without_new_access_are_compact() {
        let mut m: Manifest = serde_json::from_value(serde_json::json!({
            "id":"test.plugin","name":"Demo","version":"1.0.0","apiVersion":1,
            "type":"native","target":"windows-x64","entry":"bin/plugin.exe",
            "files":{"bin/plugin.exe":"0".repeat(64)}
        }))
        .unwrap();
        let mut old = Item {
            origin: Origin::Official,
            manifest: m.clone(),
            enabled: true,
            status: Status::Ready,
            values: Default::default(),
            previous: None,
            usage: None,
        };
        m.version = "1.0.1".into();
        assert!(!compact_update(None, &m, Origin::Official));
        assert!(compact_update(Some(&old), &m, Origin::Official));
        assert!(!compact_update(Some(&old), &m, Origin::User([1; 32])));
        m.permissions.push("agent.activity".into());
        assert!(!compact_update(Some(&old), &m, Origin::Official));
        old.manifest.permissions.clone_from(&m.permissions);
        m.optional.push(AGENT.into());
        assert!(!compact_update(Some(&old), &m, Origin::Official));
        old.manifest.optional.clone_from(&m.optional);
        assert!(compact_update(Some(&old), &m, Origin::Official));
        m.requires = std::mem::take(&mut m.optional);
        assert!(!compact_update(Some(&old), &m, Origin::Official));
        old.manifest = m.clone();
        old.origin = Origin::Developer;
        assert!(!compact_update(Some(&old), &m, Origin::Developer));
    }

    #[test]
    fn preview_preserves_list_context_and_resets_disclosure() {
        let mut market = Market {
            preview_details: true,
            focused: true,
            menu: Some(Menu::Category),
            category: "system",
            page: 2,
            ..Default::default()
        };
        market.prepare_preview();
        assert!(!market.focused && !market.preview_details && market.menu.is_none());
        assert_eq!((market.category, market.page), ("system", 2));
    }
}
