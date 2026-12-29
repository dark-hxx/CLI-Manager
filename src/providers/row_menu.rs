use super::{Settings, Workspace};
use crate::{style::*, workspace::Confirm};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, ScrollStrategy, anchored, deferred, div,
    point, prelude::*, px, rgb, size,
};

#[derive(Clone, Copy)]
enum Action {
    Edit,
    Duplicate,
    Global,
    Default,
    Up,
    Down,
    Delete,
}

impl Settings {
    // 与原版一致：复制的是配置而非授权。禁用状态、密钥和项目关联不随副本迁移。
    fn duplicate_provider(&mut self, id: u64) -> Option<u64> {
        let mut copy = self.providers.iter().find(|v| v.id == id)?.clone();
        if let Some(config) = copy.managed.as_mut() {
            config.keys.clear();
        }
        let suffix = self.lang.t("副本", "Copy");
        for n in 1..=self.providers.len() + 1 {
            let tail = if n == 1 {
                format!(" {suffix}")
            } else {
                format!(" {suffix} {n}")
            };
            let mut base = copy.name.trim_end().to_string();
            while base.len() + tail.len() > 512 {
                base.pop()?;
            }
            let name = base + &tail;
            if self
                .providers
                .iter()
                .any(|v| v.tool == copy.tool && v.name.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            copy.id = self.allocate();
            copy.name = name;
            let new = copy.id;
            self.providers.push(copy);
            return Some(new);
        }
        None
    }
}

impl Workspace {
    fn actions(&self, id: u64) -> Vec<(Action, &'static str, &'static str, bool)> {
        let tool = self.provider_tool;
        let filtered = !self.catalog.search.query.trim().is_empty();
        let mut items = self
            .prefs
            .providers
            .iter()
            .filter(|p| p.tool == tool)
            .map(|p| p.id);
        let first = items.clone().next() == Some(id);
        let last = items.next_back() == Some(id);
        let current = self.prefs.default_provider(tool) == Some(id);
        vec![
            (Action::Edit, self.t("编辑供应商", "Edit"), PEN, true),
            (
                Action::Duplicate,
                self.t("复制供应商", "Duplicate"),
                COPY,
                true,
            ),
            (
                Action::Global,
                self.t("预览全局应用", "Preview global changes"),
                "Globe",
                self.global_eligible(id),
            ),
            (
                Action::Default,
                if current {
                    self.t("取消工作区默认", "Clear default")
                } else {
                    self.t("设为工作区默认", "Set as default")
                },
                CHECK,
                current || self.prefs.can_route(tool, id),
            ),
            (
                Action::Up,
                self.t("上移", "Move up"),
                "ArrowUp",
                !first && !filtered,
            ),
            (
                Action::Down,
                self.t("下移", "Move down"),
                "ArrowDown",
                !last && !filtered,
            ),
            (
                Action::Delete,
                self.t("删除", "Delete"),
                TRASH,
                !self.prefs.provider_in_use(id) && !self.catalog.access.current(tool, id),
            ),
        ]
    }

    pub(super) fn catalog_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((id, index)) = self.catalog.menu else {
            return;
        };
        let options = self.actions(id);
        let count = options.len();
        match key {
            "up" | "down" => {
                let step = if key == "up" { count - 1 } else { 1 };
                if let Some(next) = (1..=count)
                    .map(|n| (index + step * n) % count)
                    .find(|n| options[*n].3)
                {
                    self.catalog.menu = Some((id, next));
                }
            }
            "enter" => self.run_row_action(id, index, cx),
            "escape" | "tab" => self.catalog.menu = None,
            _ => {}
        }
        cx.notify();
    }

    fn run_row_action(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        if self.catalog.menu.is_none_or(|(target, _)| target != id) {
            return;
        }
        let Some(&(action, _, _, true)) = self.actions(id).get(index) else {
            return;
        };
        self.catalog.menu = None;
        self.catalog.focused = Some(id);
        let tool = self.provider_tool;
        let Some(item) = self
            .prefs
            .providers
            .iter()
            .find(|v| v.id == id && v.tool == tool)
        else {
            return;
        };
        match action {
            Action::Edit if item.managed.is_none() => self.edit_reference(Some(id), cx),
            Action::Edit => self.start_provider_editor(tool, Some(id), cx),
            Action::Global => self.preview_global(Some(id), cx),
            Action::Duplicate => {
                if self.provider_writable(cx)
                    && let Some(new) = self.prefs.duplicate_provider(id)
                {
                    self.catalog.search = Default::default();
                    let index = self
                        .prefs
                        .providers
                        .iter()
                        .filter(|v| v.tool == tool)
                        .count()
                        - 1;
                    self.catalog.focused = Some(new);
                    self.catalog
                        .scroll
                        .scroll_to_item(index, ScrollStrategy::Nearest);
                    self.save_provider_change(
                        self.t(
                            "副本已保存，未复制密钥或绑定",
                            "Copy saved without keys or bindings",
                        )
                        .into(),
                        cx,
                    );
                }
            }
            Action::Default => self.ask(
                Confirm::ProviderDefault(
                    tool,
                    (self.prefs.default_provider(tool) != Some(id)).then_some(id),
                ),
                cx,
            ),
            Action::Up | Action::Down => {
                let order = self
                    .prefs
                    .providers
                    .iter()
                    .filter(|v| v.tool == tool)
                    .map(|v| v.id)
                    .collect::<Vec<_>>();
                if let Some(n) = order.iter().position(|n| *n == id) {
                    let next = if matches!(action, Action::Up) {
                        n.saturating_sub(1)
                    } else {
                        n + 1
                    };
                    if let Some(target) = order.get(next) {
                        self.move_provider(id, *target, cx);
                    }
                }
            }
            Action::Delete => self.ask(Confirm::RemoveProvider(id), cx),
        }
        cx.notify();
    }

    pub(super) fn catalog_row_menu(
        &self,
        item: &crate::model::Provider,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = item.id;
        let open = self.catalog.menu.filter(|(row, _)| *row == id);
        row()
            .relative()
            .flex_none()
            .when(
                open.is_none()
                    && !(self.catalog.keyboard_focus && self.catalog.focused == Some(id)),
                |el| el.invisible().group_hover("provider-row", |s| s.visible()),
            )
            .child(
                p.icon_button(("provider-options", id), MORE)
                    .when(open.is_some(), |e| e.bg(rgb(p.active)))
                    .when(open.is_none(), |e| {
                        e.tooltip(p.tip(self.t("更多操作  Shift+F10", "More actions  Shift+F10")))
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |ui, _, _, cx| {
                            ui.catalog.menu = open.is_none().then_some((id, 0));
                            ui.catalog.focused = Some(id);
                            ui.catalog.keyboard_focus = false;
                            ui.catalog.searching = false;
                            ui.preedit.clear();
                            ui.cursor = None;
                            cx.notify();
                        }),
                    ),
            )
            .when_some(open, |el, (_, selected)| {
                let menu = p
                    .floating_menu(("provider-menu", id))
                    .w(px(214.))
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        ui.catalog.menu = None;
                        cx.notify();
                    }))
                    .children(self.actions(id).into_iter().enumerate().map(
                        |(index, (action, label, glyph, enabled))| {
                            let danger = matches!(action, Action::Delete);
                            let ink = if danger { p.red } else { p.sub };
                            row()
                                .id(("provider-option", index))
                                .px(px(8.))
                                .gap(px(8.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .text_color(rgb(ink))
                                .when(!enabled, |el| el.opacity(0.42))
                                .when(index == selected, |el| {
                                    el.bg(rgb(p.hover)).text_color(rgb(if danger {
                                        p.red
                                    } else {
                                        p.text
                                    }))
                                })
                                .when(enabled, |el| {
                                    el.cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(rgb(p.hover)).text_color(rgb(if danger {
                                                p.red
                                            } else {
                                                p.text
                                            }))
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            cx.stop_propagation();
                                            ui.run_row_action(id, index, cx);
                                        }))
                                })
                                .child(icon(glyph, 14., ink).when(!danger, |g| g.opacity(0.75)))
                                .child(
                                    div()
                                        .text_size(gpui::rems(12. / 16.))
                                        .line_height(gpui::rems(1.))
                                        .child(label),
                                )
                        },
                    ));
                el.child(
                    div().absolute().top_0().left_0().child(
                        deferred(
                            anchored()
                                .position_mode(AnchoredPositionMode::Local)
                                .attach(
                                    Bounds::new(Default::default(), size(px(28.), px(28.))),
                                    Anchor::BottomRight,
                                )
                                .offset(point(px(0.), px(4.)))
                                .child(menu),
                        )
                        .with_priority(6),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Language, Provider, Tool},
        provider::{Managed, ProviderKey},
    };

    #[test]
    fn copies_are_new_enabled_entries_without_credentials_or_bindings() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut prefs = Settings::default();
        prefs.lang = Language::English;
        let project = prefs.select(tmp.path().into());
        let id = prefs.allocate();
        prefs.providers.push(Provider {
            id,
            tool: Tool::Codex,
            name: "Studio".into(),
            target: String::new(),
            managed: Some(Managed {
                keys: vec![ProviderKey::first(vec![1, 2])],
                model: "local-model".into(),
                base_url: "https://example.invalid/v1".into(),
                ..Managed::new(Tool::Codex)
            }),
        });
        assert!(prefs.bind(project, Tool::Codex, Some(id)));
        assert!(prefs.set_default_provider(Tool::Codex, Some(id)));
        let a = prefs.duplicate_provider(id).unwrap();
        let b = prefs.duplicate_provider(id).unwrap();
        assert_ne!(a, b);
        assert_eq!(prefs.providers[1].name, "Studio Copy");
        assert_eq!(prefs.providers[2].name, "Studio Copy 2");
        assert!(prefs.set_provider_enabled(a, false));
        let c = prefs.duplicate_provider(a).unwrap();
        let reloaded = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        assert!(reloaded.provider_enabled(c) && !reloaded.provider_enabled(a));
        assert_eq!(reloaded.project(project).unwrap().codex, Some(id));
        assert_eq!(reloaded.default_provider(Tool::Codex), Some(id));
        assert!(reloaded.can_route(Tool::Codex, id));
        for item in &reloaded.providers[1..] {
            let draft = item.managed.as_ref().unwrap();
            assert!(draft.keys.is_empty());
            assert_eq!(draft.model, "local-model");
            assert!(!reloaded.can_route(Tool::Codex, item.id));
            assert!(!reloaded.provider_in_use(item.id));
        }
        Ok(())
    }
}
