//! 工具步骤：一个框里一行一步。连着的同类步骤合成一组，正在做的那一组自动展开。
use super::{Fold, View, timeline};
use crate::{
    cli::{
        log::{Body, Item},
        step::{Action, Diff, Step},
    },
    settings::{ProcessDensity, mix},
    style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, Stateful, div, prelude::*, px, rgb};
use std::ops::Range;

const OUTPUT_LINES: usize = 14;
const DIFF_LINES: usize = 28;

pub(super) fn glyph(action: Action) -> &'static str {
    match action {
        Action::Command => "SquareTerminal",
        Action::Read => FILE,
        Action::Edit => "FileCode",
        Action::Search => SEARCH,
        Action::Web => GLOBE,
        Action::Agent => "Bot",
        Action::Plan => "ClipboardList",
        Action::Other => "Puzzle",
    }
}

/// 收起时只留文件名，路径在展开后看。
fn short(step: &Step) -> &str {
    let line = step.label.lines().next().unwrap_or_default();
    match step.action {
        Action::Read | Action::Edit => line.rsplit(['/', '\\']).next().unwrap_or(line),
        _ => line,
    }
}

pub(super) fn changes(added: usize, removed: usize, p: Theme) -> Option<Div> {
    (added + removed > 0).then(|| {
        row()
            .flex_none()
            .gap(px(5.))
            .when(added > 0, |el| {
                el.child(text(format!("+{added}"), 11., p.green))
            })
            .when(removed > 0, |el| {
                el.child(text(format!("−{removed}"), 11., p.red))
            })
    })
}

impl Workspace {
    pub(super) fn chat_verb(&self, step: &Step) -> String {
        match step.action {
            Action::Command => self.t("运行", "Run").into(),
            Action::Read => self.t("读取", "Read").into(),
            Action::Edit => self.t("编辑", "Edit").into(),
            Action::Search => self.t("搜索", "Search").into(),
            Action::Web => self.t("网页", "Web").into(),
            Action::Agent => self.t("子代理", "Agent").into(),
            Action::Plan => self.t("计划", "Plan").into(),
            Action::Other => step.name.clone(),
        }
    }

    /// 「运行 5 · 编辑 2」，用于收起的一轮。
    pub(super) fn chat_actions(&self, summary: &timeline::Summary) -> String {
        summary
            .actions
            .iter()
            .map(|(action, count)| {
                let label = match action {
                    Action::Command => self.t("命令", "commands"),
                    Action::Read => self.t("读取", "reads"),
                    Action::Edit => self.t("编辑", "edits"),
                    Action::Search => self.t("搜索", "searches"),
                    Action::Web => self.t("网页", "web"),
                    Action::Agent => self.t("子代理", "agents"),
                    Action::Plan => self.t("计划", "plan"),
                    Action::Other => self.t("工具", "tools"),
                };
                format!("{label} {count}")
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn chat_steps(
        &self,
        id: u64,
        view: &View,
        row_index: usize,
        range: Range<usize>,
        live: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Some(snapshot) = &view.snapshot else {
            return div();
        };
        let density = self.chat_options().density;
        let items = &snapshot.items;
        let groups = timeline::groups(items, range);
        let count = groups.len();
        col()
            .w_full()
            .min_w_0()
            .p(px(4.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(mix(p.bg, p.text, 2)))
            .children(groups.into_iter().enumerate().map(|(index, group)| {
                let latest = live && index + 1 == count;
                if group.len() == 1 {
                    return self
                        .chat_step(id, view, row_index, &items[group.start], latest, p, cx)
                        .into_any_element();
                }
                let key = items[group.start].id;
                let default_open = match density {
                    ProcessDensity::Concise => false,
                    ProcessDensity::Standard => latest,
                    ProcessDensity::Detailed => true,
                };
                let open = view.folded(Fold::Group, key, default_open);
                let summary = timeline::summary(items, group.clone());
                let first = timeline::steps(items, group.clone())
                    .next()
                    .map(|(_, step)| step);
                let names: Vec<_> = timeline::steps(items, group.clone())
                    .map(|(_, step)| match step.action {
                        Action::Command if step.label.is_empty() => {
                            step.command.lines().next().unwrap_or_default()
                        }
                        _ => short(step),
                    })
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect();
                let failed_group = group.clone();
                col()
                    .w_full()
                    .min_w_0()
                    .child(
                        self.chat_line(("chat-group", key as usize), p)
                            .child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                            .children(first.map(|step| {
                                row()
                                    .flex_none()
                                    .gap(px(6.))
                                    .child(icon(glyph(step.action), 13., p.sub))
                                    .child(
                                        text(self.chat_verb(step), 12.5, p.text)
                                            .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(text(format!("×{}", group.len()), 11.5, p.muted))
                            }))
                            .child(
                                text(names.join("，"), 12., p.muted)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .children(changes(summary.added, summary.removed, p))
                            .when(summary.failed > 0, |el| {
                                el.child(text(
                                    format!("{} {}", summary.failed, self.t("失败", "failed")),
                                    11.,
                                    p.red,
                                ))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.chat_fold(id, row_index, Fold::Group, key, !open);
                                cx.notify();
                            })),
                    )
                    .when(
                        !open && density == ProcessDensity::Concise && summary.failed > 0,
                        |el| {
                            el.child(col().pl(px(16.)).children(
                                items[failed_group].iter().filter_map(|item| {
                                    matches!(&item.body, Body::Step(step) if step.failed).then(
                                        || self.chat_step(id, view, row_index, item, latest, p, cx),
                                    )
                                }),
                            ))
                        },
                    )
                    .when(open, |el| {
                        el.child(col().pl(px(16.)).children(
                            items[group.clone()].iter().map(|item| {
                                self.chat_step(id, view, row_index, item, latest, p, cx)
                            }),
                        ))
                    })
                    .into_any_element()
            }))
    }

    fn chat_line(&self, id: (&'static str, usize), p: Theme) -> Stateful<Div> {
        row()
            .id(id)
            .w_full()
            .min_w_0()
            .min_h(px(28.))
            .px(px(7.))
            .gap(px(7.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 6))))
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_step(
        &self,
        id: u64,
        view: &View,
        row_index: usize,
        item: &Item,
        live: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Body::Step(step) = &item.body else {
            return div();
        };
        let key = item.id;
        let density = self.chat_options().density;
        let running = live && !step.returned;
        let open = view.folded(
            Fold::Step,
            key,
            density == ProcessDensity::Detailed && (step.failed || step.diff.is_some()),
        );
        let detail = step.detailed();
        let mono = self.prefs.appearance.mono_font().to_owned();
        let spent = item
            .at
            .zip(step.end)
            .map(|(a, b)| b - a)
            .filter(|ms| *ms >= 1000);
        let command = step.command.lines().next().unwrap_or_default();
        let ink = if step.failed { p.red } else { p.sub };
        col()
            .w_full()
            .min_w_0()
            .child(
                self.chat_line(("chat-step", key as usize), p)
                    .when(!detail, |el| el.cursor_default())
                    .child(if running {
                        super::view::spinner(13., p.accent)
                    } else {
                        icon(glyph(step.action), 13., ink).into_any_element()
                    })
                    .child(
                        text(self.chat_verb(step), 12.5, p.text)
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .child(
                                text(short(step).to_owned(), 12.5, p.sub)
                                    .min_w_0()
                                    .truncate(),
                            )
                            .when(
                                density != ProcessDensity::Concise && !command.is_empty(),
                                |el| {
                                    el.child(
                                        text(command.to_owned(), 11.5, p.muted)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone()),
                                    )
                                },
                            ),
                    )
                    .children(
                        step.diff
                            .as_ref()
                            .and_then(|diff| changes(diff.added, diff.removed, p)),
                    )
                    .when_some(step.code.filter(|c| *c != 0), |el, code| {
                        el.child(text(
                            format!("{} {code}", self.t("退出码", "exit")),
                            11.,
                            p.red,
                        ))
                    })
                    .when(step.failed && step.code.is_none(), |el| {
                        el.child(text(self.t("失败", "failed"), 11., p.red))
                    })
                    .when_some(spent, |el, ms| {
                        el.child(text(timeline::duration(ms), 11., p.muted).flex_none())
                    })
                    .when(detail, |el| {
                        el.child(icon(if open { DOWN } else { CHEVRON }, 12., p.muted))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.chat_fold(id, row_index, Fold::Step, key, !open);
                                cx.notify();
                            }))
                    }),
            )
            .when(open && detail, |el| {
                el.child(self.chat_step_detail(id, view, row_index, key, step, mono, p, cx))
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_step_detail(
        &self,
        id: u64,
        view: &View,
        row_index: usize,
        key: u64,
        step: &Step,
        mono: String,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let whole = view.folded(Fold::Output, key, false);
        let (output_limit, diff_limit) = match self.chat_options().density {
            ProcessDensity::Concise => (6, 12),
            ProcessDensity::Standard => (OUTPUT_LINES, DIFF_LINES),
            ProcessDensity::Detailed => (40, 80),
        };
        let block = |body: String, ink: u32| {
            text(body, 12., ink)
                .w_full()
                .min_w_0()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(7.))
                .bg(rgb(mix(p.bg, p.text, 5)))
                .font_family(mono.clone())
                .line_height(gpui::rems(18. / 16.))
                .whitespace_normal()
        };
        let lines = step.output.lines().count();
        let output = if whole || lines <= output_limit {
            step.output.clone()
        } else {
            // 出错原因多半在末尾。
            step.output
                .lines()
                .skip(lines - output_limit)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let long = lines > output_limit
            || step
                .diff
                .as_ref()
                .is_some_and(|diff| diff.lines.len() > diff_limit);
        col()
            .pl(px(27.))
            .pr(px(7.))
            .pb(px(8.))
            .pt(px(2.))
            .gap(px(6.))
            .when(!step.label.is_empty(), |el| {
                el.child(
                    text(step.label.clone(), 12., p.sub)
                        .line_height(gpui::rems(18. / 16.))
                        .whitespace_normal(),
                )
            })
            .when(!step.command.is_empty(), |el| {
                el.child(block(step.command.clone(), p.text))
            })
            .children(
                step.diff
                    .as_ref()
                    .map(|diff| chat_diff(diff, whole, diff_limit, mono.clone(), p)),
            )
            .children(self.chat_gallery("chat-step-image", key, &step.pictures, p, cx))
            .when(!output.is_empty(), |el| {
                el.child(block(output, if step.failed { p.red } else { p.sub }))
            })
            .child(
                row()
                    .gap(px(10.))
                    .when(long, |el| {
                        el.child(
                            text(
                                if whole {
                                    self.t("收起", "Collapse")
                                } else {
                                    self.t("展开全部", "Show all")
                                },
                                11.5,
                                p.accent,
                            )
                            .id(("chat-output", key as usize))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.chat_fold(id, row_index, Fold::Output, key, !whole);
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(
                        step.output_cut || step.diff.as_ref().is_some_and(|d| d.cut),
                        |el| {
                            el.child(text(
                                self.t("内容过长，只显示一部分", "Too long, partly shown"),
                                11.,
                                p.muted,
                            ))
                        },
                    ),
            )
    }
}

fn chat_diff(diff: &Diff, whole: bool, diff_limit: usize, mono: String, p: Theme) -> Div {
    let limit = if whole { diff.lines.len() } else { diff_limit };
    col()
        .w_full()
        .min_w_0()
        .py(px(5.))
        .rounded(px(7.))
        .overflow_hidden()
        .bg(rgb(mix(p.bg, p.text, 4)))
        .font_family(mono)
        .children(diff.lines.iter().take(limit).map(|line| {
            let (mark, body) = line.split_at(1);
            let (ink, tint) = match mark {
                "+" => (p.text, Some(p.green)),
                "-" => (p.text, Some(p.red)),
                "@" => (p.muted, None),
                _ => (p.sub, None),
            };
            row()
                .w_full()
                .min_w_0()
                .items_start()
                .px(px(9.))
                .when_some(tint, |el, tint| el.bg(rgb(mix(p.bg, tint, 14))))
                .child(
                    text(
                        if mark == "@" { "" } else { mark }.to_owned(),
                        11.5,
                        tint.unwrap_or(p.muted),
                    )
                    .w(px(14.))
                    .flex_none()
                    .line_height(gpui::rems(18. / 16.)),
                )
                .child(
                    // 空行也要占一行的高度。
                    text(
                        if body.is_empty() { " " } else { body }.to_owned(),
                        11.5,
                        ink,
                    )
                    .flex_1()
                    .min_w_0()
                    .line_height(gpui::rems(18. / 16.))
                    .whitespace_normal(),
                )
        }))
}
