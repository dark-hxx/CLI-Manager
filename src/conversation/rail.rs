//! 右侧的提问刻度与输入框上方的任务清单。
//! 一条刻度是一轮，读到的那条加深加长；移上来浮出提问清单，点刻度或清单跳到那一轮。
use super::{View, message::clock};
use crate::{
    cli::{
        log::{Body, State, Task},
        picture::without,
    },
    settings::mix,
    style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, ListOffset, div, prelude::*, px, relative, rgb};

const TICK: f32 = 8.;
const ROW: f32 = 30.;

/// 刻度放不下时一条代表几轮，返回各刻度的第一轮。
fn buckets(count: usize, ticks: usize) -> Vec<usize> {
    let ticks = ticks.max(1).min(count);
    (0..ticks).map(|i| i * count / ticks).collect()
}

fn single_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}

impl Workspace {
    pub(super) fn chat_reveal(&mut self, id: u64, row: usize, cx: &mut Context<Self>) {
        if let Some(view) = self.chat_mut(id) {
            view.list.pause_following_tail();
            view.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            view.rail = None;
            cx.notify();
        }
    }

    pub(super) fn chat_rail(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let snapshot = view.snapshot.as_ref()?;
        let rounds = &snapshot.rounds;
        if rounds.len() < 2 {
            return None;
        }
        let height = f32::from(view.list.viewport_bounds().size.height);
        let last = rounds.len() - 1;
        let current =
            if view.list.is_following_tail() || view.list.is_scrolled_to_end() == Some(true) {
                last
            } else {
                let top = view.list.logical_scroll_top().item_ix;
                rounds
                    .partition_point(|round| round.row <= top)
                    .saturating_sub(1)
            };
        let starts = buckets(rounds.len(), (height * 0.6 / TICK) as usize);
        let ticks = starts.iter().enumerate().map(|(i, &start)| {
            let end = starts.get(i + 1).copied().unwrap_or(rounds.len());
            let active = (start..end).contains(&current);
            let lit = view.rail.is_some_and(|at| (start..end).contains(&at));
            let target = if active { current } else { start };
            let row_index = rounds[target].row;
            row()
                .id(("chat-tick", i))
                .w(px(24.))
                .h(px(TICK))
                .justify_end()
                .cursor_pointer()
                .child(
                    div()
                        .h(px(2.))
                        .w(px(if active || lit { 15. } else { 9. }))
                        .rounded_full()
                        .bg(rgb(mix(
                            p.bg,
                            p.text,
                            match (active, lit) {
                                (true, _) => 80,
                                (false, true) => 55,
                                (false, false) => 24,
                            },
                        ))),
                )
                .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                    if *over && let Some(view) = ui.chat_mut(id) {
                        view.rail = Some(target);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |ui, _, _, cx| ui.chat_reveal(id, row_index, cx)))
        });
        let list = view.rail.map(|hovered| {
            let rows = rounds.iter().enumerate().map(|(i, round)| {
                let item = snapshot.item(round.item);
                let label = match item.map(|item| &item.body) {
                    Some(Body::Prompt { text, pictures, .. }) => {
                        let text = without(text, pictures);
                        let text = single_line(&view.composer.caption(&text, self.picture_word()));
                        if text.is_empty() && !pictures.is_empty() {
                            self.t("图片", "Image").to_owned()
                        } else {
                            text
                        }
                    }
                    _ => String::new(),
                };
                let target = round.row;
                row()
                    .id(("chat-round", i))
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .h(px(ROW))
                    .gap(px(12.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(i == hovered, |el| el.bg(rgb(mix(p.panel, p.text, 7))))
                    .child(
                        text(label, 12.5, if i == current { p.text } else { p.sub })
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(i == current, |el| el.font_weight(FontWeight::MEDIUM)),
                    )
                    .child(text(clock(item.and_then(|item| item.at)), 11., p.muted).flex_none())
                    .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                        if *over && let Some(view) = ui.chat_mut(id) {
                            view.rail = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.chat_reveal(id, target, cx)))
            });
            p.floating_menu(("chat-rounds", id))
                .w(px(300.))
                .max_h(px((height * 0.6).clamp(120., 460.)))
                .overflow_y_scroll()
                .track_scroll(&view.rail_scroll)
                .children(rows)
        });
        Some(
            row()
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(super::view::TRACK + 3.))
                .child(
                    // 清单与刻度同属一个悬停区域，移过去时不会收起。
                    row()
                        .id(("chat-rail", id))
                        .children(list)
                        .child(col().children(ticks))
                        .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                            if !*over
                                && let Some(view) = ui.chat_mut(id)
                                && view.rail.take().is_some()
                            {
                                cx.notify();
                            }
                        })),
                ),
        )
    }

    /// CLI 自己列的清单做到了哪一项。
    pub(super) fn chat_dock(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let tasks = &view.snapshot.as_ref()?.tasks;
        if tasks.is_empty() {
            return None;
        }
        let done = tasks.iter().filter(|t| t.state == State::Done).count();
        if self.chat_options().auto_hide_done_tasks && done == tasks.len() && !view.working {
            return None;
        }
        let current = tasks
            .iter()
            .find(|t| t.state == State::Active)
            .or_else(|| tasks.iter().find(|t| t.state == State::Waiting));
        let open = view.dock;
        let entry = |task: &Task| {
            let (glyph, ink) = match task.state {
                State::Done => (Some(CHECK), p.green),
                State::Active => (Some(CHEVRON), p.accent),
                State::Waiting => (None, p.muted),
            };
            row()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(px(8.))
                .child(
                    row()
                        .size(px(16.))
                        .mt(px(1.))
                        .flex_none()
                        .justify_center()
                        .map(|el| match glyph {
                            Some(glyph) => el.child(icon(glyph, 12., ink)),
                            None => el.child(
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(p.muted)),
                            ),
                        }),
                )
                .child(
                    text(
                        task.text.clone(),
                        12.,
                        match task.state {
                            State::Active => p.text,
                            State::Waiting => p.sub,
                            State::Done => p.muted,
                        },
                    )
                    .flex_1()
                    .min_w_0()
                    .line_height(gpui::rems(18. / 16.))
                    .whitespace_normal()
                    .when(task.state == State::Done, |el| el.line_through()),
                )
        };
        Some(
            col()
                .w_full()
                .min_w_0()
                .mb(px(7.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .overflow_hidden()
                .child(
                    row()
                        .id(("chat-dock", id))
                        .w_full()
                        .min_w_0()
                        .h(px(30.))
                        .px(px(11.))
                        .gap(px(9.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 4))))
                        .child(icon("ClipboardList", 13., p.accent))
                        .child(
                            text(
                                format!("{} {done}/{}", self.t("任务", "Tasks"), tasks.len()),
                                12.,
                                p.text,
                            )
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(56.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(mix(p.panel, p.text, 12)))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(done as f32 / tasks.len() as f32))
                                        .rounded_full()
                                        .bg(rgb(p.accent)),
                                ),
                        )
                        .child(
                            text(
                                current.map_or(String::new(), |t| t.text.clone()),
                                12.,
                                p.sub,
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                        .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(view) = ui.chat_mut(id) {
                                view.dock = !view.dock;
                                cx.notify();
                            }
                        })),
                )
                .when(open, |el| {
                    el.child(
                        col()
                            .id(("chat-dock-list", id))
                            .max_h(px(190.))
                            .overflow_y_scroll()
                            .px(px(11.))
                            .pb(px(8.))
                            .gap(px(4.))
                            .children(tasks.iter().map(entry)),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_share_the_rounds_evenly() {
        assert_eq!(buckets(3, 60), [0, 1, 2]);
        assert_eq!(buckets(10, 4), [0, 2, 5, 7]);
        assert_eq!(buckets(5, 0), [0]);
        assert!(buckets(0, 4).is_empty());
    }

    #[test]
    fn a_round_label_is_one_short_line() {
        assert_eq!(single_line(" 一\n\n二\t三 "), "一 二 三");
        assert_eq!(single_line(&"字".repeat(500)).chars().count(), 160);
    }
}
