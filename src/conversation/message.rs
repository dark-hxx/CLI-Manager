//! 时间线里的各种内容：提问、回复、思考、本地命令、提示，以及收起过程的一轮。
use super::{
    Fold, View,
    feed::Snapshot,
    markdown::{self, Block},
    timeline::{self, Shape},
};
use crate::{
    cli::{
        log::{Body, Item, Tone},
        picture::{Picture, without},
    },
    settings::{ChatWidth, ProcessDensity, mix},
    style::*,
    workspace::Workspace,
};
use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, Div, FontWeight, MouseButton,
    Stateful, div, ease_out_quint, prelude::*, px, relative, rgb,
};
use std::{ops::Range, time::Duration};

const PROMPT_LINES: usize = 14;
const PROMPT_CHARS: usize = 1200;
const BODY: f32 = 14.;
/// 这么久以内写下的内容才淡入，翻看旧内容时不重复播放。
const FRESH: i64 = 4000;

pub(super) fn clock(at: Option<i64>) -> String {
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

pub(super) fn prompt_parts(
    view: &View,
    item: &Item,
    picture_word: &str,
) -> (String, Vec<Picture>, bool, bool, bool) {
    let Body::Prompt {
        text: raw,
        pictures,
        inserted,
    } = &item.body
    else {
        return (String::new(), Vec::new(), false, false, true);
    };
    // 图片的内容晚一行才写进记录，在那之前先用输入框里的那份。
    let mut pictures = pictures.clone();
    for ours in view.composer.pictures(raw) {
        if !pictures.iter().any(|known| known.mention == ours.mention) {
            pictures.push(ours);
        }
    }
    let body = without(raw, &pictures);
    let body = view.composer.readable(&body, picture_word);
    let short = head(&body);
    let long = short.is_some();
    let open = view.folded(Fold::Prompt, item.id, false);
    let shown = short.filter(|_| !open).unwrap_or(body);
    let empty = shown.is_empty() && !*inserted;
    (shown, pictures, long, open, empty)
}

/// 你的消息：右下角收成小尾巴，底色是文字色的淡层，不抢主题色。
pub(super) fn bubble(p: Theme) -> Div {
    col()
        .min_w_0()
        .max_w(relative(0.86))
        .gap(px(4.))
        .px(px(14.))
        .py(px(9.))
        .rounded(px(14.))
        .rounded_br(px(4.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(mix(p.bg, p.text, 7)))
        .text_size(gpui::rems(BODY / 16.))
        .line_height(gpui::rems(23. / 16.))
        .text_color(rgb(p.text))
        .whitespace_normal()
}

/// 悬停或常驻的小动作：图标加文字。
fn action(
    id: (&'static str, usize),
    glyph: &'static str,
    label: &'static str,
    p: Theme,
) -> Stateful<Div> {
    row()
        .id(id)
        .h(px(20.))
        .px(px(5.))
        .gap(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 8))))
        .child(icon(glyph, 12., p.muted))
        .child(text(label, 11., p.muted))
}

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chat_item(
        &self,
        id: u64,
        view: &View,
        index: usize,
        item: &Item,
        live: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let key = item.id;
        match &item.body {
            Body::Prompt { .. } => self.chat_prompt(id, view, index, item, p, cx),
            Body::Reply { blocks, .. } => self.chat_markdown(id, view, index, key, blocks, p, cx),
            Body::Thought { text: body, ms } => {
                let density = self.chat_options().density;
                if !density.shows_thinking() {
                    return div();
                }
                let open = !body.is_empty()
                    && view.folded(Fold::Thought, key, density == ProcessDensity::Detailed);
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
                    .ml(px(2.))
                    .pl(px(10.))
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
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(gpui::rems(12.5 / 16.))
                                .line_height(gpui::rems(20. / 16.))
                                .text_color(rgb(p.muted))
                                .whitespace_normal()
                                .child(markdown::plain_selectable(
                                    id,
                                    view,
                                    index,
                                    key,
                                    0,
                                    body.clone(),
                                    p,
                                    cx,
                                )),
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
                                        div()
                                            .min_w_0()
                                            .text_size(gpui::rems(12. / 16.))
                                            .text_color(rgb(p.sub))
                                            .truncate()
                                            .font_family(mono.clone())
                                            .child(markdown::plain_selectable(
                                                id,
                                                view,
                                                index,
                                                key,
                                                0,
                                                body.clone(),
                                                p,
                                                cx,
                                            )),
                                    ),
                            ),
                        )
                    })
                    .when(!output.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(11.))
                                .py(px(9.))
                                .rounded(px(9.))
                                .border_1()
                                .border_color(rgb(p.line))
                                .bg(rgb(mix(p.bg, p.text, 3)))
                                .font_family(mono)
                                .text_size(gpui::rems(12. / 16.))
                                .line_height(gpui::rems(18. / 16.))
                                .text_color(rgb(p.sub))
                                .whitespace_normal()
                                .child(markdown::plain_selectable(
                                    id,
                                    view,
                                    index,
                                    key,
                                    1,
                                    output.clone(),
                                    p,
                                    cx,
                                )),
                        )
                    })
            }
            Body::Mark(tone, body) => self.chat_mark(id, view, index, key, *tone, body, p, cx),
        }
    }

    fn chat_prompt(
        &self,
        id: u64,
        view: &View,
        index: usize,
        item: &Item,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Body::Prompt {
            text: raw,
            inserted,
            ..
        } = &item.body
        else {
            return div();
        };
        let key = item.id;
        let (shown, pictures, long, open, empty) =
            prompt_parts(view, item, self.picture_word());
        let group = format!("chat-prompt-{key}");
        let (copy, again) = (raw.clone(), raw.clone());
        let gallery = self.chat_gallery("chat-image", key, &pictures, p, cx);
        col()
            .group(group.clone())
            .w_full()
            .min_w_0()
            .items_end()
            .gap(px(6.))
            .children(gallery.map(|el| el.justify_end()))
            .when(!empty, |el| {
                el.child(
                    bubble(p)
                        .when(*inserted, |el| {
                            el.child(text(
                                self.t("工作途中插入", "Sent while working"),
                                11.,
                                p.muted,
                            ))
                        })
                        .when(!shown.is_empty(), |el| {
                            el.child(markdown::plain_selectable(
                                id, view, index, key, 0, shown, p, cx,
                            ))
                        })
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
            })
            .child(
                // 位置一直留着，悬停时下面的内容不会跳。
                row()
                    .h(px(22.))
                    .gap(px(2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(text(clock(item.at), 11., p.muted).mr(px(3.)))
                    .child(
                        action(("chat-copy", key as usize), COPY, self.t("复制", "Copy"), p)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                ui.show(ui.t("消息已复制", "Message copied"), cx);
                            })),
                    )
                    .when(view.alive, |el| {
                        el.child(
                            action(
                                ("chat-again", key as usize),
                                PEN,
                                self.t("编辑重发", "Edit and resend"),
                                p,
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.chat_again(id, &again, &pictures, cx);
                                },
                            )),
                        )
                    }),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_markdown(
        &self,
        id: u64,
        view: &View,
        row_ix: usize,
        key: u64,
        blocks: &[Block],
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        div().w_full().min_w_0().child(markdown::render_blocks(
            self, id, view, row_ix, key, blocks, p, cx,
        ))
    }

    /// 一轮：模型与用时、收起的过程、答复、成果，以及回复下方的操作。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn chat_turn(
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
        let Body::Reply {
            text: raw,
            blocks,
            by,
            ..
        } = &answer.body
        else {
            return div();
        };
        let density = self.chat_options().density;
        let spent = timeline::spent(items, &process, reply);
        let copy = raw.clone();
        let home = snapshot
            .rounds
            .iter()
            .rev()
            .find(|round| round.row < index)
            .map(|round| round.row);
        col()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .children(
                timeline::parts(items, process.clone())
                    .into_iter()
                    .flat_map(|part| match part {
                        timeline::Part::Inserted(at) => snapshot
                            .item(at)
                            .map(|item| {
                                self.chat_item(id, view, index, item, false, p, cx)
                                    .into_any_element()
                            })
                            .into_iter()
                            .collect(),
                        timeline::Part::Process(seg) => self.chat_turn_segment(
                            id,
                            view,
                            snapshot,
                            index,
                            key,
                            &process,
                            seg,
                            reply,
                            by.as_deref(),
                            density,
                            p,
                            cx,
                        ),
                    }),
            )
            .child(self.chat_markdown(id, view, index, answer.id, blocks, p, cx))
            .children(self.chat_outcome(id, view, index, key, items, process, p, cx))
            .child(
                row()
                    .h(px(22.))
                    .ml(px(-5.))
                    .gap(px(2.))
                    .child(
                        action(
                            ("chat-reply-copy", key as usize),
                            COPY,
                            self.t("复制", "Copy"),
                            p,
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            ui.show(ui.t("回复已复制", "Reply copied"), cx);
                        })),
                    )
                    .when_some(home, |el, home| {
                        el.child(
                            action(
                                ("chat-reply-home", key as usize),
                                "ArrowUp",
                                self.t("提问", "Question"),
                                p,
                            )
                            .tooltip(
                                p.tip(self.t("回到这一轮的提问", "Go to this turn's question")),
                            )
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.chat_reveal(id, home, cx)),
                            ),
                        )
                    })
                    .child(
                        text(
                            match spent {
                                Some(ms) => {
                                    format!("{} · {}", clock(answer.at), timeline::duration(ms))
                                }
                                None => clock(answer.at),
                            },
                            11.,
                            p.muted,
                        )
                        .ml(px(4.)),
                    ),
            )
    }

    /// 收起或展开的一段工作过程；轮内含中途插话时，前后各段单独收放与计时。
    #[allow(clippy::too_many_arguments)]
    fn chat_turn_segment(
        &self,
        id: u64,
        view: &View,
        snapshot: &Snapshot,
        index: usize,
        reply_key: u64,
        process: &Range<usize>,
        seg: Range<usize>,
        reply: usize,
        by: Option<&str>,
        density: ProcessDensity,
        p: Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let items = &snapshot.items;
        let seg_key = timeline::segment_key(items, &seg, process.end, reply_key);
        let open = view.folded(Fold::Turn, seg_key, density == ProcessDensity::Detailed);
        let summary = timeline::summary(items, seg.clone());
        let seg_spent = timeline::segment_spent(items, process, &seg, reply);
        let actions = self.chat_actions(&summary);
        let worked = match seg_spent {
            Some(ms) => format!(
                "{} {}",
                self.t("工作了", "worked for"),
                timeline::duration(ms)
            ),
            None => self.t("本轮过程", "steps").into(),
        };
        let tools = timeline::tools_spent(items, seg.clone());
        let split = seg_spent.filter(|_| tools >= 1000).map(|ms| {
            format!(
                "{} {} · {} {}",
                self.t("模型", "Model"),
                timeline::duration(ms.saturating_sub(tools)),
                self.t("工具", "Tools"),
                timeline::duration(tools)
            )
        });
        let header = row()
            .id(("chat-turn", seg_key as usize))
            .w_full()
            .min_w_0()
            .h(px(24.))
            .gap(px(7.))
            .cursor_pointer()
            .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
            .when_some(by, |el, by| {
                el.child(
                    text(by.to_owned(), 12., p.sub)
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM),
                )
            })
            .child(text(worked, 12., p.sub).flex_none())
            .when(!open && !actions.is_empty(), |el| {
                el.child(
                    text(actions, 11., p.muted)
                        .min_w_0()
                        .truncate()
                        .px(px(8.))
                        .py(px(1.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(mix(p.bg, p.text, 3))),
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
            .when_some(split.filter(|_| open), |el, split| {
                el.child(text(split, 11., p.muted).min_w_0().truncate())
            })
            .child(div().flex_1().min_w(px(12.)).h(px(1.)).bg(rgb(p.line)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.chat_fold(id, index, Fold::Turn, seg_key, !open);
                cx.notify();
            }));
        let mut nodes = vec![header.into_any_element()];
        if open {
            nodes.extend(timeline::split(items, seg).into_iter().map(|row| {
                match row.shape {
                    Shape::Steps(range) => self.chat_steps(id, view, index, range, false, p, cx),
                    Shape::One(at) => match snapshot.item(at) {
                        Some(item) => self.chat_item(id, view, index, item, false, p, cx),
                        None => div(),
                    },
                    Shape::Turn { .. } => div(),
                }
                .into_any_element()
            }));
        } else {
            nodes.extend(
                items
                    .get(seg)
                    .into_iter()
                    .flatten()
                    .filter(|item| {
                        timeline::notable(item)
                            && (density != ProcessDensity::Concise
                                || !matches!(item.body, Body::Mark(Tone::Notice, _)))
                    })
                    .map(|item| {
                        self.chat_item(id, view, index, item, false, p, cx)
                            .into_any_element()
                    }),
            );
        }
        nodes
    }

    /// 改过文件或跑过测试的一轮，在答复下面写结论，点开看每一项。
    #[allow(clippy::too_many_arguments)]
    fn chat_outcome(
        &self,
        id: u64,
        view: &View,
        index: usize,
        key: u64,
        items: &[std::sync::Arc<Item>],
        process: Range<usize>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let options = self.chat_options();
        let density = options.density;
        let outcome = timeline::outcome(items, process);
        if outcome.files.is_empty() && outcome.tests.is_empty() {
            return None;
        }
        let failed = outcome.tests.iter().any(|(_, ok)| !ok);
        if density == ProcessDensity::Concise && !failed {
            return None;
        }
        let (glyph, ink, title) = if outcome.tests.is_empty() {
            (
                "FileCode",
                p.muted,
                self.t("这一轮的改动", "Changes this turn"),
            )
        } else if failed {
            ("CircleAlert", p.red, self.t("测试没有通过", "Tests failed"))
        } else {
            ("CircleCheck", p.green, self.t("测试通过", "Tests passed"))
        };
        let count = outcome.files.len();
        let mut facts = Vec::new();
        if count > 0 {
            facts.push(format!("{} {count}", self.t("改动文件", "Files changed")));
        }
        if outcome.tests.len() > 1 {
            facts.push(format!(
                "{} {}",
                self.t("测试", "Test runs"),
                outcome.tests.len()
            ));
        }
        if count > 0 && outcome.tests.is_empty() {
            facts.push(self.t("没有跑测试", "No tests run").into());
        }
        let (added, removed) = outcome
            .files
            .iter()
            .fold((0, 0), |(a, r), (_, x, y)| (a + x, r + y));
        let open = view.folded(Fold::Outcome, key, density == ProcessDensity::Detailed);
        let root = view.source.as_ref().map(|source| source.cwd.clone());
        let mono = self.prefs.appearance.mono_font().to_owned();
        let line = |glyph: &'static str, ink: u32| {
            row()
                .w_full()
                .min_w_0()
                .h(px(22.))
                .gap(px(7.))
                .child(icon(glyph, 12., ink))
        };
        let tests = outcome.tests.iter().map(|(command, ok)| {
            line(
                if *ok { "CircleCheck" } else { "CircleAlert" },
                if *ok { p.green } else { p.red },
            )
            .child(
                text(command.clone(), 11.5, p.sub)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono.clone()),
            )
        });
        let files = outcome.files.iter().map(|(path, added, removed)| {
            let shown = root
                .as_deref()
                .and_then(|root| std::path::Path::new(path).strip_prefix(root).ok())
                .map_or_else(|| path.clone(), |rest| rest.to_string_lossy().into_owned());
            let name = shown
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&shown)
                .to_owned();
            line("FileCode", p.muted)
                .child(text(name, 12., p.text).flex_none())
                .child(
                    text(shown, 11., p.muted)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone()),
                )
                .children(super::steps::changes(*added, *removed, p))
        });
        let outcome_width = match options.width {
            ChatWidth::Narrow => 580.,
            ChatWidth::Custom if options.custom_width < 1100 => 580.,
            _ => 720.,
        };
        Some(
            col()
                .w_full()
                .max_w(px(outcome_width))
                .min_w_0()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(if failed { mix(p.bg, p.red, 38) } else { p.line }))
                .bg(rgb(mix(p.bg, p.text, 2)))
                .child(
                    row()
                        .id(("chat-outcome", key as usize))
                        .w_full()
                        .min_w_0()
                        .h(px(34.))
                        .px(px(12.))
                        .gap(px(8.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 5))))
                        .child(icon(glyph, 14., ink))
                        .child(
                            text(title, 12.5, p.text)
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            text(facts.join(" · "), 12., p.muted)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .children(super::steps::changes(added, removed, p))
                        .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.chat_fold(id, index, Fold::Outcome, key, !open);
                            cx.notify();
                        })),
                )
                .when(open, |el| {
                    el.child(
                        col()
                            .px(px(12.))
                            .pb(px(8.))
                            .gap(px(2.))
                            .children(tests)
                            .children(files),
                    )
                }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_mark(
        &self,
        id: u64,
        view: &View,
        index: usize,
        key: u64,
        tone: Tone,
        body: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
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
        let error = tone == Tone::Error;
        row()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if error { mix(p.bg, p.red, 38) } else { p.line }))
            .bg(rgb(if error {
                mix(p.bg, p.red, 8)
            } else {
                mix(p.bg, p.text, 2)
            }))
            .child(icon(glyph, 13., ink).mt(px(3.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(gpui::rems(12.5 / 16.))
                    .line_height(gpui::rems(19. / 16.))
                    .text_color(rgb(if error { p.red } else { p.sub }))
                    .whitespace_normal()
                    .child(markdown::plain_selectable(
                        id,
                        view,
                        index,
                        key,
                        0,
                        body.to_owned(),
                        p,
                        cx,
                    )),
            )
    }

    /// 刚写下的内容淡入并轻轻上移。
    pub(super) fn chat_enter(&self, key: u64, at: Option<i64>, body: Div) -> AnyElement {
        let fresh = at.is_some_and(|at| (0..FRESH).contains(&(super::now() - at)));
        if !fresh || self.prefs.appearance.low_memory {
            return body.into_any_element();
        }
        div()
            .w_full()
            .relative()
            .child(body)
            .with_animation(
                ("chat-enter", key as usize),
                Animation::new(Duration::from_millis(240)).with_easing(ease_out_quint()),
                |el, t| el.opacity(t).top(px((1. - t) * 6.)),
            )
            .into_any_element()
    }

    /// 点输入区以外的地方，把键盘还给输入框。
    pub(super) fn chat_focus(
        &self,
        id: u64,
        el: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ui, _, window, cx| {
                if ui.chat_clear_selection(id) {
                    cx.notify();
                }
                window.focus(&ui.focus, cx);
                ui.focus_tab(id, cx);
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_prompts_are_shortened() {
        assert_eq!(head("一行\n两行"), None);
        let many = "行\n".repeat(PROMPT_LINES + 1);
        assert_eq!(head(&many).unwrap().lines().count(), PROMPT_LINES);
        let wide = head(&"字".repeat(PROMPT_CHARS + 5)).unwrap();
        assert_eq!(wide.chars().count(), PROMPT_CHARS + 1);
    }
}
