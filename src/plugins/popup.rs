//! All transient plugin surfaces live in the owning workspace. No nested event loops.
use super::{Item, Panel, Shortcut, Status};
use crate::{settings::Section, style::*, workspace::Workspace};
use gpui::{
    AnyElement, Context, Pixels, Point, ScrollHandle, Size, anchored, deferred, div, prelude::*,
    px, rgb, rgba,
};

enum Pick {
    Command(Shortcut),
    Manage,
    Choice(String, String),
    Cancel,
}
struct Row {
    label: String,
    glyph: &'static str,
    pick: Pick,
}

pub(crate) struct Popup {
    owner: (String, String, Status),
    title: String,
    subtitle: String,
    position: Option<Point<Pixels>>,
    rows: Vec<Row>,
    cursor: usize,
    scroll: ScrollHandle,
}

impl Popup {
    fn new(item: &Item, title: String, position: Option<Point<Pixels>>, rows: Vec<Row>) -> Self {
        Self {
            owner: (
                item.manifest.id.clone(),
                item.manifest.version.clone(),
                item.status.clone(),
            ),
            title,
            subtitle: item.manifest.id.clone(),
            position,
            rows,
            cursor: 0,
            scroll: ScrollHandle::default(),
        }
    }
    fn matches(&self, i: &Item) -> bool {
        i.manifest.id == self.owner.0
            && i.manifest.version == self.owner.1
            && i.status == self.owner.2
    }
    fn select(&mut self, n: usize) {
        if n < self.rows.len() && self.cursor != n {
            self.cursor = n;
            self.scroll.scroll_to_item(n);
        }
    }
}

impl Panel {
    pub(super) fn check_popup(&mut self) {
        if self
            .popup
            .as_ref()
            .is_some_and(|p| !self.items.iter().any(|i| p.matches(i)))
        {
            self.popup = None;
        }
    }
}

impl Workspace {
    pub(crate) fn plugin_choices(
        &mut self,
        id: &str,
        key: &str,
        choices: Vec<(String, String)>,
        selected: &str,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if choices.is_empty()
            || self.plugins.busy
            || self.plugins.preview.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        let Some(item) =
            self.plugins.items.iter().find(|i| {
                i.manifest.id == id && i.enabled && !matches!(i.status, Status::Blocked(_))
            })
        else {
            return;
        };
        let m = &item.manifest;
        let Some(setting) = m.contributes.settings.iter().find(|s| s.key == key) else {
            return;
        };
        let title = m.localized(self.lang(), &format!("setting.{key}"), &setting.title);
        let current = choices.iter().position(|(v, _)| v == selected).unwrap_or(0);
        let rows = choices
            .into_iter()
            .map(|(value, label)| Row {
                label,
                glyph: if value == selected { "Check" } else { "" },
                pick: Pick::Choice(key.into(), value),
            })
            .collect();
        let mut menu = Popup::new(item, title.into(), Some(position), rows);
        menu.select(current);
        self.plugins.popup = Some(menu);
        cx.notify();
    }

    pub(crate) fn open_plugin_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.plugins.busy
            || self.plugins.preview.is_some()
            || self.confirm.is_some()
            || self.plugins.confirm.is_some()
            || self.commands.is_some()
            || self.editor.is_some()
            || !self.workspace_writable()
        {
            return;
        }
        let Some(item) = self
            .plugins
            .items
            .iter()
            .find(|i| i.active() && i.manifest.id == id)
        else {
            return;
        };
        let mut rows = Vec::new();
        for c in &item.manifest.contributes.commands {
            let cmd = item.shortcut(c, self.lang());
            rows.push(Row {
                label: cmd.title.clone(),
                glyph: cmd.glyph,
                pick: Pick::Command(cmd),
            });
        }
        rows.push(Row {
            label: self.t("管理插件", "Manage plugin").into(),
            glyph: GEAR,
            pick: Pick::Manage,
        });
        self.menu = None;
        self.market.focused = false;
        self.plugins.popup = Some(Popup::new(
            item,
            item.manifest.display_name(self.lang()).into(),
            Some(at),
            rows,
        ));
        cx.notify();
    }

    pub(super) fn confirm_plugin_command(
        &mut self,
        cmd: &Shortcut,
        cx: &mut Context<Self>,
    ) -> bool {
        if cmd.confirmed {
            return false;
        }
        let Some(item) = self.plugins.items.iter().find(|i| {
            i.manifest.id == cmd.plugin && i.manifest.version == cmd.version && i.active()
        }) else {
            return false;
        };
        let Some(c) = item
            .manifest
            .contributes
            .commands
            .iter()
            .find(|c| c.id == cmd.command && c.confirm)
        else {
            return false;
        };
        let mut action = item.shortcut(c, self.lang());
        action.confirmed = true;
        let subtitle = format!("{} · {} · {}", action.name, action.plugin, action.title);
        let mut popup = Popup::new(
            item,
            self.t("执行插件命令？", "Run plugin command?").into(),
            None,
            vec![
                Row {
                    label: self.t("取消", "Cancel").into(),
                    glyph: "X",
                    pick: Pick::Cancel,
                },
                Row {
                    label: self.t("确认执行", "Run command").into(),
                    glyph: PLAY,
                    pick: Pick::Command(action),
                },
            ],
        );
        popup.subtitle = subtitle;
        self.plugins.popup = Some(popup);
        cx.notify();
        true
    }

    pub(crate) fn plugin_popup_key(&mut self, key: &str, held: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.plugins.popup else {
            return;
        };
        let n = p.rows.len();
        match key {
            "escape" | "tab" => self.plugins.popup = None,
            "down" => p.select((p.cursor + 1) % n),
            "up" => p.select((p.cursor + n - 1) % n),
            "home" => p.select(0),
            "end" => p.select(n - 1),
            "enter" | "space" if !held => {
                let i = p.cursor;
                self.pick_plugin_row(i, cx);
            }
            _ => return,
        }
        cx.notify();
    }
    fn pick_plugin_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.plugins.check_popup();
        let Some(popup) = self.plugins.popup.take() else {
            return;
        };
        cx.notify();
        if self.plugins.busy || self.confirm.is_some() || self.plugins.preview.is_some() {
            return;
        }
        let Some(row) = popup.rows.into_iter().nth(index) else {
            return;
        };
        match row.pick {
            Pick::Choice(key, value) => self.plugin_action(
                super::Action::SetField(popup.owner.0, key, value.into()),
                cx,
            ),
            Pick::Cancel => {}
            Pick::Command(cmd) => self.invoke_plugin(cmd, cx),
            Pick::Manage => {
                self.section = Section::Plugins;
                if !self.on_plugin_page() {
                    self.open_settings(cx);
                }
                self.market.open_installed();
                self.market.select(&popup.owner.0);
            }
        }
    }

    pub(crate) fn plugin_popup(
        &self,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.plugins.popup.as_ref()?;
        let dialog = model.position.is_none();
        let menu = p
            .floating_menu("plugin-popup")
            .w((size.width - px(20.)).min(px(if dialog { 380. } else { 274. })))
            .max_h(size.height - px(20.))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                ui.plugins.popup = None;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                col()
                    .px(px(10.))
                    .py(px(7.))
                    .gap(px(3.))
                    .flex_none()
                    .child(text(&model.title, 13., p.text).truncate())
                    .child(text(&model.subtitle, 11.5, p.sub).line_clamp(if dialog {
                        4
                    } else {
                        1
                    })),
            )
            .child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.menu_separator()))
            .child(
                col()
                    .id("plugin-popup-list")
                    .min_h_0()
                    .max_h((size.height - px(126.)).min(px(410.)))
                    .track_scroll(&model.scroll)
                    .overflow_y_scroll()
                    .children(model.rows.iter().enumerate().map(|(i, r)| {
                        let current = i == model.cursor;
                        row()
                            .id(("plugin-choice", i))
                            .flex_none()
                            .h(px(32.))
                            .rounded(px(6.))
                            .px(px(9.))
                            .gap(px(8.))
                            .cursor_pointer()
                            .when(current, |d| d.bg(rgb(p.active)))
                            .on_mouse_move(cx.listener(move |ui, _, _, cx| {
                                if let Some(p) = &mut ui.plugins.popup
                                    && p.cursor != i
                                {
                                    p.cursor = i;
                                    cx.notify();
                                }
                            }))
                            .when_else(
                                r.glyph.is_empty(),
                                |row| row.child(div().size(px(15.)).flex_none()),
                                |row| row.child(p.home(r.glyph, 15., p.sub)),
                            )
                            .child(
                                text(&r.label, 12.5, if current { p.accent } else { p.text })
                                    .min_w_0()
                                    .truncate(),
                            )
                            .tooltip(p.tip(r.label.clone()))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.pick_plugin_row(i, cx);
                            }))
                    })),
            );
        let backdrop = div().absolute().inset_0().occlude();
        let layer = if let Some(at) = model.position {
            backdrop.child(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
        } else {
            backdrop
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000060))
                .child(menu)
        };
        Some(deferred(layer).with_priority(4).into_any_element())
    }
}
