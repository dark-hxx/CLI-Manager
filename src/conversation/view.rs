//! 对话视图的界面：时间线、CLI 的提问、运行状态与输入卡片。
use super::{
    Fold, QueueAction, View,
    feed::Snapshot,
    record::{Body, Item, Progress, Tone},
    timeline::{self, Row, Shape},
};
use crate::{
    files::{FileDrag, markdown_blocks::Block},
    model::Tool,
    settings::mix,
    style::*,
    workspace::Workspace,
};
use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, Div, ElementId, ExternalPaths,
    FollowMode, FontWeight, Stateful, Transformation, div, list, percentage, prelude::*, px,
    relative, rgb,
};
use std::{ops::Range, sync::Arc, time::Duration};

const COLUMN: f32 = 820.;
const SIDE: f32 = 14.;
/// 列表右侧滚动条的宽度。下方的卡片同样让出，左右边缘才对得齐。
const TRACK: f32 = 8.;
const PROMPT_LINES: usize = 14;
const PROMPT_CHARS: usize = 1200;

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

/// `claude-opus-5-6-20260801` → `Opus 5.6`；认不出的照原样显示。
fn model_label(raw: &str) -> String {
    let name = raw.rsplit('/').next().unwrap_or(raw);
    let name = name.split('[').next().unwrap_or(name);
    let Some(rest) = name.strip_prefix("claude-") else {
        return name.to_owned();
    };
    let mut words = Vec::new();
    let mut version = Vec::new();
    for part in rest.split('-') {
        if part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit()) {
            version.push(part);
        } else if !part.bytes().all(|b| b.is_ascii_digit()) {
            let mut chars = part.chars();
            words.extend(
                chars
                    .next()
                    .map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())),
            );
        }
    }
    if !version.is_empty() {
        words.push(version.join("."));
    }
    words.join(" ")
}

fn clock(at: Option<i64>) -> String {
    at.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// 太长的提问先收起；没有省略时返回 None。
fn head(text: &str) -> Option<String> {
    let mut out: String = text
        .lines()
        .take(PROMPT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if let Some((at, _)) = out.char_indices().nth(PROMPT_CHARS) {
        out.truncate(at);
    }
    (out.len() < text.trim_end().len()).then(|| out + "…")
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
            let effort = snapshot.and_then(|s| s.effort.as_deref());
            match effort {
                Some(effort) => format!("{} · {effort}", model_label(model)),
                None => model_label(model),
            }
        });
        let header = row()
            .flex_none()
            .h(px(34.))
            .gap(px(8.))
            .px(px(4.))
            .child(
                text(model.unwrap_or_default(), 12., p.muted)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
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
        base.on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                ui.focus_tab(id, cx);
            }),
        )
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
                .children(self.chat_jump(id, view, p, cx)),
        )
        .child(
            col()
                .flex_none()
                .w_full()
                .min_w_0()
                .pr(px(TRACK))
                .children(self.chat_pending(view, p))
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
            .child(
                row()
                    .size(px(48.))
                    .justify_center()
                    .rounded(px(14.))
                    .bg(rgb(mix(p.bg, p.accent, 12)))
                    .child(icon("MessageSquare", 22., p.accent)),
            )
            .child(
                text(title, 14., p.text)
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
        let live = view.working && index + 1 == snapshot.rows.len();
        // 提问与回复下方已给悬停按钮留了位置。
        let roomy = match &shape {
            Shape::One(at) => !matches!(
                snapshot.item(*at).map(|item| &item.body),
                Some(Body::Prompt { .. } | Body::Reply { .. })
            ),
            Shape::Steps(_) => true,
            Shape::Turn { .. } => false,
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
                    .when(index == 0, |el| el.pt(px(10.)))
                    .pb(px(if roomy { 14. } else { 3. }))
                    .child(body),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_item(
        &self,
        id: u64,
        view: &View,
        index: usize,
        item: &Item,
        live: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        match &item.body {
            Body::Prompt {
                text: body,
                images,
                inserted,
            } => self.chat_prompt(id, view, index, item, body, *images, *inserted, p, cx),
            Body::Reply {
                text: body, blocks, ..
            } => self.chat_reply(id, item, body, blocks, p, cx),
            Body::Thought { text: body, ms } => {
                if !self.chat_setting("showThinking") {
                    return div();
                }
                let key = item.id;
                let open = !body.is_empty() && view.folded(Fold::Thought, key, false);
                let label = match ms {
                    Some(ms) => format!(
                        "{} {}",
                        self.t("思考了", "Thought for"),
                        timeline::duration(*ms)
                    ),
                    None if live => self.t("思考中", "Thinking").into(),
                    None => self.t("思考", "Thought").into(),
                };
                col()
                    .w_full()
                    .min_w_0()
                    .pl(px(9.))
                    .gap(px(5.))
                    .border_l_2()
                    .border_color(rgb(p.line))
                    .child(
                        row()
                            .id(("chat-thought", key as usize))
                            .gap(px(6.))
                            .child(icon("Sparkles", 12., p.muted))
                            .child(text(label, 12., p.sub))
                            .when(!body.is_empty(), |el| {
                                el.cursor_pointer()
                                    .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.chat_fold(id, index, Fold::Thought, key, !open);
                                        cx.notify();
                                    }))
                            }),
                    )
                    .when(open, |el| {
                        el.child(
                            text(body.clone(), 12.5, p.sub)
                                .line_height(px(20.))
                                .whitespace_normal(),
                        )
                    })
            }
            Body::Step(_) => div(),
            Body::Command { text: body, output } => {
                let mono = self.prefs.appearance.mono_font().to_owned();
                col()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.))
                    .when(!body.is_empty(), |el| {
                        el.child(
                            row().justify_end().child(
                                row()
                                    .min_w_0()
                                    .max_w(relative(0.86))
                                    .gap(px(6.))
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgb(p.line))
                                    .child(icon("SquareTerminal", 12., p.muted))
                                    .child(
                                        text(body.clone(), 12., p.sub)
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone()),
                                    ),
                            ),
                        )
                    })
                    .when(!output.is_empty(), |el| {
                        el.child(
                            text(output.clone(), 12., p.sub)
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(7.))
                                .bg(rgb(mix(p.bg, p.text, 5)))
                                .font_family(mono)
                                .line_height(px(18.))
                                .whitespace_normal(),
                        )
                    })
            }
            Body::Mark(tone, body) => self.chat_mark(*tone, body, p),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_prompt(
        &self,
        id: u64,
        view: &View,
        index: usize,
        item: &Item,
        raw: &str,
        images: usize,
        inserted: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let key = item.id;
        let body = view.composer.compact(raw);
        let short = head(&body);
        let long = short.is_some();
        let open = view.folded(Fold::Prompt, key, false);
        let shown = short.filter(|_| !open).unwrap_or(body);
        let group = format!("chat-prompt-{key}");
        let (copy, again) = (raw.to_owned(), raw.to_owned());
        let action = |name: &'static str, glyph: &'static str, tip: &'static str| {
            p.icon_button((name, key as usize), glyph)
                .size(px(22.))
                .tooltip(p.tip(tip))
        };
        col()
            .group(group.clone())
            .w_full()
            .min_w_0()
            .items_end()
            .child(
                bubble(p)
                    .when(inserted, |el| {
                        el.child(text(
                            self.t("工作途中插入", "Sent while working"),
                            11.,
                            p.muted,
                        ))
                    })
                    .when(images > 0, |el| {
                        el.child(
                            row()
                                .gap(px(5.))
                                .child(icon("ScanLine", 12., p.muted))
                                .child(text(
                                    format!("{} {images}", self.t("图片", "Images")),
                                    12.,
                                    p.sub,
                                )),
                        )
                    })
                    .when(!shown.is_empty(), |el| el.child(shown))
                    .when(long, |el| {
                        el.child(
                            text(
                                if open {
                                    self.t("收起", "Collapse")
                                } else {
                                    self.t("展开", "Show all")
                                },
                                12.,
                                p.accent,
                            )
                            .id(("chat-prompt-fold", key as usize))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.chat_fold(id, index, Fold::Prompt, key, !open);
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
            .child(
                // 位置一直留着，悬停时下面的内容不会跳。
                row()
                    .h(px(22.))
                    .gap(px(2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(text(clock(item.at), 11., p.muted).mr(px(3.)))
                    .child(
                        action("chat-copy", COPY, self.t("复制", "Copy")).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                ui.show(ui.t("消息已复制", "Message copied"), cx);
                            },
                        )),
                    )
                    .when(view.alive, |el| {
                        el.child(
                            action(
                                "chat-again",
                                PEN,
                                self.t("放回输入框编辑", "Edit in the message box"),
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    if let Some(view) = ui.chat_mut(id) {
                                        view.composer.restore(again.clone());
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    }),
            )
    }

    fn chat_reply(
        &self,
        id: u64,
        item: &Item,
        raw: &str,
        blocks: &[Block],
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let key = item.id;
        let group = format!("chat-reply-{key}");
        let copy = raw.to_owned();
        // 正文用正常文字色，代码底色随终端配色。
        let look = Theme {
            sub: p.text,
            rail: mix(p.bg, p.text, 5),
            hover: mix(p.bg, p.text, 9),
            ..p
        };
        let body = blocks.iter().enumerate().map(|(index, block)| {
            let part = block.render_compact(index, 14., look, cx);
            let Some(code) = block.code().map(str::to_owned) else {
                return part.into_any_element();
            };
            let name = format!("chat-code-{key}-{index}");
            div()
                .group(name.clone())
                .relative()
                .w_full()
                .min_w_0()
                .child(part)
                .child(
                    p.icon_button(("chat-code-copy", index), COPY)
                        .absolute()
                        .top(px(8.))
                        .right(px(6.))
                        .size(px(24.))
                        .bg(rgb(p.panel))
                        .invisible()
                        .group_hover(name, |s| s.visible())
                        .tooltip(p.tip(self.t("复制代码", "Copy code")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                            ui.show(ui.t("代码已复制", "Code copied"), cx);
                        })),
                )
                .into_any_element()
        });
        col()
            .group(group.clone())
            .w_full()
            .min_w_0()
            // 链接与表格的编号只在一条回复里唯一。
            .child(
                col()
                    .id(("chat-md", (id << 32 | key) as usize))
                    .w_full()
                    .min_w_0()
                    .children(body),
            )
            .child(
                row()
                    .h(px(22.))
                    .gap(px(2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(
                        p.icon_button(("chat-reply-copy", key as usize), COPY)
                            .size(px(22.))
                            .tooltip(p.tip(self.t("复制 Markdown", "Copy Markdown")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                ui.show(ui.t("回复已复制", "Reply copied"), cx);
                            })),
                    )
                    .child(text(clock(item.at), 11., p.muted)),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_turn(
        &self,
        id: u64,
        view: &View,
        snapshot: &Snapshot,
        index: usize,
        key: u64,
        process: Range<usize>,
        reply: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let items = &snapshot.items;
        let Some(answer) = snapshot.item(reply) else {
            return div();
        };
        let open = view.folded(Fold::Turn, key, false);
        let summary = timeline::summary(items, process.clone());
        let spent = timeline::spent(items, &process, reply);
        let actions = self.chat_actions(&summary);
        let body = match &answer.body {
            Body::Reply { text, blocks, .. } => self.chat_reply(id, answer, text, blocks, p, cx),
            _ => div(),
        };
        let inner = |row: Row| match row.shape {
            Shape::Steps(range) => self.chat_steps(id, view, index, range, false, p, cx),
            Shape::One(at) => match snapshot.item(at) {
                Some(item) => self.chat_item(id, view, index, item, false, p, cx),
                None => div(),
            },
            Shape::Turn { .. } => div(),
        };
        col()
            .w_full()
            .min_w_0()
            .gap(px(9.))
            .when(!process.is_empty(), |el| {
                el.child(
                    row()
                        .id(("chat-turn", key as usize))
                        .w_full()
                        .min_w_0()
                        .h(px(24.))
                        .gap(px(7.))
                        .cursor_pointer()
                        .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                        .child(
                            text(
                                match spent {
                                    Some(ms) => format!(
                                        "{} {}",
                                        self.t("工作了", "Worked for"),
                                        timeline::duration(ms)
                                    ),
                                    None => self.t("本轮过程", "Steps").into(),
                                },
                                12.,
                                p.sub,
                            )
                            .flex_none(),
                        )
                        .when(!open && !actions.is_empty(), |el| {
                            el.child(
                                text(actions, 11., p.muted)
                                    .min_w_0()
                                    .truncate()
                                    .px(px(7.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(p.line)),
                            )
                        })
                        .children(super::steps::changes(summary.added, summary.removed, p))
                        .when(summary.failed > 0, |el| {
                            el.child(
                                text(
                                    format!("{} {}", summary.failed, self.t("失败", "failed")),
                                    11.,
                                    p.red,
                                )
                                .flex_none(),
                            )
                        })
                        .child(div().flex_1().min_w(px(12.)).h(px(1.)).bg(rgb(p.line)))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.chat_fold(id, index, Fold::Turn, key, !open);
                            cx.notify();
                        })),
                )
            })
            .map(|el| {
                if open {
                    el.children(
                        timeline::split(items, process.clone())
                            .into_iter()
                            .map(inner),
                    )
                } else {
                    el.children(
                        items[process.clone()]
                            .iter()
                            .filter(|item| timeline::notable(item))
                            .map(|item| self.chat_item(id, view, index, item, false, p, cx)),
                    )
                }
            })
            .child(body)
    }

    fn chat_mark(&self, tone: Tone, body: &str, p: Theme) -> Div {
        let line = || div().flex_1().h(px(1.)).bg(rgb(p.line));
        let divider = |label: String| {
            row()
                .w_full()
                .gap(px(10.))
                .child(line())
                .child(text(label, 11.5, p.muted).flex_none())
                .child(line())
        };
        let (glyph, ink) = match tone {
            Tone::Compact => {
                let label = self.t("上下文已压缩", "Context compacted");
                return divider(if body.is_empty() {
                    label.into()
                } else {
                    format!("{label} · {body}")
                });
            }
            Tone::Stopped => return divider(self.t("已中断", "Interrupted").into()),
            Tone::Error => ("AlertTriangle", p.red),
            Tone::Retry => (REFRESH, p.accent),
            Tone::Notice => ("Info", p.sub),
            Tone::Task => ("SquareTerminal", p.sub),
        };
        row()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(px(8.))
            .px(px(11.))
            .py(px(8.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(if tone == Tone::Error {
                mix(p.bg, p.red, 40)
            } else {
                p.line
            }))
            .when(tone == Tone::Error, |el| el.bg(rgb(mix(p.bg, p.red, 8))))
            .child(icon(glyph, 13., ink).mt(px(3.)))
            .child(
                text(
                    body.to_owned(),
                    12.5,
                    if tone == Tone::Error { p.red } else { p.sub },
                )
                .flex_1()
                .min_w_0()
                .line_height(px(19.))
                .whitespace_normal(),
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
                .bottom(px(10.))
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
    fn chat_pending(&self, view: &View, p: Theme) -> Option<Div> {
        let pending = view.pending.as_ref()?;
        Some(
            column().items_end().pb(px(8.)).child(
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
        Some(column().pb(px(10.)).child(card))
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
        let since = view.since()?;
        Some(
            row().justify_center().pb(px(7.)).child(
                row()
                    .gap(px(8.))
                    .px(px(13.))
                    .h(px(30.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(mix(p.line, p.accent, 25)))
                    .bg(rgb(mix(p.bg, p.accent, 8)))
                    .child(spinner(("chat-status", id), 13., p.accent))
                    .child(text(name, 12., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(label, 12., p.sub))
                    .child(
                        div().with_animation(
                            ("chat-clock", id),
                            Animation::new(Duration::from_secs(1))
                                .repeat()
                                .with_max_fps(1.),
                            move |el, _| {
                                el.child(text(
                                    timeline::duration(super::now() - since),
                                    12.,
                                    p.muted,
                                ))
                            },
                        ),
                    ),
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
        let hint = if view.screen.menu.is_some() {
            self.t("先回答上面的问题", "Answer the question above first")
        } else {
            self.t(
                "输入消息，回车发送，Shift+回车换行",
                "Message. Enter to send, Shift+Enter for a new line",
            )
        };
        let bar = row()
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .child(
                p.icon_button(("chat-add", id), ADD)
                    .tooltip(p.tip(self.t("引用本机文件…", "Reference local files…")))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.chat_pick_files(id, cx))),
            )
            .when_some(view.screen.mode.clone(), |el, mode| {
                el.child(
                    p.button(("chat-mode", id), "")
                        .h(px(24.))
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
        column()
            .pb(px(12.))
            .children(self.chat_status(id, view, p))
            .child(
                col()
                    .w_full()
                    .min_w_0()
                    .p(px(12.))
                    .gap(px(8.))
                    .rounded(px(15.))
                    .border_1()
                    .border_color(rgb(if self.active() == Some(id) {
                        mix(p.line, p.accent, 55)
                    } else {
                        p.line
                    }))
                    .bg(rgb(p.panel))
                    .shadow_sm()
                    .children(self.chat_queue(id, view, p, cx))
                    .child(self.chat_field(id, view, hint, p, cx))
                    .child(bar),
            )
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

fn column() -> Div {
    col()
        .flex_none()
        .w_full()
        .min_w_0()
        .max_w(px(COLUMN))
        .mx_auto()
        .px(px(SIDE))
}

fn bubble(p: Theme) -> Div {
    col()
        .min_w_0()
        .max_w(relative(0.86))
        .gap(px(4.))
        .px(px(14.))
        .py(px(9.))
        .rounded(px(14.))
        .rounded_br(px(4.))
        .border_1()
        .border_color(rgb(mix(p.line, p.accent, 18)))
        .bg(rgb(mix(p.bg, p.accent, 9)))
        .text_size(px(14.))
        .line_height(px(22.))
        .text_color(rgb(p.text))
        .whitespace_normal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_read_like_the_cli_shows_them() {
        for (raw, label) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-sonnet-5-6-20261001", "Sonnet 5.6"),
            ("api/claude-haiku-5-5[1m]", "Haiku 5.5"),
            ("gpt-6-codex", "gpt-6-codex"),
        ] {
            assert_eq!(model_label(raw), label);
        }
    }

    #[test]
    fn only_long_prompts_are_shortened() {
        assert_eq!(head("一行\n两行"), None);
        let many = "行\n".repeat(PROMPT_LINES + 1);
        assert_eq!(head(&many).unwrap().lines().count(), PROMPT_LINES);
        let wide = head(&"字".repeat(PROMPT_CHARS + 5)).unwrap();
        assert_eq!(wide.chars().count(), PROMPT_CHARS + 1);
    }
}
