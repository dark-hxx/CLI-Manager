//! Flat, host-rendered cards. The sidecar can group validated fields and actions,
//! but cannot control styling, hit targets, confirmation, or keyboard handling.
use super::{Control, Pick, Popup, Row, Workspace, panel::qr_view};
use crate::{
    plugins::services::{Dashboard, Section, Side},
    style::*,
};
use gpui::{
    AnyElement, Context, Div, Pixels, ScrollHandle, Size, canvas, deferred, div, prelude::*, px,
    relative, rgb, rgba,
};
use std::cell::Cell;

pub(super) struct Board {
    sections: Vec<Section>,
    reveal: Cell<Option<usize>>,
}

impl Row {
    fn item(&self) -> Option<&str> {
        match &self.pick {
            Pick::Panel(a) => Some(&a.id),
            Pick::More(actions) => actions.first().map(|a| a.id.as_str()),
            Pick::Option { id, .. }
            | Pick::Field(
                Control::Choice { id, .. }
                | Control::Toggle { id, .. }
                | Control::Input { id, .. }
                | Control::Path { id, .. },
            ) => Some(id),
            _ => None,
        }
    }
}

impl Board {
    pub(super) fn reveal(&self, i: usize) {
        self.reveal.set(Some(i))
    }

    fn column(&self, rows: &[Row], side: Side) -> Option<usize> {
        rows.iter().position(|r| {
            r.item().is_some_and(|id| {
                self.sections
                    .iter()
                    .any(|s| s.side == side && s.items.iter().any(|item| item == id))
            })
        })
    }
}

/// Pull the original validated actions into one keyboard target. Opening it
/// expands the same actions; no synthetic id can reach the plugin.
fn take_menu(rows: &mut Vec<Row>, ids: &[String]) -> Option<Row> {
    let mut actions = Vec::with_capacity(ids.len());
    for id in ids {
        let index = rows.iter().position(|r| r.item() == Some(id))?;
        let Pick::Panel(action) = rows.remove(index).pick else {
            return None;
        };
        actions.push(action);
    }
    Some(Row {
        pick: Pick::More(actions),
        glyph: "",
        label: String::new(),
    })
}

impl Popup {
    pub(super) fn set_dashboard(&mut self, mut layout: Dashboard) -> Option<()> {
        layout.sections.sort_by_key(|s| s.side == Side::Right);
        // Arrange keyboard traversal to follow the same order as the cards.
        let mut ordered = Vec::with_capacity(self.rows.len());
        for section in &layout.sections {
            if let Some(d) = &section.details {
                if !d.menu.is_empty() {
                    ordered.push(take_menu(&mut self.rows, &d.menu)?);
                }
                for id in d.rows.iter().filter_map(|r| r.action.as_ref()) {
                    ordered.push(take_menu(&mut self.rows, std::slice::from_ref(id))?);
                }
            }
            for id in &section.items {
                if let Some(i) = self.rows.iter().position(|r| r.item() == Some(id.as_str())) {
                    ordered.push(self.rows.remove(i));
                }
            }
        }
        if self.rows.len() != 1 || !matches!(self.rows[0].pick, Pick::Close) {
            return None;
        }
        ordered.append(&mut self.rows);
        self.rows = ordered;
        self.cursor = self
            .rows
            .iter()
            .position(|r| !matches!(r.pick, Pick::More(_) | Pick::Close))
            .unwrap_or(0);
        self.dashboard = Some(Board {
            sections: layout.sections,
            reveal: Default::default(),
        });
        Some(())
    }

    pub(super) fn switch_column(&mut self, right: bool) {
        let side = if right { Side::Right } else { Side::Left };
        if let Some(index) = self
            .dashboard
            .as_ref()
            .and_then(|board| board.column(&self.rows, side))
        {
            self.select(index, false);
        }
    }
}

// ScrollHandle::scroll_to_item works for direct children only. A keyboard
// target can be several levels down inside a wrapping strip of buttons.
fn reveal_target(scroll: ScrollHandle) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let clip = scroll.bounds();
            let dy = if bounds.top() < clip.top() {
                clip.top() - bounds.top() + px(8.)
            } else if bounds.bottom() > clip.bottom() {
                clip.bottom() - bounds.bottom() - px(8.)
            } else {
                return;
            };
            let mut offset = scroll.offset();
            offset.y += dy;
            scroll.set_offset(offset);
            window.on_next_frame(|window, _| window.refresh());
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

impl Workspace {
    pub(super) fn plugin_dashboard(
        &self,
        model: &Popup,
        board: &Board,
        confirmation: Option<&Popup>,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let width = (size.width - px(30.)).max(px(120.)).min(px(978.));
        let dual = width >= px(760.)
            && [Side::Left, Side::Right]
                .iter()
                .all(|side| board.sections.iter().any(|s| s.side == *side));
        let close = model.rows.len() - 1;
        let header = row()
            .flex_none()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .child(
                row()
                    .flex_none()
                    .size(px(36.))
                    .justify_center()
                    .rounded(px(10.))
                    .bg(rgb(p.active))
                    .child(p.home("Puzzle", 19., p.accent)),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        text(
                            model.progress.as_deref().unwrap_or(&model.title),
                            16.,
                            p.text,
                        )
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate(),
                    )
                    .when_some(
                        model.panel.as_ref().filter(|info| !info.body.is_empty()),
                        |c, info| {
                            c.child(
                                text(&info.body, 12., p.sub)
                                    .line_height(px(17.))
                                    .line_clamp(2),
                            )
                        },
                    ),
            )
            .child(
                p.icon_button("dashboard-close", CROSS)
                    .when(model.cursor == close, |d| d.bg(rgb(p.active)))
                    .tooltip(p.tip(self.t("关闭 (Esc)", "Close (Esc)")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.pick_plugin_row(close, cx)
                    })),
            );
        let reveal = board.reveal.take();
        let cards = |side: Side| {
            col()
                .min_w_0()
                .gap(px(10.))
                .when_else(dual, |c| c.flex_1(), |c| c.w_full().flex_none())
                .children(
                    board
                        .sections
                        .iter()
                        .filter(|s| s.side == side)
                        .enumerate()
                        .map(|(index, s)| self.dashboard_section(model, s, index, p, reveal, cx)),
                )
        };
        let content = if dual { row().items_start() } else { col() };
        let scroll = col()
            .id("plugin-dashboard-body")
            .min_h_0()
            .max_h((size.height - px(129.)).max(px(54.)).min(px(720.)))
            .track_scroll(&model.scroll)
            .when(model.live.busy || model.progress.is_some(), |d| {
                d.opacity(0.68)
            })
            .overflow_y_scroll()
            .child(
                content
                    .w_full()
                    .flex_none()
                    .px(px(14.))
                    .pb(px(14.))
                    .pt(px(4.))
                    .gap(px(10.))
                    .children(
                        [Side::Left, Side::Right]
                            .into_iter()
                            .filter(|side| board.sections.iter().any(|s| s.side == *side))
                            .map(cards),
                    ),
            );
        let dialog = p
            .floating_menu("plugin-dashboard")
            .w(width)
            .max_h(size.height - px(20.))
            .p_0()
            .rounded(px(14.))
            .child(header)
            .child(scroll)
            .child(scroll_hint(&model.scroll, p))
            .when(confirmation.is_none(), |dialog| {
                dialog
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if ui
                            .plugins
                            .popup
                            .as_mut()
                            .is_some_and(Popup::dismiss_dropdown)
                        {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        if let Some(p) = &mut ui.plugins.popup {
                            p.dismiss_dropdown();
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
            });
        deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000060))
                .child(dialog)
                .when_some(confirmation, |d, prompt| {
                    d.child(self.inline_confirmation(prompt, p, size, cx))
                }),
        )
        .with_priority(4)
        .into_any_element()
    }

    // Consent is a short modal over the same surface, never a replacement menu.
    fn inline_confirmation(
        &self,
        prompt: &Popup,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(picker) = self.project_picker(prompt, p, size, cx) {
            return picker;
        }
        let buttons = row().flex_none().justify_end().gap(px(10.)).children(
            prompt.rows.iter().enumerate().map(|(index, action)| {
                let cancel = matches!(action.pick, Pick::Cancel);
                let label = if cancel {
                    self.t("取消", "Cancel")
                } else {
                    &action.label
                };
                p.button(("inline-confirm", index), "")
                    .px(px(15.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .when(!cancel, |d| d.bg(rgb(p.active)))
                    .when(prompt.cursor == index, |d| d.border_color(rgb(p.accent)))
                    .child(text(label, 13., if cancel { p.text } else { p.accent }))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.pick_plugin_row(index, cx);
                    }))
            }),
        );
        let modal = p
            .floating_menu("inline-consent")
            .w((size.width - px(48.)).min(px(510.)))
            .rounded(px(14.))
            .p(px(18.))
            .gap(px(14.))
            .child(text(&prompt.title, 16., p.text).font_weight(gpui::FontWeight::SEMIBOLD))
            .child(
                div()
                    .id("inline-consent-detail")
                    .track_scroll(&prompt.scroll)
                    .max_h((size.height - px(195.)).min(px(340.)).max(px(60.)))
                    .overflow_y_scroll()
                    .child(
                        text(&prompt.subtitle, 13., p.text)
                            .line_height(px(21.))
                            .whitespace_normal(),
                    ),
            )
            .child(scroll_hint(&prompt.scroll, p))
            .child(buttons)
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                cx.stop_propagation();
                ui.pick_plugin_row(0, cx);
            }));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000080))
            .child(modal)
    }

    fn more_button(
        &self,
        model: &Popup,
        i: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        row()
            .id(("panel-more", i))
            .relative()
            .flex_none()
            .w(px(30.))
            .h(px(24.))
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .when(model.cursor == i, |d| d.bg(rgb(p.active)))
            .when(reveal == Some(i), |d| {
                d.child(reveal_target(model.scroll.clone()))
            })
            .child(text(
                "•••",
                11.,
                if model.cursor == i { p.accent } else { p.sub },
            ))
            .tooltip(p.tip(self.t("更多操作", "More actions")))
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.pick_plugin_row(i, cx);
            }))
    }

    fn menu_actions(
        &self,
        model: &Popup,
        anchor: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        col()
            .flex_none()
            .w_full()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(rgb(p.raised))
            .children(
                model
                    .rows
                    .iter()
                    .enumerate()
                    .skip(anchor + 1)
                    .take_while(|(_, r)| matches!(r.pick, Pick::MenuItem(_)))
                    .map(|(i, r)| {
                        let selected = model.cursor == i;
                        row()
                            .id(("panel-action", i))
                            .relative()
                            .w_full()
                            .h(px(30.))
                            .px(px(9.))
                            .cursor_pointer()
                            .rounded(px(5.))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .when(selected, |d| d.bg(rgb(p.active)))
                            .when(reveal == Some(i), |d| {
                                d.child(reveal_target(model.scroll.clone()))
                            })
                            .child(
                                text(&r.label, 12.5, if selected { p.accent } else { p.text })
                                    .min_w_0()
                                    .truncate(),
                            )
                            .tooltip(p.tip(r.label.clone()))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.pick_plugin_row(i, cx);
                            }))
                    }),
            )
    }

    fn dashboard_summary(
        &self,
        model: &Popup,
        section: &Section,
        section_index: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        let remaining = section.qr.then(|| model.live.remaining()).flatten();
        let details = section.details.as_ref();
        let menu_at = |id: &String| {
            model
                .rows
                .iter()
                .position(|r| matches!(r.pick, Pick::More(_)) && r.item() == Some(id.as_str()))
        };
        let menu = details.and_then(|d| d.menu.first()).and_then(menu_at);
        let open = |i: &usize| {
            model
                .rows
                .get(*i + 1)
                .is_some_and(|r| matches!(r.pick, Pick::MenuItem(_)))
        };
        let mut card = col()
            .flex_none()
            .min_w_0()
            .border_1()
            .border_color(p.menu_border())
            .rounded(px(11.))
            .p(px(13.))
            .gap(px(9.))
            .bg(rgb(p.panel))
            .child(
                row()
                    .gap(px(8.))
                    .flex_none()
                    .child(div().w(px(3.)).h(px(13.)).rounded_full().bg(rgb(
                        if section.side == Side::Left {
                            p.accent
                        } else {
                            p.blue
                        },
                    )))
                    .child(
                        text(&section.title, 13.5, p.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when_some(menu, |d, i| {
                        d.child(self.more_button(model, i, p, reveal, cx))
                    })
                    .when_some(remaining, |d, s| {
                        d.child(if s == 0 {
                            text(self.t("已过期", "Expired"), 12., p.red)
                        } else {
                            text(format!("{:02}:{:02}", s / 60, s % 60), 12., p.accent)
                        })
                    }),
            );
        if let Some(i) = menu.filter(open) {
            card = card.child(self.menu_actions(model, i, p, reveal, cx));
        }
        if let Some(details) = details {
            if details.project
                && let Some(project) = self.project()
            {
                card = card.child(
                    row()
                        .gap(px(10.))
                        .justify_between()
                        .child(text(self.t("当前项目", "Current project"), 12.5, p.sub).flex_none())
                        .child(text(&project.name, 13., p.text).min_w_0().truncate()),
                );
            }
            for (n, info) in details.rows.iter().enumerate() {
                let anchor = info.action.as_ref().and_then(menu_at);
                let value = info.value.clone();
                let key = format!(
                    "panel-info-{}-{section_index}-{n}",
                    section.side == Side::Left
                );
                let line = row()
                    .flex_none()
                    .min_w_0()
                    .gap(px(8.))
                    .min_h(px(24.))
                    .child(
                        text(&info.label, 12.5, p.sub)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .id(format!("{key}-label"))
                            .tooltip(p.tip(info.label.clone())),
                    )
                    .child(
                        text(&value, 12.5, p.text)
                            .min_w_0()
                            .max_w(relative(0.68))
                            .truncate()
                            .id(format!("{key}-value"))
                            .tooltip(p.tip(value.clone())),
                    )
                    .when_some(anchor, |d, i| {
                        d.child(self.more_button(model, i, p, reveal, cx))
                    })
                    .when(info.copy, |d| {
                        d.child(
                            p.icon_button(key, "Copy")
                                .tooltip(p.tip(self.t("复制", "Copy")))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    cx.stop_propagation();
                                    if !ui.plugins.busy
                                        && ui.plugins.popup.as_ref().is_some_and(|p| {
                                            p.dashboard.is_some() && !p.live.busy && !p.live.picking
                                        })
                                    {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            value.clone(),
                                        ));
                                        ui.show(ui.t("已复制", "Copied"), cx);
                                    }
                                })),
                        )
                    });
                card = card.child(line);
                if let Some(i) = anchor.filter(open) {
                    card = card.child(self.menu_actions(model, i, p, reveal, cx));
                }
            }
        }
        card
    }

    fn dashboard_section(
        &self,
        model: &Popup,
        section: &Section,
        section_index: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> Div {
        let mut card = self.dashboard_summary(model, section, section_index, p, reveal, cx);
        let remaining = section.qr.then(|| model.live.remaining()).flatten();
        let details = section.details.as_ref();
        if !section.body.is_empty() || section.qr {
            let code = model
                .panel
                .as_ref()
                .and_then(|content| content.code.clone())
                .filter(|_| section.qr && remaining != Some(0));
            card = card.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .gap(px(12.))
                    .when_some(code, |d, code| d.child(qr_view(code, 166.)))
                    .when(!section.body.is_empty(), |d| {
                        d.child(
                            text(&section.body, 12.5, p.sub)
                                .line_height(px(19.))
                                .flex_grow(1.)
                                .flex_basis(px(125.))
                                .min_w_0()
                                .whitespace_normal(),
                        )
                    }),
            );
        }
        let mut rows = model
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                !matches!(r.pick, Pick::More(_))
                    && r.item()
                        .is_some_and(|id| section.items.iter().any(|item| item == id))
            })
            .peekable();
        if rows.peek().is_some() {
            card = card.child(row().flex_none().flex_wrap().w_full().gap(px(6.)).children(
                rows.map(|(index, r)| {
                    let entry = div()
                        .relative()
                        .flex_none()
                        .max_w(relative(1.))
                        .when(reveal == Some(index), |d| {
                            d.child(reveal_target(model.scroll.clone()))
                        });
                    if let Pick::Field(control) = &r.pick {
                        return entry
                            .w_full()
                            .child(self.live_field(model, index, control, p, cx));
                    }
                    let selected = model.cursor == index;
                    let primary = details
                        .and_then(|d| d.primary.as_deref())
                        .is_some_and(|id| Some(id) == r.item() && matches!(r.pick, Pick::Panel(_)));
                    let option = matches!(r.pick, Pick::Option { .. });
                    let long = option
                        || r.label
                            .chars()
                            .map(|c| if c.is_ascii() { 1 } else { 2 })
                            .sum::<usize>()
                            > 29;
                    let button = p
                        .button(("dashboard-item", index), "")
                        .max_w(relative(1.))
                        .h(px(30.))
                        .rounded(px(7.))
                        .when(long, |d| d.w_full().justify_start())
                        .when(primary, |d| d.bg(rgb(p.active)))
                        .when(selected, |d| {
                            d.bg(rgb(p.active)).border_color(rgb(p.accent))
                        })
                        .when(
                            !r.glyph.is_empty() && !matches!(r.pick, Pick::Panel(_)),
                            |d| d.child(icon(r.glyph, 13., p.accent)),
                        )
                        .child(
                            text(
                                &r.label,
                                12.,
                                if selected || primary {
                                    p.accent
                                } else {
                                    p.text
                                },
                            )
                            .truncate()
                            .min_w_0(),
                        )
                        .tooltip(p.tip(r.label.clone()))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.pick_plugin_row(index, cx);
                        }));
                    entry.when(long, |d| d.w_full()).child(button)
                }),
            ));
        }
        card
    }
}
