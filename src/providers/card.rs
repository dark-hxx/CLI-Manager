use super::*;
use crate::{model::Language, pricing::icons::vendor_mark, provider::Readiness};

const BOX: &str = "Package";

fn summary(item: &Provider, common: &str, lang: Language) -> String {
    let Some(managed) = &item.managed else {
        return item.target.clone();
    };
    let model = managed.request_model(item.tool, common);
    if !model.is_empty() {
        model
    } else if !managed.base_url.is_empty() {
        managed.base_url.clone()
    } else {
        lang.t("尚未配置", "Not configured").into()
    }
}

fn status(item: &Provider, prefs: &Settings, p: Theme) -> (u32, &'static str) {
    let lang = prefs.lang;
    let warning = if prefs.light { 0xa05d0a } else { 0xe8ae50 };
    match item.readiness(prefs.common(item.tool)) {
        Readiness::InvalidReference => (
            warning,
            lang.t(
                "配置引用无效，请检查名称或路径",
                "Invalid reference. Check the profile name or path.",
            ),
        ),
        _ if !prefs.provider_enabled(item.id) => (
            p.muted,
            lang.t("已禁用，配置仍保留", "Disabled. Settings retained."),
        ),
        Readiness::MissingEndpoint => (warning, lang.t("尚未填写 API 地址", "Missing API URL")),
        Readiness::MissingModel => (warning, lang.t("尚未指定请求模型", "Missing request model")),
        Readiness::MissingKey => (warning, lang.t("缺少可用的活动密钥", "No active API key")),
        Readiness::Ready if item.managed.is_none() => (
            p.green,
            lang.t(
                "引用格式有效，启动时由 CLI 读取",
                "Valid reference format. The CLI resolves it on launch.",
            ),
        ),
        Readiness::Ready => (
            p.green,
            lang.t(
                "配置已就绪，未验证连通性",
                "Ready to bind. Connectivity has not been tested.",
            ),
        ),
    }
}

impl Workspace {
    fn provider_mark(item: &Provider, note: &str, p: Theme) -> Div {
        // 不使用 CLI 类型冒充上游品牌；同一 CLI 下可能配置多个不同厂商。
        let glyph = vendor_mark(&item.name.to_ascii_lowercase(), p).or_else(|| {
            let config = item.managed.as_ref()?;
            vendor_mark(&note.to_ascii_lowercase(), p)
                .or_else(|| vendor_mark(&config.base_url.to_ascii_lowercase(), p))
        });
        row()
            .size(px(28.))
            .flex_none()
            .justify_center()
            .rounded(px(7.))
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .child(glyph.unwrap_or_else(|| icon(BOX, 16., p.muted).into_any_element()))
    }

    pub(super) fn provider_card(
        &self,
        item: &Provider,
        handle: Option<usize>,
        links: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = item.id;
        let selected = (self.catalog.keyboard_focus && self.catalog.focused == Some(id))
            || self.catalog.detail.is_some_and(|(active, _)| active == id);
        let grip = row()
            .id(("provider-grip", id))
            .w(px(28.))
            .h_full()
            .justify_center()
            .flex_none()
            .child(icon(GRIP, 15., p.muted))
            .when(handle.is_none(), |el| el.opacity(0.4))
            .when_some(handle, |el, index| {
                let drag = ProviderDrag {
                    id,
                    index,
                    name: item.name.clone(),
                    theme: p,
                };
                el.cursor(gpui::CursorStyle::OpenHand)
                    .when(!cx.has_active_drag(), |el| {
                        el.tooltip(p.tip(self.t("拖动排序  Alt+↑/↓", "Drag to reorder  Alt+↑/↓")))
                    })
                    .on_drag(drag, |data, _, _, cx| cx.new(|_| data.clone()))
            });
        let note = summary(item, self.prefs.common(item.tool), self.lang());
        let (color, reason) = status(item, &self.prefs, p);
        let bindings = self.t("直接绑定项目", "Direct project bindings");
        let content = row()
            .id(("provider-card", id))
            .min_w_0()
            .flex_1()
            .h_full()
            .px(px(6.))
            .gap(px(10.))
            .cursor_pointer()
            .child(Self::provider_mark(item, &note, p))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                text(&item.name, 14., p.text)
                                    .id(("provider-name", id))
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .tooltip(p.tip(format!("{}\n{bindings} · {links}", item.name))),
                            )
                            .when(self.catalog.access.current(item.tool, id), |el| {
                                el.child(self.current_badge(p))
                            })
                            .when_some(self.relay_rank(item), |el, rank| {
                                el.child(
                                    p.badge(format!("#{rank}")).id(("queue-rank", id)).tooltip(
                                        p.tip(self.t("路由队列顺序", "Routing queue position")),
                                    ),
                                )
                            })
                            .when(self.prefs.default_provider(item.tool) == Some(id), |el| {
                                el.child(
                                    p.badge(self.t("工作区默认", "Default"))
                                        .bg(rgb(p.active))
                                        .text_color(rgb(p.accent)),
                                )
                            }),
                    )
                    .child(
                        text(&note, 12., p.muted)
                            .id(("provider-summary", id))
                            .truncate()
                            .tooltip(p.tip(note)),
                    ),
            )
            .child(
                row()
                    .id(("provider-status", id))
                    .size(px(22.))
                    .flex_none()
                    .justify_center()
                    .child(dot(color).size(px(8.)))
                    .tooltip(p.tip(reason)),
            )
            .on_click(cx.listener(move |ui, _, _, cx| ui.open_details(id, cx)));
        col().h(px(62.)).w_full().pb(px(6.)).child(
            row()
                .id(("provider-row", id))
                .group("provider-row")
                .size_full()
                .rounded_lg()
                .border_1()
                .border_color(rgb(if selected { p.accent } else { p.line }))
                .bg(rgb(if selected { p.active } else { p.panel }))
                .hover(move |s| s.bg(rgb(p.hover)))
                .when_some(handle, |el, index| {
                    el.drag_over::<ProviderDrag>(move |s, drag, _, _| {
                        if drag.id == id {
                            return s;
                        }
                        let s = s.bg(rgb(p.active)).border_color(rgb(p.accent));
                        if drag.index < index {
                            s.border_b_2()
                        } else {
                            s.border_t_2()
                        }
                    })
                    .on_drop(cx.listener(
                        move |ui, drag: &ProviderDrag, _, cx| {
                            ui.move_provider(drag.id, id, cx);
                        },
                    ))
                })
                .child(grip)
                .child(content)
                .child(self.catalog_row_menu(item, p, cx))
                .child(
                    self.provider_toggle(id, self.prefs.provider_in_use(id), p, cx)
                        .ml(px(6.))
                        .mr(px(10.)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Managed, ProviderKey};

    #[test]
    fn status_agrees_with_binding_and_summary_uses_the_launch_model() {
        let p = Theme::new(false);
        let mut prefs = Settings::default();
        let tool = Tool::Codex;
        let id = prefs.allocate();
        let mut item = Provider {
            id,
            tool,
            name: "Studio".into(),
            target: "invalid profile".into(),
            managed: None,
        };
        assert_eq!(item.readiness(""), Readiness::InvalidReference);
        assert_ne!(status(&item, &prefs, p).0, p.green);
        item.target.clear();
        item.managed = Some(Managed::new(tool));
        assert_eq!(item.readiness(""), Readiness::MissingEndpoint);
        item.managed.as_mut().unwrap().base_url = "https://example.invalid".into();
        assert_eq!(item.readiness(""), Readiness::MissingModel);
        assert_eq!(summary(&item, "", prefs.lang), "https://example.invalid");
        let common = "model='shared'";
        item.managed.as_mut().unwrap().mapping = r#"{"shared":"gpt-5"}"#.into();
        prefs.update_common(tool, common.into()).unwrap();
        assert_eq!(item.readiness(common), Readiness::MissingKey);
        assert_eq!(summary(&item, common, prefs.lang), "gpt-5");
        item.managed
            .as_mut()
            .unwrap()
            .keys
            .push(ProviderKey::first(vec![1]));
        prefs.providers.push(item.clone());
        assert_eq!(status(&item, &prefs, p).0, p.green);
        assert!(prefs.can_route(tool, id));
        assert!(prefs.set_provider_enabled(id, false));
        assert_eq!(status(&item, &prefs, p).0, p.muted);
        assert!(!prefs.can_route(tool, id));
        assert!(prefs.set_provider_enabled(id, true));
        assert!(prefs.set_default_provider(tool, Some(id)));
        assert!(!prefs.set_provider_enabled(id, false));
        assert_eq!(status(&item, &prefs, p).0, p.green);
    }
}
