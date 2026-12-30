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
            .when(open || model.cursor == i, |d| d.bg(rgb(p.active)))
            .when(reveal == Some(i), |d| {
                d.child(reveal_target(model.scroll.clone()))
            })
            .child(text(
                "•••",
                11.,
                if model.cursor == i { p.accent } else { p.sub },
            ))
            .when(!open, |d| {
                d.tooltip(p.tip(self.t("更多操作", "More actions")))
            })
            .when(open, |d| {
                d.child(self.menu_actions(model, i, p, reveal, false, cx))
            })
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.pick_plugin_row(i, cx);
            }))
    }

    pub(super) fn menu_actions(
        &self,
        model: &Popup,
        anchor: usize,
        p: Theme,
        reveal: Option<usize>,
        left_align: bool,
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
            .w(px(if choice { 310. } else { 236. }).min(model.scroll.bounds().size.width.max(px(140.))))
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
                        let selected = model.cursor == i;
                        let is_danger = |r: &Row| matches!(&r.pick, Pick::MenuItem(a) if a.danger || destructive(&a.id));
                        let danger = is_danger(r);
                        let separator =
                            danger && i > anchor + 1 && !is_danger(&model.rows[i - 1]);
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
                                ui.pick_plugin_row(i, cx);
                            }))
                    }),
            );
        let height = if choice && !left_align { 40. } else { 24. };
        let target = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(0.), px(height)));
        let anchor_corner = if left_align {
            gpui::Anchor::TopLeft
        } else {
            gpui::Anchor::TopRight
        };
        let attach_corner = if left_align {
            gpui::Anchor::BottomLeft
        } else {
            gpui::Anchor::BottomRight
        };
        let holder = if left_align {
            div().absolute().top_0().left_0()
        } else {
            div().absolute().top_0().right_0()
        };
        holder.child(
            deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Local)
                    .anchor(anchor_corner)
                    .attach(target, attach_corner)
                    .offset(gpui::point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(6),
        )
    }
}
