use super::Workspace;
use crate::style::*;
use gpui::{Context, Div, FontWeight, prelude::*, px, rgb};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Surface {
    #[default]
    Catalog,
    Home,
    Routes,
}

impl Workspace {
    pub(super) fn switch_provider_surface(&mut self, next: Surface, cx: &mut Context<Self>) {
        if self.catalog.surface == next || !self.can_leave_provider_editor(cx) {
            return;
        }
        self.reset_input();
        self.catalog.surface = next;
        if next == Surface::Home {
            self.inspect_provider_home(cx);
        }
        cx.notify();
    }

    pub(super) fn provider_navigation(&self, p: Theme, cx: &Context<Self>) -> Div {
        let items = [
            (Surface::Catalog, self.t("供应商目录", "Catalog"), GRID),
            (Surface::Home, "CLI Home", FOLDER),
            (Surface::Routes, self.t("路由", "Routing"), BRANCH),
        ];
        let tabs = row()
            .flex_none()
            .rounded_lg()
            .gap(px(3.))
            .p(px(3.))
            .bg(rgb(p.hover))
            .children(items.into_iter().map(|(entry, label, glyph)| {
                let active = entry == self.catalog.surface;
                let color = if active { p.text } else { p.sub };
                row()
                    .id(("provider-surface", entry as usize))
                    .h(px(30.))
                    .px(px(11.))
                    .gap(px(7.))
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(rgb(p.panel))
                            .shadow_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |el| el.hover(move |s| s.bg(rgb(p.active))))
                    .child(icon(glyph, 14., if active { p.accent } else { p.muted }))
                    .child(text(label, 13., color))
                    .tooltip(p.tip(format!("{label}   Ctrl+{}", entry as usize + 1)))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.switch_provider_surface(entry, cx)),
                    )
            }));
        row().flex_none().child(tabs)
    }
}
