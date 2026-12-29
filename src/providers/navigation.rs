use super::Workspace;
use crate::style::*;
use gpui::{Context, Div, prelude::*, px};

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
        if next != Surface::Routes {
            self.scan_global(cx);
        }
        cx.notify();
    }

    pub(super) fn provider_navigation(&self, p: Theme, cx: &Context<Self>) -> Div {
        let items = [
            (Surface::Catalog, self.t("供应商目录", "Catalog"), GRID),
            (Surface::Home, "CLI Home", FOLDER),
            (Surface::Routes, self.t("路由", "Routing"), BRANCH),
        ];
        let tabs = p
            .segmented()
            .children(items.into_iter().map(|(entry, label, glyph)| {
                let active = entry == self.catalog.surface;
                p.segment(("provider-surface", entry as usize), "", active)
                    .aria_label(label)
                    .h(px(28.))
                    .child(icon(glyph, 14., if active { p.accent } else { p.muted }))
                    .child(label)
                    .tooltip(p.tip(format!("{label}   Ctrl+{}", entry as usize + 1)))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.switch_provider_surface(entry, cx)),
                    )
            }));
        row().flex_none().child(tabs)
    }
}
