//! 对话视图的界面：时间线、CLI 的提问、运行状态与输入卡片。
use super::{
    Choosing, View,
    feed::Snapshot,
    message::bubble,
    queue::Way,
    timeline::{self, Row, Shape},
};
use crate::{
    cli::{
        self, Cli,
        log::{Body, Progress},
        models::{self, ladder},
        picture::without,
        screen::{Back, Menu},
        step::Action,
    },
    files::FileDrag,
    settings::{ChatWidth, MAX_CUSTOM_WIDTH, MIN_CUSTOM_WIDTH, ProcessDensity, mix},
    style::*,
    workspace::Workspace,
};
use gpui::{
    Animation, AnimationExt, AnyElement, BoxShadow, Canvas, Context, CursorStyle, Div,
    ExternalPaths, FollowMode, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Stateful,
    TimedTransformation, Transformation, canvas, div, list, point, prelude::*, px, relative, rgb,
    rgba,
};
use std::{ops::Range, sync::Arc, time::Duration};

/// 对话区左缘拖动自定义宽度的会话内状态。
#[derive(Clone, Copy)]
pub(crate) struct WidthDrag {
    id: u64,
    start_x: f32,
    start_width: f32,
    area_width: f32,
    moved: bool,
}

/// 两侧留白，右侧的提问刻度也落在里面。
const SIDE: f32 = 26.;
/// 左缘自定义宽度竖线手柄的高度。
const HANDLE_HEIGHT: f32 = 120.;
/// 列表右侧滚动条的宽度。下方的卡片同样让出，左右边缘才对得齐。
pub(super) const TRACK: f32 = 8.;
/// 中断键的颜色，不跟主题。
const STOP: u32 = 0xbe123c;

pub(super) fn spinner(size: f32, color: u32) -> AnyElement {
    // 由窗口直接转动已画好的图标，不必每帧重画整个界面。
    icon("LoaderCircle", size, color)
        .with_timed_transformation(
            TimedTransformation::rotation(Duration::from_secs(1), Transformation::default())
                .with_max_fps(60.),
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
    /// 这个标签的 CLI 适配。对话视图只在有适配的标签上显示。
    pub(super) fn chat_cli(&self, id: u64) -> Option<&'static dyn Cli> {
        cli::adapter(self.tab(id)?.tool)
    }

    pub(super) fn chat_tool(&self, id: u64) -> &'static str {
        self.chat_cli(id).map_or("CLI", |cli| cli.name())
    }

    /// 桌面上有窗格显示对话。这时看不到终端，外框用应用主题，不跟着终端的配色变黑。
    pub(crate) fn chat_framed(&self) -> bool {
        let Some(group) = self.current() else {
            // 还没有终端时，按新开的终端会显示什么，免得一打开就换一次颜色。
            return self.chat_options().starts();
        };
        let zoomed = self.zoomed_pane;
        group
            .leaves()
            .into_iter()
            .filter(|leaf| zoomed.is_none_or(|zoomed| zoomed == leaf.id))
            .any(|leaf| {
                self.chat_shown(leaf.active)
                    || self
                        .tab(leaf.active)
                        .is_some_and(|tab| self.chat_opening(tab))
            })
    }

    /// 「对话 / 终端」切换，两种视图用同一个控件、同一个位置。
    pub(crate) fn chat_switch(&self, id: u64, p: Theme, cx: &Context<Self>) -> Div {
        let shown = self.chat_shown(id);
        let barrier = self.chat_barrier(id);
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
                .when_some(barrier.clone().filter(|_| chat), |el, reason| {
                    // 点了仍会说明原因，只是不切换。
                    el.opacity(0.45).cursor_default().tooltip(p.tip(reason))
                })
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
        // 输入区还在时，模型显示在那里。
        let model = self
            .chat_engine(id, view)
            .filter(|_| !view.alive)
            .map(|engine| match engine.effort {
                Some(effort) => format!("{} · {effort}", engine.model),
                None => engine.model,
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
        let body = if rows == 0 && view.screen.waiting_user() {
            // 位置要留给选择卡片。
            col()
        } else if rows == 0 {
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
            .relative()
            .child(self.chat_gauge(id, view, cx))
            .child(header)
            .child(
                col()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(super::selection::clear_registry_canvas(
                        view.selection_registry.clone(),
                    ))
                    .child(body)
                    .children(self.chat_width_handle(id, view, p, cx))
                    .children(self.chat_rail(id, view, p, cx))
                    .children(self.chat_jump(id, view, p, cx)),
            )
            .child(
                col()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .pr(px(TRACK))
                    .children(self.chat_pending(id, view, p, cx))
                    .children(self.chat_menu(id, view, p, cx))
                    .children(self.chat_confirm(id, view, p, cx))
                    .children(self.chat_asking(id, view, p, cx))
                    .child(self.chat_composer(id, view, p, cx)),
            )
    }

    /// 量对话区有多宽。变了就让内容栏跟着重排。
    fn chat_gauge(&self, id: u64, view: &View, cx: &Context<Self>) -> Canvas<()> {
        let (width, ui) = (view.width.clone(), cx.entity().downgrade());
        canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.size.width);
                if (width.replace(now) - now).abs() < 0.5 {
                    return;
                }
                window.on_next_frame(move |_, cx| {
                    let _ = ui.update(cx, |ui, cx| {
                        if let Some(view) = ui.chat_mut(id) {
                            let rows = view.list.item_count();
                            view.list.remeasure_items(0..rows);
                            cx.notify();
                        }
                    });
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn chat_drop(&mut self, id: u64, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.focus_tab(id, cx);
        let count = paths.len();
        let added = paths
            .iter()
            .filter(|path| self.chat_attach(id, path))
            .count();
        if added < count {
            self.show(self.chat_attachment_issue(id), cx);
        }
        cx.notify();
    }

    fn chat_welcome(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.chat_tool(id);
        let lost = view.lost;
        // 开场很久还没出现输入行，多半停在登录或别的提示上。
        let stuck = !lost
            && !view.screen.ready
            && !view.working
            && !view.screen.waiting_user()
            && self
                .tab(id)
                .and_then(|tab| tab.session())
                .is_some_and(|session| session.started.elapsed() > Duration::from_secs(10));
        let booting = view.booting && !stuck;
        // 发行版里的会话只有 Hook 或手动关联才认得出，先说清楚，免得发完话以为没有回复。
        let distro = !lost
            && !stuck
            && !booting
            && !view.failed
            && view.source.is_none()
            && !self.chat_linking(id)
            && self.tab(id).is_some_and(|tab| {
                tab.session().is_some_and(|session| session.wsl.is_some())
                    && self.agent_root(id, tab.tool).is_none()
            });
        let title = if view.failed {
            self.t("无法读取会话记录", "Cannot read the session log")
        } else if lost {
            self.t(
                "还没找到这次会话的记录",
                "This session's log has not turned up yet",
            )
        } else if booting {
            self.t("正在启动", "Starting")
        } else {
            self.t("开始对话", "Start the conversation")
        };
        let hint = if view.failed {
            self.t(
                "记录被移动、改写或归属不符。可以先在终端里继续。",
                "The log was moved, rewritten or belongs to another session. Continue in the terminal.",
            )
        } else if lost {
            self.t(
                "消息已经发给 CLI，回复可以先在终端里看。安装 Hook 或手动关联后，这里会直接显示。",
                "Your message reached the CLI; read the reply in the terminal for now. Install Hooks or link the session to show it here.",
            )
        } else if stuck {
            self.t(
                "CLI 还没出现输入行，可能在等登录或确认，请到终端看看。",
                "The CLI has no input line yet. It may be waiting for a login or a confirmation in the terminal.",
            )
        } else if booting {
            self.t(
                "可以先写好消息，准备好之后会自动发出。",
                "You can write a message now; it is sent once the CLI is ready.",
            )
        } else if distro {
            self.t(
                "WSL 里的会话靠 Hook 识别。没装 Hook 时消息照样能发，回复要到终端里看。",
                "Sessions inside WSL are identified by Hooks. Without them you can still send messages, but replies stay in the terminal.",
            )
        } else {
            self.t(
                "在下面输入消息，回复与执行步骤会显示在这里。",
                "Type a message below. Replies and steps appear here.",
            )
        };
        col()
            .size_full()
            // 下方的卡片很高时，图案不能盖到标题上。
            .overflow_hidden()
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
                    .line_height(gpui::rems(20. / 16.)),
            )
            .when(stuck, |el| {
                el.child(self.chat_link(id, self.t("切到终端", "Open terminal"), p, cx))
            })
            .when(lost || distro, |el| {
                el.child(
                    row()
                        .mt(px(6.))
                        .gap(px(8.))
                        .child(
                            p.button(("chat-lost", id), "")
                                .child(self.t("切到终端", "Open terminal"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.show_chat(id, false, cx);
                                })),
                        )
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
                    .max_w(px(self.chat_breadth(view)))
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
                // 底部浮着状态胶囊或走着小宠物，按钮让到它们上面。
                .bottom(px(if view.working { 46. } else { self.pet_room(id) }))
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
    fn chat_pending(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let text = match (&view.pending, &view.asked) {
            (Some(pending), _) => pending.text.clone(),
            // 找到记录之前一直留着，不让发出的话凭空消失。
            (None, Some(asked)) if view.snapshot.is_none() => asked.shown.clone(),
            _ => return None,
        };
        let pictures = view.composer.pictures(&text);
        let text = without(&text, &pictures);
        let text = view.composer.caption(&text, self.picture_word());
        Some(
            // 工作时下缘浮着状态胶囊，长句不能被它盖住。
            self.chat_column(view)
                .items_end()
                .gap(px(8.))
                .pb(px(if view.working { 44. } else { self.pet_room(id) }))
                .children(self.chat_gallery("chat-pending-image", 0, &pictures, p, cx))
                .when(!text.is_empty(), |el| {
                    el.child(
                        bubble(p)
                            .opacity(0.6)
                            .child(div().line_clamp(3).child(text)),
                    )
                }),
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
        let finish = menu.choices[picked].checked.is_some();
        let write_in = menu.choices[picked].write_in.is_some();
        let (multiple, live) = (menu.multiple(), !menu.levels.is_empty());
        let slider = self.chat_menu_slider(id, view, menu, picked, p, cx);
        let ladder = slider.is_some().then(|| ladder(menu)).flatten();
        let ladder = ladder.unwrap_or_default();
        let sliding = slider.is_some();
        let rest = menu.choices.iter().enumerate();
        let rest = rest.filter(|(index, _)| !ladder.iter().any(|(known, _)| known == index));
        let options = rest.map(|(index, choice)| {
            let on = index == picked;
            let boxed = choice.checked.is_some();
            let manual = choice.write_in.is_some();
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
                        .border_1()
                        .border_color(rgb(if on { p.accent } else { p.muted }))
                        .map(|el| match choice.checked {
                            Some(true) => el
                                .rounded(px(4.))
                                .bg(rgb(p.accent))
                                .child(icon(CHECK, 11., p.panel)),
                            Some(false) => el.rounded(px(4.)),
                            None => el.rounded_full().when(on, |el| el.child(dot(p.accent))),
                        }),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(text(choice.label.clone(), 13., p.text).whitespace_normal())
                        .when(!choice.note.is_empty(), |el| {
                            el.child(text(choice.note.clone(), 12., p.muted).whitespace_normal())
                        })
                        .when(on && manual, |el| {
                            el.child(div().w_full().mt(px(6.)).child(self.chat_answer_field(
                                id,
                                view,
                                self.t(
                                    "输入回答内容，回车提交…",
                                    "Type your answer, Enter to submit…",
                                ),
                                p,
                                cx,
                            )))
                        }),
                )
                .when(manual, |el| {
                    el.child(icon(PEN, 12., if on { p.accent } else { p.muted }).mt(px(3.)))
                })
                .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    // 手动填写项点选后直接在选项内展开输入框，不因双击空提交。
                    if manual {
                        if let Some(view) = ui.chat_mut(id) {
                            view.pick = Some(index);
                            cx.notify();
                        }
                    } else if boxed || sliding || e.click_count() >= 2 {
                        ui.chat_choose(id, index, cx);
                    } else if live {
                        ui.chat_pick(id, index, Choosing::Point, cx);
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
                        .line_height(gpui::rems(18. / 16.))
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
            .children(slider)
            .child(
                col()
                    .id(("chat-choices", id))
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .gap(px(6.))
                    .children(options),
            )
            .children(live.then(|| self.chat_levels(id, menu, p, cx)))
            .child(
                row()
                    .gap(px(10.))
                    .when(!sliding, |el| {
                        el.child(
                            p.primary(("chat-answer", id))
                                .child(self.t("提交回答", "Submit"))
                                .when(write_in && view.answer.query.trim().is_empty(), |el| {
                                    el.opacity(0.6)
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if write_in {
                                        ui.chat_submit_answer(id, cx);
                                    } else if finish {
                                        ui.chat_finish(id, cx);
                                    } else {
                                        ui.chat_choose(id, picked, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        text(
                            if sliding {
                                self.t(
                                    "松手即生效 · 也可用 ←→ 与回车 · Esc 取消",
                                    "Release to apply · or ←→ and Enter · Esc cancel",
                                )
                            } else if write_in {
                                self.t(
                                    "直接输入回答 · 回车提交 · ↑↓ 切换选项 · Esc 清空/取消",
                                    "Type answer · Enter submit · ↑↓ switch · Esc clear/cancel",
                                )
                            } else if multiple {
                                self.t(
                                    "↑↓ 切换 · 空格勾选 · 回车提交 · Esc 跳过",
                                    "↑↓ move · Space toggle · Enter submit · Esc skip",
                                )
                            } else if live {
                                self.t(
                                    "↑↓ 切换 · ←→ 强度 · 回车提交 · Esc 取消",
                                    "↑↓ move · ←→ effort · Enter submit · Esc cancel",
                                )
                            } else {
                                self.t(
                                    "↑↓ 切换 · 回车提交 · 数字直选 · Esc 取消",
                                    "↑↓ move · Enter submit · digits pick · Esc cancel",
                                )
                            },
                            11.,
                            p.muted,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(self.chat_link(id, self.t("在终端里答", "Answer in terminal"), p, cx)),
            );
        Some(
            self.chat_column(view)
                .pb(px(self.pet_room(id)))
                .child(card),
        )
    }

    /// 提问卡片里的单行输入框（支持光标、选区与输入法）。
    fn chat_answer_field(
        &self,
        id: u64,
        view: &View,
        hint: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active = self.chat_target() == Some(id)
            && self.find.is_none()
            && self.menu.is_none()
            && self.viewing.is_none()
            && self.tree_edit.is_none();
        let mut input = self.line_input(&view.answer, hint);
        input.active = active;
        row()
            .id(("chat-answer-input", id))
            .w_full()
            .min_w_0()
            .h(px(32.))
            .px(px(10.))
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(if active { p.accent } else { p.line }))
            .rounded(px(8.))
            .overflow_hidden()
            .cursor_text()
            .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(self.text_input(input, p, cx))
    }

    /// CLI 在终端里停在需要按键确认或继续的提示。
    fn chat_confirm(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let confirm = view.screen.confirm.as_ref().filter(|_| view.alive)?;
        let hint_lower = confirm.hint.to_ascii_lowercase();
        let continue_label = if hint_lower.contains("retry") {
            self.t("重试", "Retry")
        } else if hint_lower.contains("confirm") || hint_lower.contains("accept") {
            self.t("确认", "Confirm")
        } else {
            self.t("继续", "Continue")
        };
        let cancel_label = if hint_lower.contains("skip") {
            self.t("跳过", "Skip")
        } else if hint_lower.contains("back") || hint_lower.contains("return") {
            self.t("返回", "Back")
        } else {
            self.t("取消", "Cancel")
        };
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
                                        self.t("需要你确认", "needs your confirmation")
                                    ),
                                    13.,
                                    p.text,
                                )
                                .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(p.badge(self.t("需确认", "Action needed"))),
            )
            .when(!confirm.title.is_empty(), |el| {
                el.child(
                    text(confirm.title.clone(), 13., p.text)
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_normal(),
                )
            })
            .when(!confirm.detail.is_empty(), |el| {
                el.child(
                    text(confirm.detail.clone(), 12.5, p.sub)
                        .id(("chat-confirm-detail", id))
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(mix(p.bg, p.text, 6)))
                        .line_height(gpui::rems(19. / 16.))
                        .whitespace_normal(),
                )
            })
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        p.primary(("chat-confirm-continue", id))
                            .child(continue_label)
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.chat_confirm_continue(id, cx);
                            })),
                    )
                    .when(confirm.cancelable, |el| {
                        el.child(
                            p.button(("chat-confirm-cancel", id), "")
                                .child(cancel_label)
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    window.focus(&ui.focus, cx);
                                    ui.chat_confirm_cancel(id, cx);
                                })),
                        )
                    })
                    .child(
                        text(
                            if confirm.cancelable {
                                self.t(
                                    "回车继续 · Esc 取消",
                                    "Enter to continue · Esc to cancel",
                                )
                            } else {
                                self.t("回车继续", "Enter to continue")
                            },
                            11.,
                            p.muted,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(self.chat_link(id, self.t("在终端里看", "View in terminal"), p, cx)),
            );
        Some(
            self.chat_column(view)
                .pb(px(self.pet_room(id)))
                .child(card),
        )
    }

    /// CLI 在终端里等待用户手动输入回答。
    fn chat_asking(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let asking = view.screen.asking.as_ref().filter(|_| view.alive)?;
        let mono = self.prefs.appearance.mono_font().to_owned();
        let can_back = asking.back != Back::Cancel;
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
                        row().gap(px(8.)).child(icon(PEN, 14., p.accent)).child(
                            text(
                                format!(
                                    "{} {}",
                                    self.chat_tool(id),
                                    self.t("正在等你输入", "is waiting for your answer")
                                ),
                                13.,
                                p.text,
                            )
                            .font_weight(FontWeight::SEMIBOLD),
                        ),
                    )
                    .child(p.badge(self.t("需填写", "Input needed"))),
            )
            .when(!asking.context.is_empty(), |el| {
                el.child(
                    text(asking.context.clone(), 12., p.text)
                        .id(("chat-asking-context", id))
                        .max_h(px(170.))
                        .overflow_y_scroll()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(mix(p.bg, p.text, 6)))
                        .font_family(mono)
                        .line_height(gpui::rems(18. / 16.))
                        .whitespace_normal(),
                )
            })
            .when(!asking.title.is_empty(), |el| {
                el.child(
                    text(asking.title.clone(), 13., p.text)
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_normal(),
                )
            })
            .child(self.chat_answer_field(
                id,
                view,
                self.t(
                    "输入回答内容，回车提交…",
                    "Type your answer, Enter to submit…",
                ),
                p,
                cx,
            ))
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        p.primary(("chat-asking-submit", id))
                            .child(self.t("提交回答", "Submit"))
                            .when(view.answer.query.trim().is_empty(), |el| el.opacity(0.6))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.chat_submit_answer(id, cx);
                            })),
                    )
                    .when(can_back, |el| {
                        el.child(
                            p.button(("chat-asking-back", id), "")
                                .child(self.t("返回选项", "Back to options"))
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    window.focus(&ui.focus, cx);
                                    ui.chat_asking_back(id, cx);
                                })),
                        )
                    })
                    .child(
                        text(
                            if can_back {
                                self.t(
                                    "回车提交 · Esc 清空/返回选项",
                                    "Enter submit · Esc clear/back",
                                )
                            } else {
                                self.t(
                                    "回车提交 · Esc 清空/取消",
                                    "Enter submit · Esc clear/cancel",
                                )
                            },
                            11.,
                            p.muted,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(self.chat_link(id, self.t("在终端里答", "Answer in terminal"), p, cx)),
            );
        Some(self.chat_column(view).pb(px(self.pet_room(id))).child(card))
    }

    /// 模型面板里的思考强度。
    fn chat_levels(&self, id: u64, menu: &Menu, p: Theme, cx: &Context<Self>) -> Div {
        let mut levels = p.segmented();
        for (index, name) in menu.levels.iter().enumerate() {
            levels = levels.child(
                p.segment(("chat-level", index), name.clone(), index == menu.level)
                    .h(px(23.))
                    .px(px(9.))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.chat_level(id, index, cx);
                    })),
            );
        }
        row()
            .gap(px(10.))
            .child(text(self.t("思考强度", "Effort"), 12., p.muted))
            .child(levels)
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

    /// 正在干活的是谁、在做什么。
    pub(super) fn chat_activity(
        &self,
        id: u64,
        view: &View,
    ) -> (String, Option<String>, &'static str) {
        let label = if view.screen.compacting {
            self.t("正在压缩上下文", "Compacting context")
        } else {
            match view.snapshot.as_ref().map(|s| s.progress) {
                Some(Progress::Thinking) => self.t("思考中", "Thinking"),
                Some(Progress::Working) => self.t("工作中", "Working"),
                _ => self.t("等待回复", "Waiting for a reply"),
            }
        };
        match self.chat_engine(id, view) {
            Some(engine) => {
                let effort = engine
                    .effort
                    .map(|s| models::title(&s.to_ascii_lowercase()));
                (engine.model, effort, label)
            }
            None => (self.chat_tool(id).to_owned(), None, label),
        }
    }

    fn chat_composer(&self, id: u64, view: &View, p: Theme, cx: &Context<Self>) -> Div {
        if !view.alive {
            return self.chat_column(view).pb(px(12.)).child(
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
                .size(px(28.))
                .flex_none()
                .justify_center()
                .rounded_full()
                .bg(rgb(bg))
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(icon(glyph, 16., ink))
                .tooltip(p.tip(tip))
        };
        let send = if stop {
            round(
                "chat-stop",
                "Square",
                [STOP, 0xffffff],
                if view.inserted.is_empty() {
                    self.t("中断本轮（Esc）", "Interrupt (Esc)")
                } else {
                    self.t(
                        "中断本轮，并立即发出插队的消息（Esc）",
                        "Interrupt and send what jumped in now (Esc)",
                    )
                },
            )
            .on_click(cx.listener(move |ui, _, _, cx| ui.chat_interrupt(id, cx)))
        } else {
            let jump = view.working && self.chat_way(id) == Way::Jump;
            round(
                "chat-send",
                "ArrowUp",
                [p.primary, p.on_primary],
                if jump {
                    self.t(
                        "插队，当前步骤完成后就交给 CLI（回车）",
                        "Jump in after the current step (Enter)",
                    )
                } else if view.working {
                    self.t(
                        "排队，本轮结束后发送（回车）",
                        "Queue for after this turn (Enter)",
                    )
                } else {
                    self.t("发送（回车）", "Send (Enter)")
                },
            )
            .when(!ready, |el| el.opacity(0.4).cursor_default())
            .on_click(cx.listener(move |ui, _, _, cx| ui.chat_submit(id, false, cx)))
        };
        let hint = if view.card_input_active() {
            self.t(
                "请在上方卡片中输入回答",
                "Write your answer in the card above",
            )
            .to_owned()
        } else if view.screen.menu.is_some() {
            self.t("先回答上面的问题", "Answer the question above first")
                .to_owned()
        } else if view.screen.is_confirming() {
            self.t("请先确认上面的提示", "Confirm the prompt above first")
                .to_owned()
        } else {
            self.t(
                "下一步要做什么…（回车发送 · Shift+回车换行 · @ 引用文件）",
                "What's next? (Enter to send · Shift+Enter for a new line · @ for files)",
            )
            .to_owned()
        };
        let conv = self.chat_options();
        let lit = mix(p.panel, p.text, 8);
        let mode_tint = |raw: &str| {
            let lower = raw.to_ascii_lowercase();
            if lower.contains("bypass") {
                if p.light_surface() {
                    0xb45309
                } else {
                    0xe5a93c
                }
            } else if lower.contains("plan") {
                p.blue
            } else if lower.contains("accept") || lower.contains("auto") {
                p.accent
            } else {
                p.muted
            }
        };
        let bar = row()
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .relative()
                    .child(
                        row()
                            .id(("chat-add", id))
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(lit)))
                            .child(icon("CirclePlus", 16., p.muted))
                            .when(view.adding, |el| el.bg(rgb(lit)))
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
            .when(conv.quick_template_button, |el| {
                el.child(
                    row()
                        .id(("chat-templates", id))
                        .p(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(lit)))
                        .child(icon("BookOpen", 15., p.muted))
                        .tooltip(p.tip(self.t("提示词模板", "Prompt templates")))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            window.focus(&ui.focus, cx);
                            ui.focus_tab(id, cx);
                            ui.open_quick_templates(cx);
                        })),
                )
            })
            .when_some(view.screen.mode.as_deref(), |el, raw| {
                let mode = mode_name(raw);
                let tint = mode_tint(raw);
                let tip = if conv.compact_mode_badge {
                    format!(
                        "{mode} · {}",
                        self.t(
                            "点击切换审批模式（Shift+Tab）",
                            "Click to cycle permission mode (Shift+Tab)",
                        )
                    )
                } else {
                    self.t(
                        "切换审批模式（Shift+Tab）",
                        "Cycle permission mode (Shift+Tab)",
                    )
                    .to_owned()
                };
                el.child(
                    row()
                        .id(("chat-mode", id))
                        .h(px(26.))
                        .min_w_0()
                        .px(px(if conv.compact_mode_badge { 6. } else { 8. }))
                        .gap(px(4.))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(lit)))
                        .child(icon("ShieldCheck", 13., tint))
                        .when(!conv.compact_mode_badge, |el| {
                            el.child(
                                text(mode, 12., p.sub)
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM),
                            )
                        })
                        .tooltip(p.tip(tip))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.chat_press(id, "shift-tab", cx);
                        })),
                )
            })
            .child(div().flex_1())
            .children((!self.chat_footer_shows_context()).then(|| self.chat_context(id, view, p)).flatten())
            .children(self.chat_engine_chips(id, view, p, cx))
            .children(self.chat_other_way(id, view, p, cx))
            .child(send);
        let focused = self.active() == Some(id);
        let footer = self.chat_footer(id, view, p, cx);
        let bottom_pad = if footer.is_some() { 12. } else { 14. };
        self.chat_column(view).pb(px(bottom_pad)).child(
            div()
                .relative()
                .w_full()
                .min_w_0()
                .children(self.chat_perch(id, view, p, cx))
                .children(self.chat_dock(id, view, p, cx))
                .children(self.chat_mentions(id, view, p, cx))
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
                        .shadow(frame(focused, p))
                        .children(self.chat_running(id, view, p))
                        .child(
                            col()
                                .w_full()
                                .min_w_0()
                                .p(px(12.))
                                .gap(px(8.))
                                .children(self.chat_inserted(view, p))
                                .children(self.chat_queue(id, view, p, cx))
                                .child(self.chat_field(id, view, hint, p, cx))
                                .children(self.chat_card(id, view, p, cx))
                                .child(bar),
                        ),
                )
                .children(footer),
        )
    }

    /// 上下文用量。知道窗口大小时显示百分比，否则显示用了多少。
    fn chat_context(&self, id: u64, view: &View, p: Theme) -> Option<Stateful<Div>> {
        let usage = view.snapshot.as_ref().and_then(|snapshot| snapshot.usage);
        let percent = view.screen.context.map(u64::from).or_else(|| {
            let usage = usage?;
            Some((usage.used * 100 / usage.window?).min(100))
        });
        let used = usage.map(|usage| tokens(usage.used));
        let label = match (percent, &used) {
            (Some(percent), _) => format!("{percent}%"),
            (None, Some(used)) => used.clone(),
            (None, None) => return None,
        };
        let detail = match (used, usage.and_then(|usage| usage.window)) {
            (Some(used), Some(window)) => format!("{used} / {}", tokens(window)),
            (Some(used), None) => used,
            _ => label.clone(),
        };
        let ink = match percent {
            Some(90..) => p.red,
            Some(75..) => p.accent,
            _ => p.muted,
        };
        Some(
            row()
                .id(("chat-context", id))
                .flex_none()
                .gap(px(5.))
                .px(px(4.))
                .children(percent.map(|percent| {
                    div()
                        .w(px(26.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(mix(p.panel, p.text, 14)))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(percent as f32 / 100.))
                                .bg(rgb(ink)),
                        )
                }))
                .child(text(label, 11.5, ink))
                .tooltip(p.tip(format!("{} {detail}", self.t("上下文", "Context")))),
        )
    }

    /// 卡片顶上一条：正在执行的那一步与已用时间。
    /// 输入框顶上的一行：正在跑的步骤，或刚做完的那一步。
    fn chat_running(&self, id: u64, view: &View, p: Theme) -> Option<Stateful<Div>> {
        if self.chat_options().density == ProcessDensity::Concise {
            return None;
        }
        let snapshot = view.snapshot.as_ref().filter(|snapshot| {
            view.working && view.pending.is_none() && snapshot.progress == Progress::Working
        })?;
        let (item, step) = snapshot
            .items
            .iter()
            .rev()
            .take_while(|item| {
                !matches!(
                    item.body,
                    Body::Prompt {
                        inserted: false,
                        ..
                    }
                )
            })
            .find_map(|item| match &item.body {
                Body::Step(step) => Some((item, step)),
                _ => None,
            })?;
        let label = [
            step.label.as_str(),
            step.command.as_str(),
            step.name.as_str(),
        ]
        .into_iter()
        .find_map(|s| s.lines().next().filter(|s| !s.is_empty()))?;
        let command = step.action == Action::Command;
        let label = match (command, step.returned) {
            (true, true) => format!("{} {label}", self.t("已运行", "Ran")),
            (true, false) => format!("{} {label}", self.t("运行", "Running")),
            _ => format!("{} {label}", self.chat_verb(step)),
        };
        let strip = row()
            .id(("chat-running", id))
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(6.))
            .gap(px(8.))
            .rounded_t(px(15.))
            .border_b_1()
            .tooltip(p.tip(label.clone()));
        let words = |ink| text(label, 12., ink).flex_1().min_w_0().truncate();
        Some(match item.at.filter(|_| !step.returned) {
            Some(since) => strip
                .border_color(rgb(mix(p.line, p.accent, 35)))
                .bg(rgb(mix(p.panel, p.accent, 10)))
                .child(spinner(13., p.accent))
                .child(words(p.text))
                .child(ticking(("chat-running-clock", id), since, p)),
            None => strip
                .border_color(rgb(p.line))
                .bg(rgb(mix(p.panel, p.text, 3)))
                .child(icon(super::steps::glyph(step.action), 13., p.sub))
                .child(words(p.sub)),
        })
    }

    /// 「+」：引用文件，以及直接发给 CLI 的常用命令。
    fn chat_add_menu(&self, id: u64, p: Theme, cx: &Context<Self>) -> AnyElement {
        let commands = self.chat_cli(id).map_or(&[][..], |cli| cli.commands());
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
                        if view.screen.is_confirming() {
                            ui.show(
                                ui.t("请先确认上面的提示", "Confirm the prompt above first"),
                                cx,
                            );
                            return;
                        }
                        if view.screen.is_asking() {
                            ui.show(
                                ui.t("请先回答上面的问题", "Answer the question above first"),
                                cx,
                            );
                            return;
                        }
                    }
                    ui.chat_deliver(id, command.to_owned(), Way::Queue, cx);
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
    fn chat_breadth(&self, view: &View) -> f32 {
        let conv = self.chat_options();
        conv.width.resolve(view.width.get(), conv.custom_width)
    }

    fn chat_column(&self, view: &View) -> Div {
        col()
            .flex_none()
            .w_full()
            .min_w_0()
            .max_w(px(self.chat_breadth(view)))
            .mx_auto()
            .px(px(SIDE))
    }

    /// 鼠标悬浮在对话栏最左侧边缘时显示 120px 中间到两端渐变竖线，拖动可自定义宽窄。
    fn chat_width_handle(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let pane = view.width.get();
        if pane <= 0. {
            return None;
        }
        let area_w = (pane - TRACK).max(0.);
        let col_w = self.chat_breadth(view).min(area_w);
        let content_left = ((area_w - col_w) * 0.5).max(0.) + SIDE;
        let line_x = (content_left - 12.).max(6.);
        let strip_left = (line_x - 10.).max(0.);
        let dragging = self
            .preferences
            .chat_width_drag
            .is_some_and(|drag| drag.id == id);
        let visible = view.width_handle_hovered || dragging;
        let mid_alpha = if dragging { 0xf0 } else { 0xb8 };
        let line_w = if dragging { 3. } else { 2.5 };
        let offset_x = (line_x - strip_left - line_w * 0.5).max(0.);
        let (_, bounds_h) = view.width_handle_bounds.get();
        let line_top = handle_top(view.width_handle_y, bounds_h);
        let bounds_slot = view.width_handle_bounds.clone();
        let fade = |from: u32, to: u32| {
            gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(rgba((p.accent << 8) | from), 0.),
                gpui::linear_color_stop(rgba((p.accent << 8) | to), 1.),
            )
        };
        let pill = dragging.then(|| {
            text(format!("{}px", self.chat_options().custom_width), 11., p.text)
                .absolute()
                .top(px(49.))
                .left(px(line_w + 8.))
                .whitespace_nowrap()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .shadow_sm()
        });
        Some(
            div()
                .id(("chat-width-handle", id))
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(strip_left))
                .w(px(22.))
                .cursor(CursorStyle::ResizeLeftRight)
                .child(
                    canvas(
                        move |bounds, _, _| {
                            bounds_slot.set((
                                f32::from(bounds.origin.y),
                                f32::from(bounds.size.height),
                            ));
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .when(visible, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(line_top))
                            .left(px(offset_x))
                            .w(px(line_w))
                            .h(px(HANDLE_HEIGHT))
                            .child(
                                col()
                                    .relative()
                                    .size_full()
                                    .child(
                                        col()
                                            .size_full()
                                            .rounded_full()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(HANDLE_HEIGHT * 0.5))
                                                    .bg(fade(0x00, mid_alpha)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(HANDLE_HEIGHT * 0.5))
                                                    .bg(fade(mid_alpha, 0x00)),
                                            ),
                                    )
                                    .children(pill),
                            ),
                    )
                })
                .on_hover(cx.listener(move |ui, over: &bool, window, cx| {
                    let dragging_this = ui
                        .preferences
                        .chat_width_drag
                        .is_some_and(|drag| drag.id == id);
                    let pos_y = f32::from(window.mouse_position().y);
                    if let Some(view) = ui.chat_mut(id) {
                        let next_y = if *over {
                            Some(pos_y - view.width_handle_bounds.get().0)
                        } else if dragging_this {
                            view.width_handle_y
                        } else {
                            None
                        };
                        if view.width_handle_hovered != *over || view.width_handle_y != next_y {
                            view.width_handle_hovered = *over;
                            view.width_handle_y = next_y;
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_move(cx.listener(move |ui, e: &MouseMoveEvent, _, cx| {
                    if let Some(view) = ui.chat_mut(id)
                        && view.width_handle_hovered
                    {
                        let local_y = f32::from(e.position.y) - view.width_handle_bounds.get().0;
                        if view
                            .width_handle_y
                            .is_none_or(|prev| (prev - local_y).abs() >= 1.)
                        {
                            view.width_handle_y = Some(local_y);
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&ui.focus, cx);
                        ui.focus_tab(id, cx);
                        if let Some(view) = ui.chat_mut(id) {
                            let top = view.width_handle_bounds.get().0;
                            view.width_handle_y = Some(f32::from(e.position.y) - top);
                        }
                        ui.preferences.chat_width_drag = Some(WidthDrag {
                            id,
                            start_x: f32::from(e.position.x),
                            start_width: col_w,
                            area_width: area_w,
                            moved: false,
                        });
                        cx.notify();
                    }),
                ),
        )
    }

    pub(crate) fn resize_chat_width(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(mut drag) = self.preferences.chat_width_drag else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.finish_chat_width_resize(cx);
            return;
        }
        let mut y_changed = false;
        if let Some(view) = self.chat_mut(drag.id) {
            let local_y = f32::from(e.position.y) - view.width_handle_bounds.get().0;
            if view
                .width_handle_y
                .is_none_or(|prev| (prev - local_y).abs() >= 1.)
            {
                view.width_handle_y = Some(local_y);
                y_changed = true;
            }
        }
        let dx = f32::from(e.position.x) - drag.start_x;
        if !drag.moved && dx.abs() <= 2. {
            if y_changed {
                cx.notify();
            }
            return;
        }
        drag.moved = true;
        self.preferences.chat_width_drag = Some(drag);
        let next = drag_width(drag.start_width, dx, drag.area_width);
        let changed = {
            let conv = self.prefs.appearance.conversation_mut();
            let prev = (conv.width, conv.custom_width);
            conv.width = ChatWidth::Custom;
            conv.custom_width = next;
            (conv.width, conv.custom_width) != prev
        };
        if changed {
            self.remeasure_chats();
        }
        if changed || y_changed {
            cx.notify();
        }
    }

    pub(crate) fn finish_chat_width_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.preferences.chat_width_drag.take() {
            if let Some(view) = self.chat_mut(drag.id)
                && !view.width_handle_hovered
            {
                view.width_handle_y = None;
            }
            if drag.moved {
                self.save();
            }
            cx.notify();
        }
    }
}

/// 例：`950`、`31K`、`1.2M`。
fn tokens(count: u64) -> String {
    match count {
        0..1000 => count.to_string(),
        1000..1_000_000 => format!("{}K", (count + 500) / 1000),
        _ => format!("{:.1}M", count as f64 / 1_000_000.),
    }
}

/// 每秒走一格的计时，不另开定时器。
pub(super) fn ticking(id: (&'static str, u64), since: i64, p: Theme) -> impl IntoElement {
    div().flex_none().with_animation(
        id,
        Animation::new(Duration::from_secs(1))
            .repeat()
            .with_max_fps(1.),
        move |el, _| el.child(text(timeline::duration(super::now() - since), 12., p.muted)),
    )
}

/// 居中对齐时左缘向右移 `dx`，等价于总宽缩窄 `2 * dx`。
fn drag_width(start_width: f32, dx: f32, area_width: f32) -> u16 {
    let min_w = f32::from(MIN_CUSTOM_WIDTH);
    let max_w = area_width.clamp(min_w, f32::from(MAX_CUSTOM_WIDTH));
    (start_width - 2. * dx).clamp(min_w, max_w).round() as u16
}

/// 状态行写的是「accept edits on」，只留名称。
fn mode_name(raw: &str) -> String {
    let name = raw.strip_suffix(" on").unwrap_or(raw);
    let mut chars = name.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}

/// 输入卡外面的影子。光标在里面时再贴一圈浅光，尺寸不变，内容不会挪动。
fn frame(focused: bool, p: Theme) -> Vec<BoxShadow> {
    let light = p.light_surface();
    let shadow = |color: u32, down: f32, blur: f32, spread: f32| BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(down)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    let depth = shadow(if light { 0x0f } else { 0x38 }, 2., 12., 0.);
    if focused {
        vec![shadow(p.accent << 8 | 0x1f, 0., 0., 3.), depth]
    } else {
        vec![depth]
    }
}

fn handle_top(local_y: Option<f32>, height: f32) -> f32 {
    let max_top = (height - HANDLE_HEIGHT).max(0.);
    match local_y {
        Some(y) => (y - HANDLE_HEIGHT * 0.5).clamp(0., max_top),
        None => max_top * 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_grows_with_the_window_up_to_a_limit() {
        assert_eq!(ChatWidth::Narrow.resolve(0., 1160), 820.);
        assert_eq!(ChatWidth::Narrow.resolve(933., 1160), 820.);
        assert_eq!(ChatWidth::Narrow.resolve(3800., 1160), 980.);

        assert_eq!(ChatWidth::Standard.resolve(0., 1160), 860.);
        assert_eq!(ChatWidth::Standard.resolve(933., 1160), 860.);
        let full = ChatWidth::Standard.resolve(1674., 1160);
        assert!(full > 1400. && full < 1674.);
        assert_eq!(ChatWidth::Standard.resolve(3800., 1160), 1560.);

        assert_eq!(ChatWidth::Wide.resolve(0., 1160), 1560.);
        assert_eq!(ChatWidth::Wide.resolve(1200., 1160), 1200.);
        assert_eq!(ChatWidth::Wide.resolve(2400., 1160), 2400.);

        assert_eq!(ChatWidth::Custom.resolve(2400., 1100), 1100.);
        assert_eq!(
            ChatWidth::Custom.resolve(2400., 200),
            f32::from(MIN_CUSTOM_WIDTH)
        );
    }

    #[test]
    fn dragging_left_edge_resizes_symmetrically_within_bounds() {
        assert_eq!(drag_width(980., -60., 1400.), 1100);
        assert_eq!(drag_width(980., 50., 1400.), 880);
        assert_eq!(drag_width(980., -500., 1400.), 1400);
        assert_eq!(drag_width(980., 400., 1400.), MIN_CUSTOM_WIDTH);
    }

    #[test]
    fn handle_top_centers_around_cursor_within_pane_bounds() {
        assert_eq!(handle_top(None, 600.), 240.);
        assert_eq!(handle_top(Some(250.), 600.), 190.);
        assert_eq!(handle_top(Some(10.), 600.), 0.);
        assert_eq!(handle_top(Some(580.), 600.), 480.);
        assert_eq!(handle_top(Some(40.), 80.), 0.);
    }
}
