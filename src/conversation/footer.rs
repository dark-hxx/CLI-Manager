//! 对话模式输入卡下方的外置双微胶囊状态条（固定 5 槽位：左侧胶囊左 1/左 2，右侧胶囊右 1/右 2/右 3）。
//! 仅展示真实会话、日志与 Git 数据；采用冷静中性底色 + 语义功能色，全隐藏时不占高度。
use super::{View, queue::Way, timeline, view::ticking};
use crate::{
    cli::log::{Body, State},
    model::Panel,
    pricing::Pricing,
    session_history::context_composition::Kind as CompositionKind,
    settings::{FooterItem, compact_tokens, mix},
    style::*,
    subagents::CompositionState,
    workspace::Workspace,
};
use gpui::{
    AnyElement, BoxShadow, ClipboardItem, Context, Div, FontWeight, PathBuilder, Stateful, canvas,
    div, point, prelude::*, px, rgb, rgba,
};
use std::f32::consts::{FRAC_PI_2, TAU};

/// 迷你上下文进度圈（已知上限画细圆环进度，未知上限退回 `Gauge` 线性图标，与设置页预览共用）。
pub(crate) fn context_pie(percent: Option<u64>, ink: u32, p: Theme) -> Div {
    let Some(pct) = percent else {
        return row()
            .size(px(12.))
            .flex_none()
            .justify_center()
            .child(icon("Gauge", 11.5, ink));
    };
    let track = mix(p.panel, p.text, 16);
    div().size(px(12.)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let stroke = 1.75;
                let center = bounds.center();
                let radius = (f32::from(bounds.size.width)
                    .min(f32::from(bounds.size.height))
                    * 0.5
                    - stroke * 0.5
                    - 0.5)
                    .max(2.);
                // 底环
                let mut bg = PathBuilder::stroke(px(stroke));
                let steps = 28;
                for i in 0..=steps {
                    let a = -FRAC_PI_2 + TAU * i as f32 / steps as f32;
                    let pt = center + point(px(a.cos() * radius), px(a.sin() * radius));
                    if i == 0 {
                        bg.move_to(pt);
                    } else {
                        bg.line_to(pt);
                    }
                }
                bg.close();
                if let Ok(ring) = bg.build() {
                    window.paint_path(ring, rgb(track));
                }
                // 进度弧（从 12 点方向顺时针）
                let frac = (pct.min(100) as f32) / 100.;
                if frac <= 0. {
                    return;
                }
                let sweep = TAU * frac;
                let arc_steps = ((sweep * 8.).ceil() as usize).clamp(4, 36);
                let mut arc = PathBuilder::stroke(px(stroke));
                for i in 0..=arc_steps {
                    let a = -FRAC_PI_2 + sweep * i as f32 / arc_steps as f32;
                    let pt = center + point(px(a.cos() * radius), px(a.sin() * radius));
                    if i == 0 {
                        arc.move_to(pt);
                    } else {
                        arc.line_to(pt);
                    }
                }
                if pct >= 100 {
                    arc.close();
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, rgb(ink));
                }
            },
        )
        .size_full(),
    )
}

fn cache_rate([input, _, read, write]: [u64; 4]) -> Option<u64> {
    let total = input as u128 + read as u128 + write as u128;
    if total == 0 {
        None
    } else {
        Some(((100 * read as u128 + total / 2) / total) as u64)
    }
}

fn warn_amber(p: Theme) -> u32 {
    if p.light_surface() {
        0xb45309
    } else {
        0xe5a93c
    }
}

fn format_ms(ms: u64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        timeline::duration(ms as i64)
    }
}

fn format_elapsed_secs(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, secs / 60 % 60)
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

fn format_tps(tps: f64) -> String {
    if tps < 10.0 {
        format!("{tps:.1} tok/s")
    } else {
        format!("{tps:.0} tok/s")
    }
}

fn context_ink(percent: Option<u64>, p: Theme) -> u32 {
    match percent {
        Some(90..) => p.red,
        Some(75..) => warn_amber(p),
        Some(_) => mix(p.sub, p.text, 20),
        None => p.muted,
    }
}

fn footer_divider(p: Theme) -> Div {
    div()
        .w(px(1.))
        .h(px(10.))
        .flex_none()
        .bg(rgb(mix(p.panel, p.text, 12)))
}

fn footer_pill(items: Vec<AnyElement>, p: Theme) -> Option<Div> {
    if items.is_empty() {
        return None;
    }
    let light = p.light_surface();
    let bg = if light {
        p.panel
    } else {
        mix(p.panel, p.bg, 30)
    };
    let border = mix(p.line, p.bg, if light { 25 } else { 20 });
    let mut el = row()
        .h(px(24.))
        .min_w_0()
        .px(px(6.))
        .gap(px(2.))
        .rounded_full()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .when(light, |pill| {
            pill.shadow(vec![BoxShadow {
                color: rgba(0x0000000a).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            }])
        });
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            el = el.child(footer_divider(p));
        }
        el = el.child(item);
    }
    Some(el)
}

fn composition_kind_name(kind: CompositionKind, chinese: bool) -> &'static str {
    match (kind, chinese) {
        (CompositionKind::System, true) => "系统提示",
        (CompositionKind::System, false) => "System prompt",
        (CompositionKind::Tools, true) => "工具定义",
        (CompositionKind::Tools, false) => "Tool definitions",
        (CompositionKind::Mcp, true) => "MCP 工具",
        (CompositionKind::Mcp, false) => "MCP tools",
        (CompositionKind::Skills, _) => "Skills",
        (CompositionKind::Memory, true) => "记忆与规则",
        (CompositionKind::Memory, false) => "Memory & rules",
        (CompositionKind::Files, true) => "文件内容",
        (CompositionKind::Files, false) => "Files",
        (CompositionKind::ToolResults, true) => "工具结果",
        (CompositionKind::ToolResults, false) => "Tool results",
        (CompositionKind::Conversation, true) => "对话消息",
        (CompositionKind::Conversation, false) => "Messages",
        (CompositionKind::Inferred, true) => "基础开销",
        (CompositionKind::Inferred, false) => "Base overhead",
    }
}

impl Workspace {
    pub(super) fn chat_footer_shows_context(&self) -> bool {
        self.chat_options().footer_slots.iter().any(|item| {
            matches!(
                item,
                FooterItem::ContextWindow | FooterItem::ContextRemaining | FooterItem::ContextExact
            )
        })
    }

    pub(super) fn chat_footer(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let conv = self.chat_options();
        if !conv.has_footer() {
            return None;
        }
        let slots = conv.footer_slots;
        let left_items: Vec<_> = [0usize, 1]
            .into_iter()
            .filter_map(|slot| self.chat_footer_slot(id, view, slot, slots[slot], p, cx))
            .collect();
        let right_items: Vec<_> = [2usize, 3, 4]
            .into_iter()
            .filter_map(|slot| self.chat_footer_slot(id, view, slot, slots[slot], p, cx))
            .collect();

        let left = footer_pill(left_items, p);
        let right = footer_pill(right_items, p);
        if left.is_none() && right.is_none() {
            return None;
        }

        Some(
            row()
                .w_full()
                .min_w_0()
                .mt(px(6.))
                .px(px(2.))
                .children(left.map(|pill| pill.min_w_0()))
                .child(div().flex_1().min_w(px(12.)))
                .children(right.map(|pill| pill.flex_none())),
        )
    }

    fn chat_context_metrics(
        &self,
        id: u64,
        view: &View,
    ) -> (Option<u64>, Option<u64>, Option<u64>) {
        let usage = view.snapshot.as_ref().and_then(|s| s.usage);
        let report_ctx = (self.active() == Some(id))
            .then(|| self.linked_report().and_then(|r| r.context))
            .flatten();
        let used = usage.map(|u| u.used).or_else(|| report_ctx.map(|(u, _)| u));
        let window = usage
            .and_then(|u| u.window)
            .or_else(|| report_ctx.and_then(|(_, w)| w));
        let percent = view.screen.context.map(u64::from).or_else(|| {
            let (used, window) = (used?, window?);
            (window > 0).then(|| (used * 100 / window).min(100))
        });
        (percent, used, window)
    }

    fn chat_footer_slot(
        &self,
        id: u64,
        view: &View,
        slot: usize,
        item: FooterItem,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if item == FooterItem::Hidden {
            return None;
        }
        let chinese = self.lang() == crate::model::Language::Chinese;
        let active = self.active() == Some(id);
        let report = active.then(|| self.linked_report()).flatten();
        let tab = self.tab(id);
        let project = tab.and_then(|t| self.prefs.project(t.project));
        let same_project = tab.is_some_and(|t| Some(t.project) == self.project_id());
        let git_summary = same_project
            .then(|| {
                let root = project.map(|p| p.path.as_path())?;
                self.git
                    .matches_project(tab?.project, root)
                    .then(|| self.git.summary())
                    .flatten()
            })
            .flatten();
        let hover_bg = mix(p.panel, p.text, 6);
        let mono = self.prefs.appearance.mono_font().to_owned();
        let elem_id = ("chat-footer-slot", id.wrapping_mul(8).wrapping_add(slot as u64));
        let chip = |clickable: bool, tip: String| -> Stateful<Div> {
            row()
                .id(elem_id)
                .h(px(18.))
                .min_w_0()
                .gap(px(4.))
                .px(px(5.))
                .rounded_full()
                .when(clickable, |el| {
                    el.cursor_pointer().hover(move |s| s.bg(rgb(hover_bg)))
                })
                .tooltip(p.tip(tip))
        };

        let el: Stateful<Div> = match item {
            FooterItem::Hidden => return None,
            FooterItem::OutputSpeed => {
                let speed = view.snapshot.as_ref().and_then(|s| s.speed);
                let tps = speed.and_then(|s| s.tps());
                let (label, ink, tip) = match (speed, tps) {
                    (Some(s), Some(rate)) => (
                        format_tps(rate),
                        p.sub,
                        format!(
                            "{} · {:.1} tok/s\n{} {} tokens / {:.1}s（{}）",
                            item.label(chinese),
                            rate,
                            self.t("最近一轮输出", "Last turn output"),
                            s.tokens,
                            s.ms as f64 / 1000.0,
                            self.t("已扣除工具等待", "excluding tool wait")
                        ),
                    ),
                    _ => (
                        "— tok/s".into(),
                        p.muted,
                        self.t(
                            "输出速率 · 完成一次模型回复后自动计算",
                            "Output speed · computed after a model reply finishes",
                        )
                        .into(),
                    ),
                };
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., ink).font_family(mono))
            }
            FooterItem::TurnDuration => {
                if view.working
                    && let Some(since) = view.since()
                {
                    let tip = self.t("本轮已运行时间", "Elapsed time in current turn").into();
                    chip(false, tip)
                        .flex_none()
                        .child(icon(item.icon(), 11., p.sub))
                        .child(ticking(("chat-footer-turn", id), since, p))
                } else {
                    let last = view.snapshot.as_ref().and_then(|s| s.last_turn_ms);
                    let label = last.map_or_else(|| "—".into(), format_ms);
                    let tip = match last {
                        Some(ms) => format!("{} · {}", self.t("上一轮耗时", "Last turn"), format_ms(ms)),
                        None => self.t("本轮 / 上轮耗时 · 暂无记录", "Turn duration · no data yet").into(),
                    };
                    chip(false, tip)
                        .flex_none()
                        .child(icon(item.icon(), 11., p.muted))
                        .child(text(label, 11., p.muted).font_family(mono))
                }
            }
            FooterItem::SessionDuration => {
                let secs = tab
                    .and_then(|t| t.session())
                    .filter(|s| !s.done())
                    .map(|s| s.started.elapsed().as_secs());
                let label = secs.map_or_else(|| "—".into(), format_elapsed_secs);
                let tip = format!("{} · {label}", item.label(chinese));
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.muted).font_family(mono))
            }
            FooterItem::ContextWindow => {
                let (percent, used, window) = self.chat_context_metrics(id, view);
                let label = match (percent, used) {
                    (Some(pct), _) => format!("{pct}%"),
                    (None, Some(u)) => compact_tokens(u),
                    (None, None) => "—".into(),
                };
                let ink = context_ink(percent, p);
                let mut tip = match (used, window, percent) {
                    (Some(u), Some(w), Some(pct)) => format!(
                        "{} · {pct}% ({} / {})\n{} {}",
                        self.t("上下文窗口", "Context window"),
                        compact_tokens(u),
                        compact_tokens(w),
                        self.t("剩余", "Remaining"),
                        compact_tokens(w.saturating_sub(u))
                    ),
                    (Some(u), None, _) => format!(
                        "{} · {}（{}）",
                        self.t("当前上下文", "Current context"),
                        compact_tokens(u),
                        self.t("模型未上报窗口上限", "window limit unknown")
                    ),
                    (None, None, Some(pct)) => {
                        format!("{} · {pct}%", self.t("上下文窗口", "Context window"))
                    }
                    _ => self.t("上下文窗口 · 等待首条请求", "Context window · waiting for usage").into(),
                };
                if active
                    && let CompositionState::Ready(comp) = self.linked_composition()
                    && comp.total > 0
                    && !comp.segments.is_empty()
                {
                    let mut segs: Vec<_> = comp.segments.iter().filter(|s| s.tokens > 0).collect();
                    segs.sort_by(|a, b| b.tokens.cmp(&a.tokens));
                    let summary = segs
                        .into_iter()
                        .take(4)
                        .map(|s| {
                            let share = s.tokens as f64 * 100.0 / comp.total as f64;
                            format!("{} {:.1}%", composition_kind_name(s.kind, chinese), share)
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    if !summary.is_empty() {
                        tip.push_str(&format!("\n{}: {summary}", self.t("构成", "Breakdown")));
                    }
                }
                let can_compact = view.alive
                    && self
                        .chat_cli(id)
                        .is_some_and(|cli| cli.commands().iter().any(|c| c.0 == "/compact"));
                if can_compact {
                    tip.push_str(&format!(
                        "\n{}",
                        self.t("点击发送 /compact 压缩上下文", "Click to send /compact")
                    ));
                }
                chip(can_compact, tip)
                    .flex_none()
                    .child(context_pie(percent, ink, p))
                    .child(
                        text(label, 11., ink)
                            .font_family(mono)
                            .when(percent.is_some_and(|pct| pct >= 75), |el| {
                                el.font_weight(FontWeight::MEDIUM)
                            }),
                    )
                    .when(can_compact, |el| {
                        el.on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.chat(id).is_some_and(|v| v.screen.is_confirming()) {
                                ui.show(
                                    ui.t("请先确认上面的提示", "Confirm the prompt above first"),
                                    cx,
                                );
                                return;
                            }
                            if ui.chat(id).is_some_and(|v| v.screen.is_asking()) {
                                ui.show(
                                    ui.t("请先回答上面的问题", "Answer the question above first"),
                                    cx,
                                );
                                return;
                            }
                            ui.chat_deliver(id, "/compact".to_owned(), Way::Queue, cx);
                        }))
                    })
            }
            FooterItem::ContextRemaining => {
                let (percent, used, window) = self.chat_context_metrics(id, view);
                let left_pct = percent.map(|pct| 100u64.saturating_sub(pct));
                let label = match left_pct {
                    Some(left) if chinese => format!("{left}% 剩余"),
                    Some(left) => format!("{left}% left"),
                    None => "—".into(),
                };
                let ink = context_ink(percent, p);
                let tip = match (used, window, left_pct) {
                    (Some(u), Some(w), Some(left)) => format!(
                        "{} · {left}% ({} / {})",
                        item.label(chinese),
                        compact_tokens(w.saturating_sub(u)),
                        compact_tokens(w)
                    ),
                    _ => format!("{} · {}", item.label(chinese), label),
                };
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., ink))
                    .child(text(label, 11., ink).font_family(mono))
            }
            FooterItem::ContextExact => {
                let (percent, used, window) = self.chat_context_metrics(id, view);
                let label = match (used, window) {
                    (Some(u), Some(w)) => format!("{} / {}", compact_tokens(u), compact_tokens(w)),
                    (Some(u), None) => compact_tokens(u),
                    _ => "—".into(),
                };
                let ink = context_ink(percent, p);
                let tip = format!("{} · {label}", item.label(chinese));
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., ink))
                    .child(text(label, 11., ink).font_family(mono))
            }
            FooterItem::SessionTokens => {
                let totals = report.map(|r| r.totals());
                let total = totals.map(|t| t.iter().sum::<u64>());
                let label = total.map_or_else(|| "—".into(), compact_tokens);
                let tip = match totals {
                    Some([input, output, read, write]) => format!(
                        "{} · {}\n{} {} · {} {} · {} {} · {} {}",
                        item.label(chinese),
                        compact_tokens(input + output + read + write),
                        self.t("输入", "In"),
                        compact_tokens(input),
                        self.t("输出", "Out"),
                        compact_tokens(output),
                        self.t("缓存读", "Cache read"),
                        compact_tokens(read),
                        self.t("缓存写", "Cache write"),
                        compact_tokens(write),
                    ),
                    None => format!("{} · —", item.label(chinese)),
                };
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Stats, cx)))
            }
            FooterItem::InputOutputTokens => {
                let totals = report.map(|r| r.totals());
                let label = match totals {
                    Some([input, output, ..]) => {
                        format!("↑{} ↓{}", compact_tokens(input), compact_tokens(output))
                    }
                    None => "—".into(),
                };
                let tip = format!("{} · {label}", item.label(chinese));
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Stats, cx)))
            }
            FooterItem::CacheRate => {
                let totals = report.map(|r| r.totals());
                let rate = totals.and_then(cache_rate);
                let low_warn = totals.is_some_and(|[input, _, read, write]| {
                    input + read + write >= 10_000 && rate.is_some_and(|r| r < 30)
                });
                let ink = if low_warn {
                    warn_amber(p)
                } else if rate.is_some_and(|r| r >= 70) {
                    p.green
                } else {
                    p.muted
                };
                let label = match rate {
                    Some(r) if chinese => format!("{r}% 缓存"),
                    Some(r) => format!("{r}% cache"),
                    None => "—".into(),
                };
                let tip = match (totals, rate) {
                    (Some([input, _, read, write]), Some(r)) => format!(
                        "{} · {r}%\n{} {} · {} {} · {} {}",
                        item.label(chinese),
                        self.t("缓存命中", "Cache read"),
                        compact_tokens(read),
                        self.t("缓存写入", "Cache write"),
                        compact_tokens(write),
                        self.t("未命中输入", "Uncached input"),
                        compact_tokens(input),
                    ),
                    _ => self.t("缓存命中率 · 暂无本会话缓存记录", "Cache hit rate · no cache data yet").into(),
                };
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., ink))
                    .child(text(label, 11., if rate.is_some() { p.sub } else { p.muted }).font_family(mono))
            }
            FooterItem::SessionCost => {
                let (label, tip) = match report {
                    Some(r) => {
                        let total: u64 = r.totals().iter().sum();
                        let (cost, missing) = self.prefs.pricing.usage_cost(&r.rows);
                        let amount = if total == 0 {
                            Pricing::format_usd_e14(0)
                        } else {
                            cost.map_or_else(
                                || self.t("缺价", "Unpriced").into(),
                                Pricing::format_usd_e14,
                            )
                        };
                        let note = if missing > 0 {
                            format!("\n{}: {missing}", self.t("缺价模型数", "Unpriced models"))
                        } else {
                            String::new()
                        };
                        (
                            amount.clone(),
                            format!("{} · {amount}{note}", item.label(chinese)),
                        )
                    }
                    None => ("—".into(), format!("{} · —", item.label(chinese))),
                };
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Stats, cx)))
            }
            FooterItem::ProjectToday => {
                let usage = same_project.then(|| self.project_usage()).flatten();
                let (label, tip) = match usage {
                    Some(data) => {
                        let sum = compact_tokens(data.tokens.iter().sum());
                        let label = if chinese {
                            format!("今日 {sum}")
                        } else {
                            format!("Today {sum}")
                        };
                        let tip = format!(
                            "{} · {sum}\n{} {} · {} {}",
                            item.label(chinese),
                            self.t("会话", "Sessions"),
                            data.sessions,
                            self.t("费用", "Cost"),
                            data.cost
                        );
                        (label, tip)
                    }
                    None => (
                        "—".into(),
                        self.t("今日项目用量 · 暂无记录", "Project today · no usage yet").into(),
                    ),
                };
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Stats, cx)))
            }
            FooterItem::GitBranch => {
                let branch = git_summary
                    .as_ref()
                    .and_then(|s| s.branch.clone())
                    .or_else(|| same_project.then(|| self.branch.clone()).flatten());
                let name = branch?;
                let tip = format!(
                    "{} · {name}\n{}",
                    self.t("当前分支", "Current branch"),
                    self.t("点击打开右侧 Git 面板", "Click to open Git panel")
                );
                chip(true, tip)
                    .child(icon(item.icon(), 11., p.muted))
                    .child(
                        text(name, 11., p.sub)
                            .font_family(mono)
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Git, cx)))
            }
            FooterItem::GitDiff => {
                let summary = git_summary?;
                let tip = format!(
                    "{} · +{} -{}（{} {}）\n{}",
                    item.label(chinese),
                    summary.added,
                    summary.removed,
                    summary.dirty_files,
                    self.t("个文件", "files"),
                    self.t("点击打开右侧 Git 面板", "Click to open Git panel")
                );
                let base = chip(true, tip)
                    .flex_none()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Git, cx)));
                if summary.added == 0 && summary.removed == 0 {
                    base.child(icon(item.icon(), 11., p.muted))
                        .child(text(self.t("干净", "Clean"), 11., p.muted))
                } else {
                    base.child(
                        text(format!("+{}", summary.added), 11., p.green)
                            .font_family(mono.clone())
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        text(format!("-{}", summary.removed), 11., p.red)
                            .font_family(mono)
                            .font_weight(FontWeight::MEDIUM),
                    )
                }
            }
            FooterItem::GitDirtyFiles => {
                let summary = git_summary?;
                let label = if summary.dirty_files == 0 {
                    self.t("0 改动", "Clean").into()
                } else if chinese {
                    format!("{} 改动", summary.dirty_files)
                } else {
                    format!("{} files", summary.dirty_files)
                };
                let tip = format!(
                    "{} · {label}\n{}",
                    item.label(chinese),
                    self.t("点击打开右侧 Git 面板", "Click to open Git panel")
                );
                let ink = if summary.dirty_files > 0 {
                    warn_amber(p)
                } else {
                    p.muted
                };
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., ink))
                    .child(
                        text(label, 11., if summary.dirty_files > 0 { p.sub } else { p.muted })
                            .font_family(mono),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Git, cx)))
            }
            FooterItem::Environment => {
                let project = project?;
                let (badge, tip) = if let Some(ssh) = &project.ssh {
                    let host = ssh.as_str();
                    ("SSH".to_owned(), format!("SSH · {host}"))
                } else if crate::wsl::hosts_cli(project, self.prefs.shell) {
                    (
                        "WSL".to_owned(),
                        format!("WSL · {}", project.path.display()),
                    )
                } else {
                    return None;
                };
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.blue))
                    .child(text(badge, 10.5, p.blue).font_weight(FontWeight::SEMIBOLD))
            }
            FooterItem::ProjectDir => {
                let path = tab
                    .and_then(|t| t.session())
                    .map(|s| s.cwd.clone())
                    .or_else(|| project.map(|p| p.path.clone()));
                let name = project
                    .map(|p| p.name.clone())
                    .or_else(|| {
                        path.as_ref()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                    })?;
                let full = path
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| name.clone());
                chip(false, full)
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(name, 11., p.sub).min_w_0().truncate())
            }
            FooterItem::TurnCount => {
                let rounds = view.snapshot.as_ref().map_or(0, |s| s.rounds.len());
                let counts = report.map(|r| r.activity);
                let turns = counts.map_or(rounds as u64, |c| c[0].max(rounds as u64));
                let label = if chinese {
                    format!("{turns} 轮")
                } else {
                    format!("{turns} turns")
                };
                let tip = match counts {
                    Some([u, a, t]) => format!(
                        "{} · {label}\n{} {u} · {} {a} · {} {t}",
                        item.label(chinese),
                        self.t("用户", "User"),
                        self.t("助手", "Assistant"),
                        self.t("工具", "Tool")
                    ),
                    None => format!("{} · {label}", item.label(chinese)),
                };
                chip(false, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
            }
            FooterItem::ToolCalls => {
                let snap_steps = view.snapshot.as_ref().map_or(0u64, |s| {
                    s.items
                        .iter()
                        .filter(|i| matches!(i.body, Body::Step(_)))
                        .count() as u64
                });
                let calls = report.map_or(snap_steps, |r| r.activity[2].max(snap_steps));
                let label = if chinese {
                    format!("{calls} 次")
                } else {
                    format!("{calls} tools")
                };
                let mut tip = format!("{} · {label}", item.label(chinese));
                if let Some(r) = report {
                    let mut top: Vec<(&str, u64)> = r
                        .tools
                        .builtin
                        .iter()
                        .map(|(k, &v)| (k.as_str(), v))
                        .collect();
                    top.sort_by(|a, b| b.1.cmp(&a.1));
                    let summary = top
                        .into_iter()
                        .take(3)
                        .map(|(name, n)| format!("{name} ×{n}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    if !summary.is_empty() {
                        tip.push_str(&format!("\n{summary}"));
                    }
                }
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).font_family(mono))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_panel(Panel::Stats, cx)))
            }
            FooterItem::TaskProgress => {
                let tasks = view
                    .snapshot
                    .as_ref()
                    .map(|s| s.tasks.as_ref())
                    .filter(|t| !t.is_empty())?;
                let done = tasks.iter().filter(|t| t.state == State::Done).count();
                let total = tasks.len();
                let all_done = done == total;
                let label = format!("{done}/{total}");
                let tip = format!(
                    "{} · {label}\n{}",
                    item.label(chinese),
                    self.t("点击展开或收起任务清单", "Click to toggle task list")
                );
                let ink = if all_done { p.green } else { p.blue };
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., ink))
                    .child(text(label, 11., ink).font_family(mono))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(view) = ui.chat_mut(id) {
                            view.dock = !view.dock;
                            cx.notify();
                        }
                    }))
            }
            FooterItem::ActiveSubagents => {
                let count = self.linked_agent_count(id);
                if count == 0 {
                    return None;
                }
                let label = if chinese {
                    format!("{count} 子代理")
                } else {
                    format!("{count} agents")
                };
                let tip = format!(
                    "{} · {label}\n{}",
                    item.label(chinese),
                    self.t("点击切换子代理面板", "Click to toggle subagent view")
                );
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.blue))
                    .child(text(label, 11., p.blue).font_weight(FontWeight::MEDIUM))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_agents(id, cx)))
            }
            FooterItem::Provider => {
                let provider = tab.and_then(|t| t.provider.as_deref());
                let label = provider
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.t("官方", "Official").into());
                let tip = format!("{} · {label}", item.label(chinese));
                chip(false, tip)
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.sub).min_w_0().truncate())
            }
            FooterItem::SessionId => {
                let full_id = self
                    .agents
                    .live_source(id)
                    .map(|s| s.parent.clone())
                    .or_else(|| view.source.as_ref().map(|s| s.parent.clone()))?;
                let short: String = full_id.chars().take(6).collect();
                let label = format!("#{short}");
                let tip = format!(
                    "sessionId: {full_id}\n{}",
                    self.t("点击复制完整会话 ID", "Click to copy full sessionId")
                );
                let copied_msg = self.t("已复制会话 ID", "Copied sessionId");
                chip(true, tip)
                    .flex_none()
                    .child(icon(item.icon(), 11., p.muted))
                    .child(text(label, 11., p.muted).font_family(mono))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(full_id.clone()));
                        ui.show(copied_msg, cx);
                    }))
            }
        };
        Some(el.into_any_element())
    }
}
