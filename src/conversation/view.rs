//! 对话视图的界面：时间线、CLI 的提问、运行状态与输入卡片。
use super::{
    QueueAction, View,
    feed::Snapshot,
    message::bubble,
    record::{Body, Progress, model_label},
    timeline::{self, Row, Shape},
};
use crate::{files::FileDrag, model::Tool, settings::mix, style::*, workspace::Workspace};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, ElementId, ExternalPaths, FollowMode,
    FontWeight, Stateful, Transformation, div, list, percentage, prelude::*, px, relative, rgb,
};
use std::{ops::Range, sync::Arc, time::Duration};

const COLUMN: f32 = 860.;
/// 两侧留白，右侧的提问刻度也落在里面。
const SIDE: f32 = 26.;
/// 列表右侧滚动条的宽度。下方的卡片同样让出，左右边缘才对得齐。
pub(super) const TRACK: f32 = 8.;

pub(super) fn spinner(id: impl Into<ElementId>, size: f32, color: u32) -> AnyElement {
    icon("LoaderCircle", size, color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1000))
                .repeat()
                .with_max_fps(20.),
            |svg, turn| svg.with_transformation(Transformation::rotate(percentage(turn))),
        )
        .into_any_element()
}

/// 两份快照里这一行的内容是否同一份。
pub(super) fn unchanged(old: &Snapshot, new: &Snapshot, shape: &Shape) -> bool {
    let same = |range: Range<usize>| {
        old.items
            .get(range.clone())
            .zip(new.items.get(range))
            .is_some_and(|(a, b)| a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b)))
    };
    match shape {
        Shape::One(index) => same(*index..*index + 1),
        Shape::Steps(range) => same(range.clone()),
        Shape::Turn { process, reply } => same(process.start..*reply + 1),
    }
}

impl Workspace {
    fn chat_tool(&self, id: u64) -> &'static str {
        match self.tab(id).map(|tab| tab.tool) {
            Some(Tool::Codex) => "Codex",
            _ => "Claude",
        }
    }

    /// 「对话 / 终端」切换，两种视图用同一个控件、同一个位置。
    pub(crate) fn chat_switch(&self, id: u64, p: Theme, cx: &Context<Self>) -> Div {
        let shown = self.chat_shown(id);
        let mut switch = p.segmented();
        for (chat, label) in [
            (true, self.t("对话", "Chat")),
            (false, self.t("终端", "Terminal")),
        ] {
            switch = switch.child(
                p.segment(
                    (if chat { "chat-on" } else { "chat-off" }, id),
                    label,
                    shown == chat,
                )
                .h(px(23.))
                .px(px(9.))
                .on_click(cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.focus_tab(id, cx);
                    ui.show_chat(id, chat, cx);
                })),
            );
        }
        switch
    }

    pub(crate) fn chat_view(&self, id: u64, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let base = col()
            .id(("chat-view", id))
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text));
        let Some(view) = self.chat(id) else {
            return base;
        };
        let snapshot = view.snapshot.as_ref();
        let model = snapshot.and_then(|s| s.model.as_deref()).map(|model| {
            let model = model_label(model);
            match snapshot.and_then(|s| s.effort.as_deref()) {
                Some(effort) => format!("{model} · {effort}"),
                None => model,
            }
        });
        let tab = self.tab(id);
        let title = tab.map_or_else(String::new, |tab| self.tab_title(tab));
        let header = row()
            .flex_none()
            .w_full()
            .min_w_0()
            .h(px(42.))
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(12.))
            .border_b_1()
            .border_color(rgb(p.line))
            .children(tab.map(|tab| crate::editor::sized_tool_icon(tab.tool, 15., p)))
            .child(
                text(title, 13., p.text)
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM),
            )
            .when_some(model, |el, model| {
                el.child(text(model, 11.5, p.muted).flex_none())
            })
            .child(div().flex_1())
            .child(self.chat_switch(id, p, cx));
        let rows = snapshot.map_or(0, |s| s.rows.len());
        let body = if rows == 0 {
            self.chat_welcome(id, view, p, cx)
        } else {
            let events = list(
                view.list.clone(),
                cx.processor(move |ui, index: usize, _, cx| {
                    ui.chat_row(id, index, p, cx).into_any_element()
                }),
            )
            .h_full()
            .flex_1()
            .min_h_0()
            .min_w_0();
            crate::session_history::scroll_pane("chat-scroll", view.list.clone(), events, p)
        };
        self.chat_focus(id, base, cx)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(rgb(p.active)))
            .drag_over::<FileDrag>(move |s, _, _, _| s.bg(rgb(p.active)))
            .on_drop(cx.listener(move |ui, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                window.focus(&ui.focus, cx);
                ui.chat_drop(id, paths.paths().to_vec(), cx);
            }))
            .on_drop(cx.listener(move |ui, drag: &FileDrag, window, cx| {
                cx.stop_propagation();
                window.focus(&ui.focus, cx);
                let paths = drag.entries.iter().map(|(path, _)| drag.root.join(path));
                ui.chat_drop(id, paths.collect(), cx);
            }))
            .child(header)
            .child(
                col()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(body)
                    .children(self.chat_rail(id, view, p, cx))
                    .children(self.chat_jump(id, view, p, cx)),
            )
            .child(
                col()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .pr(px(TRACK))
                    .children(self.chat_pending(id, view, p))
                    .children(self.chat_menu(id, view, p, cx))
                    .child(self.chat_composer(id, view, p, cx)),
            )
    }

    fn chat_drop(&mut self, id: u64, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.focus_tab(id, cx);
        let count = paths.len();
        let added = paths
            .iter()
            .filter(|path| self.chat_attach(id, path, false))
            .count();
        if added < count {
            self.show(
                self.t(
                    "部分路径无法引用，已跳过",
                    "Some paths cannot be referenced and were skipped",
                ),
                cx,
            );
        }
        cx.notify();
    }

    fn chat_welcome(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.chat_tool(id);
        let linked = view.source.is_some() || self.chat_linking(id);
        let title = if view.failed {
            self.t("无法读取会话记录", "Cannot read the session log")
        } else if linked {
            self.t("开始对话", "Start the conversation")
        } else {
            self.t("还没有关联到会话记录", "No session log linked yet")
        };
        let hint = if view.failed {
            self.t(
                "记录被移动、改写或归属不符。可以先在终端里继续。",
                "The log was moved, rewritten or belongs to another session. Continue in the terminal.",
            )
        } else if linked {
            self.t(
                "在下面输入消息，回复与执行步骤会显示在这里。",
                "Type a message below. Replies and steps appear here.",
            )
        } else {
            self.t(
                "对话内容来自 CLI 的原生记录，靠 Hook 确认是哪个会话。装好 Hook 后重开终端，或手动关联。",
                "Content comes from the CLI's own log and a Hook identifies the session. Install Hooks and reopen the terminal, or link one manually.",
            )
        };
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(24.))
            .child(match self.chat_greeting(id) {
                Some(pet) => pet.into_any_element(),
                None => row()
                    .size(px(52.))
                    .justify_center()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .shadow_sm()
                    .children(
                        self.tab(id)
                            .map(|tab| crate::editor::sized_tool_icon(tab.tool, 26., p)),
                    )
                    .into_any_element(),
            })
            .child(
                text(title, 15., p.text)
                    .mt(px(4.))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(hint, 12.5, p.sub)
                    .max_w(px(420.))
                    .text_center()
                    .line_height(px(20.)),
            )
            .when(!linked, |el| {
                el.child(
                    row()
                        .mt(px(6.))
                        .gap(px(8.))
                        .child(
                            p.button(("chat-hooks", id), "")
                                .child(self.t("Hook 设置", "Hook settings"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.section = crate::settings::Section::Hooks;
                                    ui.navigate(crate::workspace::Page::Settings, cx);
                                })),
                        )
                        .child(
                            p.button(("chat-link", id), "")
                                .child(self.t("关联会话…", "Link a session…"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.toggle_agents(id, cx);
                                })),
                        ),
                )
            })
            .child(text(
                format!(
                    "{tool} · {}",
                    self.t("内容只在本机读取", "Read locally only")
                ),
                11.,
                p.muted,
            ))
    }

    fn chat_row(&self, id: u64, index: usize, p: Theme, cx: &Context<Self>) -> Div {
        let Some((view, snapshot)) = self
            .chat(id)
            .and_then(|view| Some((view, view.snapshot.as_ref()?)))
        else {
            return div();
        };
        let Some(Row { key, shape }) = snapshot.rows.get(index).cloned() else {
            return div();
        };
        let last = index + 1 == snapshot.rows.len();
        let live = view.working && last;
        // 提问与回复下方已给悬停按钮留了位置。
        let roomy = match &shape {
            Shape::One(at) => !matches!(
                snapshot.item(*at).map(|item| &item.body),
                Some(Body::Prompt { .. } | Body::Reply { .. })
            ),
            Shape::Steps(_) => true,
            Shape::Turn { .. } => false,
        };
        let (enter, at) = match &shape {
            Shape::One(at) => (key, snapshot.item(*at).and_then(|item| item.at)),
            Shape::Turn { reply, .. } => (key, snapshot.item(*reply).and_then(|item| item.at)),
            // 步骤逐条追加，整块重新淡入会闪。
            Shape::Steps(_) => (key, None),
        };
        let body = match shape {
            Shape::One(at) => match snapshot.item(at) {
                Some(item) => self.chat_item(id, view, index, item, live, p, cx),
                None => div(),
            },
            Shape::Steps(range) => self.chat_steps(id, view, index, range, live, p, cx),
            Shape::Turn { process, reply } => {
                self.chat_turn(id, view, snapshot, index, key, process, reply, p, cx)
            }
        };
        div()
            .w_full()
            .min_w_0()
            .when(index == 0 && snapshot.limited, |el| {
                el.child(
                    text(
                        self.t(
                            "较早的内容没有显示，可在历史会话里查看",
                            "Earlier content is hidden. See the session history.",
                        ),
                        11.,
                        p.muted,
                    )
                    .text_center()
                    .py(px(8.)),
                )
            })
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN))
                    .mx_auto()
                    .px(px(SIDE))
                    .when(index == 0, |el| el.pt(px(16.)))
                    // 末尾给浮着的状态胶囊留位置，开始与结束时内容不跳。
                    .pb(px(if last {
                        46.
                    } else if roomy {
                        14.
                    } else {
                        8.
                    }))
                    .child(self.chat_enter(enter, at, body)),
            )
    }

    fn chat_jump(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let away = view.snapshot.as_ref().is_some_and(|s| !s.rows.is_empty())
            && !view.list.is_following_tail()
            && view.list.is_scrolled_to_end() != Some(true);
        away.then(|| {
            p.icon_button(("chat-latest", id), "ArrowDown")
                .absolute()
                // 工作时底部浮着状态胶囊，按钮让到它上面。
                .bottom(px(if view.working { 46. } else { 10. }))
                .left(relative(0.5))
                .ml(px(-16.))
                .size(px(32.))
                .rounded_full()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .shadow_md()
                .tooltip(p.tip(self.t("回到最新", "Jump to latest")))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(view) = ui.chat(id) {
                        view.list.set_follow_mode(FollowMode::Tail);
                        cx.notify();
                    }
                }))
        })
    }

    /// 刚发出、记录里还没有的一句。
    fn chat_pending(&self, id: u64, view: &View, p: Theme) -> Option<Div> {
        let pending = view.pending.as_ref()?;
        Some(
            // 工作时下缘浮着状态胶囊，长句不能被它盖住。
            column()
                .items_end()
                .pb(px(if view.working { 44. } else { self.pet_room(id) }))
                .child(
                    bubble(p)
                        .opacity(0.6)
                        .child(div().line_clamp(3).child(pending.text.clone())),
                ),
        )
    }

    /// CLI 在终端里等用户选择。
    fn chat_menu(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let menu = view.screen.menu.as_ref().filter(|_| view.alive)?;
        let picked = view
            .pick
            .filter(|i| *i < menu.choices.len())
            .unwrap_or(menu.selected);
        let mono = self.prefs.appearance.mono_font().to_owned();
        let options = menu.choices.iter().enumerate().map(|(index, choice)| {
            let on = index == picked;
            row()
                .id(("chat-choice", index))
                .w_full()
                .min_w_0()
                .flex_none()
                .items_start()
                .gap(px(10.))
                .px(px(11.))
                .py(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(if on { p.accent } else { p.line }))
                .when(on, |el| el.bg(rgb(mix(p.bg, p.accent, 10))))
                .cursor_pointer()
                .when(!on, |el| el.hover(move |s| s.border_color(rgb(p.muted))))
                .child(
                    row()
                        .mt(px(2.))
                        .size(px(15.))
                        .flex_none()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(if on { p.accent } else { p.muted }))
                        .when(on, |el| el.child(dot(p.accent))),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(text(choice.label.clone(), 13., p.text).whitespace_normal())
                        .when(!choice.note.is_empty(), |el| {
                            el.child(text(choice.note.clone(), 12., p.muted).whitespace_normal())
                        }),
                )
                .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    // 单击选中，双击直接回答，避免误点批准。
                    if e.click_count() >= 2 {
                        ui.chat_choose(id, index, cx);
                    } else if let Some(view) = ui.chat_mut(id) {
                        view.pick = Some(index);
                        cx.notify();
                    }
                }))
        });
        let card = col()
            .w_full()
            .min_w_0()
            .p(px(14.))
            .gap(px(10.))
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(mix(p.line, p.accent, 45)))
            .bg(rgb(p.panel))
            .shadow_sm()
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon("ShieldAlert", 15., p.accent))
                            .child(
                                text(
                                    format!(
                                        "{} {}",
                                        self.chat_tool(id),
                                        self.t("在问你", "is asking")
                                    ),
                                    13.,
                                    p.text,
                                )
                                .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(p.badge(self.t("需回答", "Answer needed"))),
            )
            .when(!menu.context.is_empty(), |el| {
                el.child(
                    text(menu.context.clone(), 12., p.text)
                        .id(("chat-menu-context", id))
                        .max_h(px(170.))
                        .overflow_y_scroll()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(mix(p.bg, p.text, 6)))
                        .font_family(mono)
                        .line_height(px(18.))
                        .whitespace_normal(),
                )
            })
            .when(!menu.title.is_empty(), |el| {
                el.child(
                    text(menu.title.clone(), 13., p.text)
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_normal(),
                )
            })
            .child(
                col()
                    .id(("chat-choices", id))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .gap(px(6.))
                    .children(options),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        p.primary(("chat-answer", id))
                            .child(self.t("提交回答", "Submit"))
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.chat_choose(id, picked, cx)),
                            ),
                    )
                    .child(
                        text(
                            self.t(
                                "↑↓ 切换 · 回车提交 · 数字直选 · Esc 取消",
                                "↑↓ move · Enter submit · digits pick · Esc cancel",
                            ),
                            11.,
                            p.muted,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(self.chat_link(id, self.t("在终端里答", "Answer in terminal"), p, cx)),
            );
        Some(column().pb(px(self.pet_room(id))).child(card))
    }

    fn chat_link(
        &self,
        id: u64,
        label: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        text(label, 12., p.accent)
            .id(("chat-to-terminal", id))
            .flex_none()
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(cx.listener(move |ui, _, _, cx| ui.show_chat(id, false, cx)))
    }

    /// 运行中的状态：模型、在做什么、用了多久。
    fn chat_status(&self, id: u64, view: &View, p: Theme) -> Option<Div> {
        if !view.working {
            return None;
        }
        let snapshot = view.snapshot.as_ref();
        let label = if view.screen.compacting {
            self.t("正在压缩上下文", "Compacting context")
        } else {
            match snapshot.map(|s| s.progress) {
                Some(Progress::Thinking) => self.t("思考中", "Thinking"),
                Some(Progress::Working) => self.t("工作中", "Working"),
                _ => self.t("等待回复", "Waiting for a reply"),
            }
        };
        let name = snapshot
            .and_then(|s| s.model.as_deref())
            .map_or_else(|| self.chat_tool(id).to_owned(), model_label);
        if view.pet.smashed() {
            return None;
        }
        let since = view.since()?;
        Some(
            row()
                .absolute()
                .bottom(relative(1.))
                .left_0()
                .right_0()
                .mb(px(6.))
                .justify_center()
                .child(
                    row()
                        .relative()
                        .left(px(-view.pet.shift()))
                        .gap(px(8.))
                        .px(px(13.))
                        .h(px(30.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(mix(p.line, p.accent, 25)))
                        .bg(rgb(mix(p.panel, p.accent, 7)))
                        .shadow_md()
                        .children(self.chat_gauge(id))
                        .child(self.chat_badge(id, p))
                        .child(text(name, 12., p.text).font_weight(FontWeight::SEMIBOLD))
                        .child(text(label, 12., p.sub))
                        .child(ticking(("chat-clock", id), since, p)),
                ),
        )
    }

    fn chat_queue(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if view.queue.is_empty() {
            return None;
        }
        let rows = view.queue.iter().enumerate().map(|(index, item)| {
            let key = item.id;
            let state = match (index, view.paused) {
                (0, true) => self.t("已停下，不会自动发送", "Paused").to_owned(),
                (0, false) if view.working => self
                    .t("排队中 · 本轮结束后发送", "Queued · sends after this turn")
                    .to_owned(),
                (0, false) => self.t("即将发送", "Sending soon").to_owned(),
                _ => format!("{} {}", self.t("排队第", "Queued #"), index + 1),
            };
            let button = |name: &'static str, glyph, tip, act: QueueAction| {
                p.icon_button((name, key as usize), glyph)
                    .size(px(24.))
                    .tooltip(p.tip(tip))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.chat_queued(id, key, act, cx)))
            };
            row()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(px(8.))
                .child(icon("Clock", 13., p.muted).mt(px(3.)))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(text(state, 11., p.muted))
                        .child(
                            text(view.composer.compact(&item.text), 12.5, p.text)
                                .line_clamp(2)
                                .whitespace_normal(),
                        ),
                )
                .child(button(
                    "chat-queue-now",
                    "Zap",
                    self.t("现在发送", "Send now"),
                    QueueAction::Send,
                ))
                .child(button(
                    "chat-queue-edit",
                    PEN,
                    self.t("移回输入框", "Back to the message box"),
                    QueueAction::Edit,
                ))
                .child(button(
                    "chat-queue-drop",
                    CROSS,
                    self.t("取消这条", "Discard"),
                    QueueAction::Cancel,
                ))
        });
        Some(
            col()
                .w_full()
                .gap(px(7.))
                .pb(px(9.))
                .border_b_1()
                .border_color(rgb(p.line))
                .children(rows),
        )
    }

    fn chat_composer(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Div {
        if !view.alive {
            return column().pb(px(12.)).child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(13.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .child(icon("Info", 14., p.muted))
                    .child(
                        text(
                            format!(
                                "{} {}",
                                self.chat_tool(id),
                                self.t(
                                    "已退出，这里只能看。要继续请在终端里重新启动。",
                                    "has exited. This view is read-only; restart it in the terminal.",
                                )
                            ),
                            12.5,
                            p.sub,
                        )
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal(),
                    )
                    .child(self.chat_link(id, self.t("切到终端", "Open terminal"), p, cx)),
            );
        }
        let ready = !view.composer.blank();
        let stop = view.working && !ready;
        let round = |name: &'static str, glyph: &'static str, [bg, ink]: [u32; 2], tip| {
            row()
                .id((name, id))
                .size(px(30.))
                .flex_none()
                .justify_center()
                .rounded_full()
                .bg(rgb(bg))
                .cursor_pointer()
                .child(icon(glyph, 15., ink))
                .tooltip(p.tip(tip))
        };
        let send = if stop {
            round(
                "chat-stop",
                "Square",
                [p.red, 0xffffff],
                self.t("中断本轮（Esc）", "Interrupt (Esc)"),
            )
            .on_click(cx.listener(move |ui, _, _, cx| ui.chat_interrupt(id, cx)))
        } else {
            let queue = view.working && self.chat_setting("queueWhileBusy");
            round(
                "chat-send",
                "ArrowUp",
                [p.primary, p.on_primary],
                if queue {
                    self.t(
                        "排队，本轮结束后发送（回车）",
                        "Queue for after this turn (Enter)",
                    )
                } else {
                    self.t("发送（回车）", "Send (Enter)")
                },
            )
            .when(!ready, |el| el.opacity(0.4).cursor_default())
            .on_click(cx.listener(move |ui, _, _, cx| ui.chat_submit(id, cx)))
        };
        let hint = match (view.screen.menu.is_some(), self.chat_tool(id)) {
            (true, _) => self.t("先回答上面的问题", "Answer the question above first"),
            (_, "Codex") => self.t(
                "给 Codex 发消息，回车发送，Shift+回车换行",
                "Message Codex. Enter to send, Shift+Enter for a new line",
            ),
            _ => self.t(
                "给 Claude 发消息，回车发送，Shift+回车换行",
                "Message Claude. Enter to send, Shift+Enter for a new line",
            ),
        };
        let bar = row()
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .relative()
                    .child(
                        p.button(("chat-add", id), "")
                            .size(px(28.))
                            .p_0()
                            .bg(rgb(p.panel))
                            .child(icon(ADD, 15., p.sub))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(p.line))
                            .when(view.adding, |el| el.bg(rgb(p.hover)))
                            .tooltip(p.tip(self.t("文件与常用命令", "Files and commands")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(view) = ui.chat_mut(id) {
                                    view.adding = !view.adding;
                                    cx.notify();
                                }
                            })),
                    )
                    .children(view.adding.then(|| self.chat_add_menu(id, p, cx))),
            )
            .when_some(view.screen.mode.clone(), |el, mode| {
                el.child(
                    p.button(("chat-mode", id), "")
                        .h(px(26.))
                        .rounded_full()
                        .child(text(mode, 11.5, p.sub))
                        .tooltip(p.tip(self.t(
                            "切换审批模式（Shift+Tab）",
                            "Cycle permission mode (Shift+Tab)",
                        )))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.chat_press(id, "shift-tab", cx);
                        })),
                )
            })
            .child(div().flex_1())
            .child(send);
        let focused = self.active() == Some(id);
        column().pb(px(14.)).child(
            div()
                .relative()
                .w_full()
                .min_w_0()
                .children(self.chat_status(id, view, p))
                .children(self.chat_pet(id, view, p, cx))
                .children(self.chat_dock(id, view, p, cx))
                .child(
                    col()
                        .w_full()
                        .min_w_0()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgb(if focused {
                            mix(p.line, p.accent, 50)
                        } else {
                            p.line
                        }))
                        .bg(rgb(p.panel))
                        .shadow_md()
                        .children(self.chat_running(id, view, p))
                        .child(
                            col()
                                .w_full()
                                .min_w_0()
                                .p(px(12.))
                                .gap(px(8.))
                                .children(self.chat_queue(id, view, p, cx))
                                .child(self.chat_field(id, view, hint, p, cx))
                                .child(bar),
                        ),
                ),
        )
    }

    /// 卡片顶上一条：正在执行的那一步与已用时间。
    fn chat_running(&self, id: u64, view: &View, p: Theme) -> Option<Div> {
        let snapshot = view.snapshot.as_ref().filter(|_| view.working)?;
        let item = snapshot.items.last()?;
        let Body::Step(step) = &item.body else {
            return None;
        };
        if step.returned {
            return None;
        }
        let label = [
            step.label.as_str(),
            step.command.as_str(),
            step.name.as_str(),
        ]
        .into_iter()
        .find_map(|s| s.lines().next().filter(|s| !s.is_empty()))?
        .to_owned();
        let since = item.at?;
        Some(
            row()
                .w_full()
                .min_w_0()
                .h(px(30.))
                .px(px(13.))
                .gap(px(8.))
                .rounded_t(px(15.))
                .border_b_1()
                .border_color(rgb(mix(p.line, p.accent, 30)))
                .bg(rgb(mix(p.panel, p.accent, 9)))
                .child(spinner(("chat-running", id), 12., p.accent))
                .child(text(label, 12., p.text).flex_1().min_w_0().truncate())
                .child(ticking(("chat-running-clock", id), since, p)),
        )
    }

    /// 「+」：引用文件，以及直接发给 CLI 的常用命令。
    fn chat_add_menu(&self, id: u64, p: Theme, cx: &Context<Self>) -> AnyElement {
        let commands: &[(&str, &str, &str)] = match self.chat_tool(id) {
            "Codex" => &[
                ("/compact", "压缩上下文", "Compact context"),
                ("/new", "开始新会话", "New session"),
                ("/review", "审查改动", "Review changes"),
                ("/init", "生成 AGENTS.md", "Create AGENTS.md"),
            ],
            _ => &[
                ("/compact", "压缩上下文", "Compact context"),
                ("/clear", "开始新会话", "New session"),
                ("/review", "审查改动", "Review changes"),
                ("/init", "生成 CLAUDE.md", "Create CLAUDE.md"),
            ],
        };
        let entry = |name: (&'static str, usize)| {
            row()
                .id(name)
                .w_full()
                .h(px(30.))
                .px(px(9.))
                .gap(px(9.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 7))))
        };
        let rows = commands.iter().enumerate().map(|(i, &(command, zh, en))| {
            entry(("chat-command", i))
                .child(
                    text(command, 12., p.text)
                        .w(px(74.))
                        .flex_none()
                        .font_family(self.prefs.appearance.mono_font().to_owned()),
                )
                .child(text(
                    if self.lang() == crate::model::Language::Chinese {
                        zh
                    } else {
                        en
                    },
                    12.,
                    p.muted,
                ))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(view) = ui.chat_mut(id) {
                        view.adding = false;
                    }
                    ui.chat_deliver(id, command.to_owned(), cx);
                }))
        });
        gpui::deferred(
            p.floating_menu(("chat-add-menu", id))
                .absolute()
                .bottom(px(36.))
                .left_0()
                .w(px(236.))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if let Some(view) = ui.chat_mut(id) {
                        view.adding = false;
                        cx.notify();
                    }
                }))
                .child(
                    entry(("chat-pick", 0))
                        .child(icon(FILE, 13., p.sub))
                        .child(text(
                            self.t("引用本机文件…", "Reference local files…"),
                            12.5,
                            p.text,
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(view) = ui.chat_mut(id) {
                                view.adding = false;
                            }
                            ui.chat_pick_files(id, cx);
                        })),
                )
                .child(div().my(px(4.)).h(px(1.)).bg(p.menu_separator()))
                .children(rows),
        )
        .with_priority(2)
        .into_any_element()
    }

    fn chat_pick_files(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(
                self.t("选择要引用的文件", "Choose files to reference")
                    .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                match chosen {
                    Ok(Ok(Some(paths))) if ui.chat_shown(id) => ui.chat_drop(id, paths, cx),
                    Ok(Ok(_)) => {}
                    _ => ui.show(ui.t("无法打开文件选择器", "File picker unavailable"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 每秒走一格的计时，不另开定时器。
fn ticking(id: (&'static str, u64), since: i64, p: Theme) -> impl IntoElement {
    div().flex_none().with_animation(
        id,
        Animation::new(Duration::from_secs(1))
            .repeat()
            .with_max_fps(1.),
        move |el, _| el.child(text(timeline::duration(super::now() - since), 12., p.muted)),
    )
}

fn column() -> Div {
    col()
        .flex_none()
        .w_full()
        .min_w_0()
        .max_w(px(COLUMN))
        .mx_auto()
        .px(px(SIDE))
}
