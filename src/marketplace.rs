//! Plugin management within Settings. The selection is an ID, never a row number or a cached package.
mod detail;
mod listing;
mod media;
mod navigation;
mod source;
mod trust;

impl Workspace {
    fn has_plugin_list(&self) -> bool {
        if self.market.trust_open {
            return false;
        }
        match self.market.tab {
            Tab::Installed => !self.plugins.items.is_empty(),
            Tab::Explore => self.plugins.catalog.is_some(),
        }
    }

    pub(crate) fn market_insert(&mut self, text: &str) {
        if let Some(draft) = &mut self.market.source_dialog {
            if !self.plugins.busy && draft.editing {
                draft.insert(text);
            }
            return;
        }
        if self.market.focused
            && self.has_plugin_list()
            && self.plugins.preview.is_none()
            && self.market.detail.is_none()
        {
            self.market.search.insert(text, 160);
            self.market.search_changed();
        }
    }

    pub(crate) fn market_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let name = key.key.as_str();
        if event.is_held && matches!(name, "escape" | "enter") {
            return true;
        }
        if self.market.source_dialog.is_some() {
            return self.market_source_key(event, cx);
        }
        if let Some(menu) = self.market.menu {
            match name {
                "up" | "down" | "home" | "end" => self.market.move_menu(menu, name),
                "enter" => self.choose_market_option(menu, self.market.highlight, cx),
                "escape" | "tab" => self.market.menu = None,
                _ => return false,
            }
        } else if name == "escape" {
            if self.plugins.transferring() {
                self.plugins.cancel_transfer();
            } else if self.plugins.preview.is_some() {
                self.plugin_cancel(cx);
            } else if self.plugins.confirm.take().is_none() && !self.market.back() {
                if self.market.focused {
                    self.market.focused = false;
                } else {
                    self.leave_settings_for(None, cx);
                }
            }
        } else if key.modifiers.control && name == "tab" {
            if self.plugins.preview.is_none() && !self.plugins.busy {
                self.switch_plugin_tab(
                    if self.market.tab == Tab::Installed {
                        Tab::Explore
                    } else {
                        Tab::Installed
                    },
                    cx,
                );
            }
        } else if self.plugins.preview.is_some() || self.market.detail.is_some() {
            return false;
        } else if key.modifiers.control && name == "f" && self.has_plugin_list() {
            self.market.focused = true;
            self.market.search.select_all();
        } else if !self.market.focused {
            return false;
        } else if key.modifiers.control {
            match name {
                "a" => self.market.search.select_all(),
                "v" if !event.is_held => self.paste(cx),
                "c" | "x" if self.market.search.selected() => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        self.market.search.selected_text().to_owned(),
                    ));
                    if name == "x" {
                        self.market.search.edit("delete");
                        self.market.search_changed();
                    }
                }
                _ => return false,
            }
        } else if name == "enter" {
            self.market_open_first(cx);
        } else if matches!(
            name,
            "backspace" | "delete" | "home" | "end" | "left" | "right"
        ) {
            self.market.search.edit(name);
            if matches!(name, "backspace" | "delete") {
                self.market.search_changed();
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }
}
#[cfg(test)]
mod tests;

use crate::{
    find::Line,
    plugins::{Action, Item, Manifest, Status, catalog::Candidate},
    settings::mix,
    style::*,
    workspace::Workspace,
};
use gpui::{Div, FontWeight, ScrollHandle, Stateful, div, prelude::*, px, rgb};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Installed,
    Explore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Install,
    Category,
}

#[derive(Default)]
pub(crate) struct Market {
    pub(crate) search: Line,
    pub(crate) focused: bool,
    tab: Tab,
    category: &'static str,
    updates_only: bool,
    menu: Option<Menu>,
    source_dialog: Option<source::SourceDialog>,
    highlight: usize,
    detail: Option<String>,
    pub(crate) management: bool,
    trust_open: bool,
    pending_trust: Option<crate::plugins::trust::Change>,
    assets: media::DetailAssets,
    rollback: Option<(String, String)>,
    page: usize,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
}

impl Market {
    pub(crate) fn open_installed(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn open_explore(&mut self) {
        *self = Self {
            tab: Tab::Explore,
            ..Self::default()
        };
    }

    pub(crate) fn clear_media(&mut self) {
        self.assets = Default::default();
    }
    pub(crate) fn back(&mut self) -> bool {
        self.clear_media();
        self.pending_trust.take().is_some()
            || std::mem::take(&mut self.trust_open)
            || self.rollback.take().is_some()
            || self.detail.take().is_some()
            || self.menu.take().is_some()
    }

    pub(crate) fn search_changed(&mut self) {
        self.page = 0;
        self.list_scroll = ScrollHandle::default();
    }

    pub(crate) fn select(&mut self, id: &str) {
        self.focused = false;
        self.menu = None;
        self.clear_media();
        self.management = false;
        self.detail = Some(id.to_owned());
        self.detail_scroll = ScrollHandle::default();
        self.rollback = None;
    }
}

const CATEGORIES: [(&str, &str, &str, &str); 8] = [
    ("", GRID, "全部分类", "All categories"),
    ("development", CODE, "开发工具", "Development"),
    ("productivity", "Zap", "效率工具", "Productivity"),
    ("appearance", PALETTE, "外观主题", "Appearance"),
    ("system", "Server", "系统集成", "System"),
    ("vcs", BRANCH, "版本控制", "Version control"),
    ("ai", "Bot", "AI 扩展", "AI extensions"),
    ("other", "Package", "其他", "Other"),
];

fn category(m: &Manifest) -> &'static str {
    CATEGORIES[1..]
        .iter()
        .find(|c| c.0 == m.meta.category)
        .map_or("other", |c| c.0)
}

fn card(p: Theme) -> Div {
    col()
        .flex_none()
        .min_w_0()
        .rounded(px(11.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

fn message(body: &str, color: u32, p: Theme) -> Div {
    row()
        .flex_none()
        .items_start()
        .gap(px(8.))
        .p(px(10.))
        .rounded(px(8.))
        .bg(rgb(mix(p.panel, color, 8)))
        .child(icon("Info", 15., color))
        .child(text(body, 12., p.sub).min_w_0().flex_1())
}

fn button(
    button: Stateful<Div>,
    enabled: bool,
    cx: &Context<Workspace>,
    action: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
) -> Stateful<Div> {
    if enabled {
        button.on_click(cx.listener(move |ui, _, _, cx| {
            ui.market.focused = false;
            ui.preedit.clear();
            action(ui, cx);
            cx.notify();
        }))
    } else {
        button.opacity(0.45).cursor_default()
    }
}

/// 下拉菜单里的一行。候选只有一个，鼠标和方向键都改它，所以不另设悬停底色。
fn option_row(id: impl Into<gpui::ElementId>, candidate: bool, p: Theme) -> Stateful<Div> {
    row()
        .id(id)
        .flex_none()
        .h(px(32.))
        .px(px(10.))
        .gap(px(8.))
        .rounded(px(6.))
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .when(candidate, |d| d.bg(rgb(p.active)))
        .active(move |s| s.bg(rgb(p.pressed)))
}

impl Workspace {
    pub(crate) fn plugin_settings(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let gutter = self.settings_gutter();
        let content = (width - 2. * f32::from(gutter)).max(160.);
        let state = &self.plugins;
        let detail = self.market.detail.as_deref();
        let preview = state.preview.as_ref();
        let mut body = col().flex_none().min_w_0().gap(px(12.)).pb(px(28.));
        if !self.workspace_writable() {
            body = body.child(message(
                self.t(
                    "工作区只读，请在可写实例中管理插件。",
                    "Workspace is read-only. Manage plugins in the writable instance.",
                ),
                p.blue,
                p,
            ));
        }
        if let Some(error) = &state.error {
            body = body.child(message(error, p.red, p));
        }
        body = if let Some(m) = preview {
            body.child(self.local_plugin_preview(m, p, cx))
        } else if self.market.trust_open {
            body.child(self.plugin_trust(p, cx))
        } else if let Some(id) = detail {
            body.child(self.market_detail(id, p, content, cx))
        } else {
            body.child(self.market_listing(p, content, cx))
        };
        let nested = detail.is_some() || self.market.trust_open;
        let scroll = if nested {
            &self.market.detail_scroll
        } else {
            &self.market.list_scroll
        };
        let listing = preview.is_none() && !nested;
        let well = col()
            .id(if preview.is_some() {
                "plugins-preview"
            } else if nested {
                "plugins-detail"
            } else {
                "plugins-list"
            })
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .px(gutter)
            .when(preview.is_none(), |d| d.track_scroll(scroll))
            .child(body);
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.settings_heading(
                self.t("插件", "Plugins"),
                self.t(
                    "管理已安装的插件，发现更多扩展。",
                    "Manage plugins and discover extensions.",
                ),
                p,
                cx,
            ))
            .child(self.market_header(p, content, cx))
            .when(listing && self.has_plugin_list(), |d| {
                d.child(self.market_filters(p, content, cx))
            })
            .when(nested && preview.is_none(), |d| {
                d.child(
                    row().px(gutter).pb(px(12.)).child(button(
                        p.button("market-back", "")
                            .child(icon(BACK, 14., p.sub))
                            .child(self.t("返回列表", "Back to list")),
                        true,
                        cx,
                        |ui, _| {
                            ui.plugins.cancel_transfer();
                            ui.market.clear_media();
                            ui.market.detail = None;
                            ui.market.trust_open = false;
                            ui.market.pending_trust = None;
                            ui.market.rollback = None;
                            ui.plugins.confirm = None;
                        },
                    )),
                )
            })
            .child(
                col()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(well)
                    .when(preview.is_none(), |d| d.child(scroll_hint(scroll, p))),
            )
    }
}
