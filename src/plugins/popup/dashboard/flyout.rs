//! Transient card menus share one keyboard scope and never participate in card layout.
use super::*;

impl Popup {
    pub(super) fn menu_items(&self) -> Option<std::ops::Range<usize>> {
        self.dashboard.as_ref()?;
        let start = self
            .rows
            .iter()
            .position(|r| matches!(r.pick, Pick::MenuItem(_) | Pick::Option { .. }))?;
        let count = self.rows[start..]
            .iter()
            .take_while(|r| matches!(r.pick, Pick::MenuItem(_) | Pick::Option { .. }))
            .count();
        Some(start..start + count)
    }

    pub(in crate::plugins::popup) fn navigate_more(&mut self, key: &str) -> bool {
        let Some(range) = self.menu_items() else {
            return false;
        };
        let offset = self.cursor.saturating_sub(range.start);
        let next = match key {
            "up" => range.start + (offset + range.len() - 1) % range.len(),
            "down" => range.start + (offset + 1) % range.len(),
            "home" => range.start,
            "end" => range.end - 1,
            "tab" | "left" | "right" => return self.dismiss_dropdown(),
            _ => return false,
        };
        self.select(next, false);
        true
    }
}

impl Workspace {
    pub(super) fn card_menu_trigger(
        &self,
        model: &Popup,
        i: usize,
        in_footer: bool,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = model
            .rows
            .get(i + 1)
            .is_some_and(|r| matches!(r.pick, Pick::MenuItem(_)));
        let focused = model.keyboard_nav && model.cursor == i;
        let tip = match &model.rows[i].pick {
            Pick::More(actions) if !actions.is_empty() => actions
                .iter()
                .map(|a| a.label.as_str())
                .collect::<Vec<_>>()
                .join(" · "),
            _ => self.t("更多操作", "More actions").to_owned(),
        };
        let trigger = if in_footer {
            p.button(("panel-card-more", i), "")
                .h(px(32.))
                .px(px(12.))
                .gap(px(5.))
                .rounded(px(7.))
                .when(open, |d| d.bg(rgb(p.active)))
                .when(focused, |d| d.border_1().border_color(rgb(p.accent)))
                .child(text(
                    self.t("更多", "More"),
                    12.5,
                    if open || focused { p.accent } else { p.text },
                ))
                .child(icon(
                    if open { "ChevronUp" } else { DOWN },
                    13.,
                    if open || focused { p.accent } else { p.sub },
                ))
        } else {
            row()
                .id(("panel-card-more", i))
                .flex_none()
                .h(px(26.))
                .px(px(8.))
                .gap(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(rgb(p.hover)))
                .when(open || focused, |d| d.bg(rgb(p.active)))
                .child(text(
                    self.t("更多", "More"),
                    12.,
                    if open || focused { p.accent } else { p.sub },
                ))
                .child(icon(
                    if open { "ChevronUp" } else { DOWN },
                    12.,
                    if open || focused { p.accent } else { p.sub },
                ))
        };
        div()
            .relative()
            .flex_none()
            .when(reveal == Some(i), |d| {
                d.child(reveal_target(model.scroll.clone()))
            })
            .child(
                trigger
                    .when(!open, |d| d.tooltip(p.tip(tip)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(i, cx);
                    })),
            )
            .when(open, |d| {
                d.child(self.menu_actions(model, i, in_footer, p, reveal, cx))
            })
    }

    pub(super) fn more_button(
        &self,
        model: &Popup,
        i: usize,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = model
            .rows
            .get(i + 1)
            .is_some_and(|r| matches!(r.pick, Pick::MenuItem(_) | Pick::Option { .. }));
        let focused = model.keyboard_nav && model.cursor == i;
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
            .when(open || focused, |d| d.bg(rgb(p.active)))
            .when(reveal == Some(i), |d| {
                d.child(reveal_target(model.scroll.clone()))
            })
            .child(text(
                "•••",
                11.,
                if focused { p.accent } else { p.sub },
            ))
            .when(!open, |d| {
                d.tooltip(p.tip(self.t("更多操作", "More actions")))
            })
            .when(open, |d| {
                d.child(self.menu_actions(model, i, false, p, reveal, cx))
            })
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.click_plugin_row(i, cx);
            }))
    }

    pub(super) fn menu_actions(
        &self,
        model: &Popup,
        anchor: usize,
        align_left: bool,
        p: Theme,
        reveal: Option<usize>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let scroll = &model
            .dashboard
            .as_ref()
            .expect("dashboard menu")
            .menu_scroll;
        let choice = matches!(
            &model.rows[anchor].pick,
            Pick::Field(Control::Choice { .. })
        );
        let menu = p.floating_menu(("panel-actions", anchor))
            .w(px(if choice { 310. } else { 224. }).min(model.scroll.bounds().size.width.max(px(140.))))
            .max_h(px(340.).min(model.scroll.bounds().size.height + px(62.)))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(8.))
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .children(
                model
                    .rows
                    .iter()
                    .enumerate()
                    .skip(anchor + 1)
                    .take_while(|(_, r)| matches!(r.pick, Pick::MenuItem(_) | Pick::Option { .. }))
                    .map(|(i, r)| {
                        let selected = model.keyboard_nav && model.cursor == i;
                        let danger = matches!(&r.pick, Pick::MenuItem(a) if is_danger_drawer_action(&a.id));
                        let separator = danger && i > anchor + 1 &&
                            !matches!(&model.rows[i - 1].pick, Pick::MenuItem(a) if is_danger_drawer_action(&a.id));
                        row()
                            .id(("panel-action", i))
                            .relative()
                            .flex_none()
                            .w_full()
                            .h(px(30.))
                            .px(px(9.))
                            .cursor_pointer()
                            .rounded(px(5.))
                            .hover(move |d| d.bg(rgb(p.hover)))
                            .when(selected, |d| {
                                if danger {
                                    d.bg(rgb(crate::settings::mix(p.panel, p.red, 12)))
                                } else {
                                    d.bg(rgb(p.active))
                                }
                            })
                            .when(separator, |d| d.mt(px(6.)).child(
                                div().absolute().top(px(-4.)).left_0().right_0().h(px(1.)).bg(p.menu_separator())
                            ))
                            .when(reveal == Some(i), |d| {
                                d.child(reveal_target(scroll.clone()))
                            })
                            .when(choice, |d| d.gap(px(6.)).child(
                                div().w(px(14.)).flex_none().when(!r.glyph.is_empty(), |c| c.child(icon(CHECK, 14., p.accent)))
                            ).tooltip(p.tip(r.label.clone())))
                            .child(
                                text(&r.label, 12.5, if danger { p.red } else if selected { p.accent } else { p.text })
                                    .min_w_0()
                                    .truncate(),
                            )
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.click_plugin_row(i, cx);
                            }))
                    }),
            );
        let height = if choice {
            40.
        } else if align_left {
            32.
        } else {
            24.
        };
        let target = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(0.), px(height)));
        let wrapper = if align_left {
            div().absolute().top_0().left_0()
        } else {
            div().absolute().top_0().right_0()
        };
        wrapper.child(
            deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Local)
                    .anchor(if align_left {
                        gpui::Anchor::TopLeft
                    } else {
                        gpui::Anchor::TopRight
                    })
                    .attach(
                        target,
                        if align_left {
                            gpui::Anchor::BottomLeft
                        } else {
                            gpui::Anchor::BottomRight
                        },
                    )
                    .offset(gpui::point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(6),
        )
    }
}
