//! 「用量概览」：时间与筛选条、四个主指标和趋势图、排行与构成、活跃时段、会话明细。
//! 点指标切换趋势和排行依据，点图上的时段让下方明细只看这一段，点排行项加入筛选。
use super::{
    MORE_SESSION_ROWS, SESSION_ROWS, UsageField, UsagePicker,
    aggregate::{
        DateBounds, Metric, OverviewSnapshot, Previous, Rank, Totals, TrendUnit, WindowMode,
        change_label, comma_count, compact_count, cost_label, format_hhmm, md_range, project_name,
        share_label, short_md, split_model,
    },
    charts::{
        ChartPalette, color_alpha, heatmap_grid, hourly_bars, metric_label, metric_name,
        trend_chart,
    },
    extract::{AnalyticsDataset, SourceId},
};
use crate::{
    editor::tool_icon, find::Line, model::Language, pricing::Pricing, style::*,
    workspace::Workspace,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, MouseDownEvent, Stateful, div, prelude::*, px, rgb,
};

const METRICS: [Metric; 4] = [
    Metric::Cost,
    Metric::Tokens,
    Metric::Sessions,
    Metric::CacheHit,
];
/// 排行最多单独列出的项数，其余合并成一行。
const RANK_ROWS: usize = 6;

/// 指标格里对比对象的叫法。窗口仍在进行时，对比的是上一周期的相同时长。
fn compare_label(mode: WindowMode, days: i64, partial: bool, lang: Language) -> String {
    match (mode, partial) {
        (WindowMode::Day, true) => lang.t("较昨日此时", "vs yesterday").into(),
        (WindowMode::Day, false) => lang.t("较前一日", "vs prev. day").into(),
        (WindowMode::Month, true) => lang.t("较上月同期", "vs last month").into(),
        (WindowMode::Month, false) => lang.t("较上月", "vs prev. month").into(),
        (WindowMode::Year, true) => lang.t("较去年同期", "vs last year").into(),
        (WindowMode::Year, false) => lang.t("较上一年", "vs prev. year").into(),
        (WindowMode::Week | WindowMode::Custom, _) if lang == Language::Chinese => {
            format!("较前 {days} 天")
        }
        (WindowMode::Week | WindowMode::Custom, _) => format!("vs prior {days}d"),
    }
}

fn chart_title(unit: TrendUnit, metric: Metric, lang: Language) -> String {
    let every = match unit {
        TrendUnit::Hour => lang.t("每小时", "Hourly"),
        TrendUnit::Day => lang.t("每日", "Daily"),
        TrendUnit::Week => lang.t("每周", "Weekly"),
        TrendUnit::Month => lang.t("每月", "Monthly"),
        TrendUnit::Year => lang.t("每年", "Yearly"),
    };
    let what = match metric {
        Metric::Cost => lang.t("费用", "cost"),
        Metric::Tokens => lang.t(" Token", "tokens"),
        Metric::Sessions => lang.t("会话", "sessions"),
        Metric::CacheHit => lang.t("缓存命中率", "cache hit rate"),
    };
    if lang == Language::Chinese {
        format!("{every}{what}")
    } else {
        format!("{every} {what}")
    }
}

/// 排行行的主值与次值；费用缺单价时主值为空，由调用方标注未定价。
fn rank_values<T>(r: &Rank<T>, by: Metric) -> (Option<String>, String) {
    let tokens = compact_count(r.tokens);
    let cost = r.cost_e14.map(Pricing::format_usd_e14);
    match by {
        Metric::Cost => (cost, tokens),
        Metric::Sessions => (Some(comma_count(r.sessions as u128)), tokens),
        Metric::Tokens | Metric::CacheHit => (Some(tokens), cost.unwrap_or_else(|| "—".into())),
    }
}

/// 超出上限的排行项合并成一行；只多出一项时直接列出。
fn split_rank<T>(rows: &[Rank<T>]) -> (&[Rank<T>], Option<Rank<usize>>) {
    if rows.len() <= RANK_ROWS + 1 {
        return (rows, None);
    }
    let (head, tail) = rows.split_at(RANK_ROWS);
    let priced = tail.iter().filter_map(|r| r.cost_e14);
    let rest = Rank {
        item: tail.len(),
        tokens: tail.iter().fold(0, |n, r| u64::saturating_add(n, r.tokens)),
        cost_e14: tail
            .iter()
            .any(|r| r.cost_e14.is_some())
            .then(|| priced.sum()),
        sessions: tail.iter().map(|r| r.sessions).sum(),
        share: tail.iter().map(|r| r.share).sum(),
    };
    (head, Some(rest))
}

/// 排行项左侧内容，模型另带中转路由。
struct RankName {
    icon: Option<Div>,
    name: String,
    route: Option<String>,
}

impl Workspace {
    pub(super) fn source_chip(&self, src: SourceId, p: Theme) -> Div {
        match src.tool() {
            Some(t) => tool_icon(t, p),
            None => div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(TERMINAL, 12., p.sub)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn usage_overview_body(
        &self,
        dataset: &AnalyticsDataset,
        snapshot: Option<&OverviewSnapshot>,
        date_error: Option<&'static str>,
        width: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let bounds = self.sessions.usage.window.bounds(self.prefs.lang).ok();
        let root = col()
            .w_full()
            .p(px(20.))
            .gap(px(14.))
            .child(self.usage_filter_bar(bounds.as_ref(), cp, p, cx));

        if let Some(err) = date_error {
            return root.child(
                cp.card()
                    .p(px(16.))
                    .child(text(err, 12.5, cp.rose).font_weight(FontWeight::MEDIUM)),
            );
        }
        let (Some(ov), Some(bounds)) = (snapshot, bounds) else {
            return root;
        };
        let root = root.child(self.usage_hero_card(ov, &bounds, width, cp, p, cx));
        if ov.totals.sessions == 0 {
            return root.child(self.usage_footnote(dataset, ov, p));
        }

        let models = self.usage_models_card(ov, cp, p, cx);
        let projects = self.usage_projects_card(ov, cp, p, cx);
        let sources = self.usage_sources_card(ov, cp, p, cx);
        let parts = self.usage_parts_card(ov, cp, p);
        // 卡片内边距不同，直接 flex_1 会分到不同的宽度，先套一层等宽格子。
        let cell = |card: Div| {
            row()
                .flex_1()
                .min_w_0()
                .items_stretch()
                .child(card.w_full())
        };
        let pair = |a: Div, b: Div| {
            row()
                .w_full()
                .gap(px(14.))
                .items_stretch()
                .child(cell(a))
                .child(cell(b))
        };
        let details = if width >= 1060. {
            row()
                .w_full()
                .gap(px(14.))
                .items_stretch()
                .child(cell(models))
                .child(cell(projects))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(14.))
                        .child(sources)
                        .child(parts.flex_1()),
                )
        } else if width >= 640. {
            col()
                .w_full()
                .gap(px(14.))
                .child(pair(models, projects))
                .child(pair(sources, parts))
        } else {
            col()
                .w_full()
                .gap(px(14.))
                .child(models)
                .child(projects)
                .child(sources)
                .child(parts)
        };

        root.child(details)
            // 单日视图的趋势图本身就按小时，不再重复一遍。
            .when(ov.unit != TrendUnit::Hour, |d| {
                d.child(self.usage_hourly_card(ov, cp, p))
            })
            .when(!ov.calendar.is_empty(), |d| {
                d.child(self.usage_heatmap_card(ov, cp, p, cx))
            })
            .child(self.usage_sessions_card(ov, width, cp, p, cx))
            .child(self.usage_footnote(dataset, ov, p))
    }

    /// 时间范围在前，其后是来源、项目与模型；生效中的条件加蓝色边框。
    fn usage_filter_bar(
        &self,
        bounds: Option<&DateBounds>,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let mode = u.window.mode;
        let ring = move |on: bool| {
            if on {
                color_alpha(cp.blue, 0x99)
            } else {
                cp.border
            }
        };
        let picker = |id: &'static str, on: bool, which: UsagePicker| {
            row()
                .id(id)
                .h(px(30.))
                .max_w(px(200.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(8.))
                .bg(rgb(cp.card))
                .border_1()
                .border_color(ring(on))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(cp.hover)))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        ui.sessions.usage.field = None;
                        ui.sessions.usage.picker = Some((which, e.position));
                        cx.notify();
                    }),
                )
        };
        let source = u
            .source
            .map(|s| s.label(lang))
            .unwrap_or_else(|| self.t("全部来源", "All sources"));
        let project = match &u.project_key {
            Some(key) => project_name(key, lang),
            None => self.t("全部项目", "All projects"),
        };

        let modes = [
            (WindowMode::Day, self.t("日", "Day")),
            (WindowMode::Week, self.t("近7天", "7D")),
            (WindowMode::Month, self.t("月", "Month")),
            (WindowMode::Year, self.t("年", "Year")),
            (WindowMode::Custom, self.t("自定义", "Custom")),
        ]
        .into_iter()
        .map(|(item, label)| {
            let on = mode == item;
            row()
                .id(("win-mode", item as usize))
                .h(px(26.))
                .px(px(9.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(rgb(cp.pill)).shadow_sm())
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.set_usage_window_mode(item, cx);
                }))
                .child(
                    text(label, 11.5, if on { p.text } else { p.sub }).font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    }),
                )
        });

        let range = bounds.map(|b| u.window.range_label(b)).unwrap_or_default();
        // 已经到今天时没有更晚的数据可看。
        let latest = bounds.is_some_and(|b| b.end_date >= jiff::Zoned::now().date());
        let span: Vec<AnyElement> = match mode {
            WindowMode::Week => vec![
                text(range, 11.5, p.sub)
                    .px(px(4.))
                    .whitespace_nowrap()
                    .into_any_element(),
            ],
            WindowMode::Custom => {
                let date = |id, field| {
                    self.usage_input_box(id, field, "YYYY-MM-DD", 108., cp, p, cx)
                        .into_any_element()
                };
                vec![
                    date("usage-custom-start", UsageField::CustomStart),
                    text("–", 12., p.muted).into_any_element(),
                    date("usage-custom-end", UsageField::CustomEnd),
                ]
            }
            WindowMode::Day | WindowMode::Month | WindowMode::Year => {
                let next = cp.ghost("win-next", CHEVRON, 22., p);
                vec![
                    row()
                        .h(px(30.))
                        .px(px(4.))
                        .gap(px(4.))
                        .rounded(px(8.))
                        .bg(rgb(cp.card))
                        .border_1()
                        .border_color(cp.border)
                        .child(
                            cp.ghost("win-prev", "ChevronLeft", 22., p)
                                .on_click(cx.listener(|ui, _, _, cx| ui.step_usage_window(-1, cx))),
                        )
                        .child(text(range, 11.5, p.text).font_weight(FontWeight::MEDIUM))
                        .child(if latest {
                            next.opacity(0.35).cursor_default()
                        } else {
                            next.on_click(cx.listener(|ui, _, _, cx| ui.step_usage_window(1, cx)))
                        })
                        .into_any_element(),
                ]
            }
        };

        row()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .child(
                row()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(rgb(cp.slot))
                    .flex_none()
                    .children(modes),
            )
            .children(span)
            .child(
                picker(
                    "usage-filter-src",
                    u.source.is_some(),
                    UsagePicker::OverviewSource,
                )
                .child(text(source, 12., p.text).truncate())
                .child(icon(DOWN, 11., p.muted)),
            )
            .child(
                picker(
                    "usage-filter-proj",
                    u.project_key.is_some(),
                    UsagePicker::OverviewProject,
                )
                .child(icon(FOLDER, 12., p.muted))
                .child(text(project, 12., p.text).truncate())
                .child(icon(DOWN, 11., p.muted)),
            )
            .child(
                self.usage_input_box(
                    "usage-filter-model",
                    UsageField::OverviewModel,
                    self.t("搜索模型…", "Filter model…"),
                    168.,
                    cp,
                    p,
                    cx,
                )
                // 宽度不够时先收窄，避免整条筛选栏换行。
                .flex_1()
                .min_w(px(88.))
                .max_w(px(220.))
                .when(
                    !u.model.query.is_empty() && u.field != Some(UsageField::OverviewModel),
                    |d| d.border_color(ring(true)),
                ),
            )
    }

    /// 四个主指标与趋势图合为一张卡：选中的指标决定图和排行看什么。
    #[allow(clippy::too_many_arguments)]
    fn usage_hero_card(
        &self,
        ov: &OverviewSnapshot,
        bounds: &DateBounds,
        width: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let now = jiff::Zoned::now();
        let previous = u.window.previous(bounds, &now);
        let narrow = width < 560.;
        let tiles = METRICS.into_iter().enumerate().map(|(i, m)| {
            self.usage_metric_tile(i, m, ov, bounds, previous.as_ref(), narrow, cp, p, cx)
        });
        let metrics = if narrow {
            let tiles: Vec<_> = tiles.collect();
            let mut tiles = tiles.into_iter();
            col().children((0..2).map(|line| {
                row()
                    .items_stretch()
                    .when(line == 0, |d| d.border_b_1().border_color(cp.divider))
                    .children(tiles.by_ref().take(2).collect::<Vec<_>>())
            }))
        } else {
            row().items_stretch().children(tiles)
        };

        let empty = ov.totals.sessions == 0;
        let head = row()
            .h(px(22.))
            .gap(px(8.))
            .child(
                text(chart_title(ov.unit, ov.metric, lang), 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(div().flex_1())
            .map(|d| {
                if ov.selected.is_some() {
                    d.child(
                        row()
                            .id("usage-clear-span")
                            .h(px(22.))
                            .px(px(8.))
                            .gap(px(5.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(color_alpha(cp.blue, if cp.light { 0x14 } else { 0x28 }))
                            .hover(move |s| s.bg(color_alpha(cp.blue, 0x38)))
                            .tooltip(
                                p.tip(self.t("恢复显示整个时间范围", "Show the whole range again")),
                            )
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.sessions.usage.clear_selection();
                                cx.notify();
                            }))
                            .child(
                                text(
                                    format!("{} {}", self.t("只看", "Only"), ov.selected_title),
                                    11.,
                                    p.text,
                                )
                                .font_weight(FontWeight::MEDIUM),
                            )
                            .child(icon(CROSS, 9., p.sub)),
                    )
                } else if empty {
                    d
                } else {
                    d.child(text(
                        self.t(
                            "点击图中时段，下方只看这一段",
                            "Click a period to drill down",
                        ),
                        11.,
                        p.muted,
                    ))
                }
            });

        cp.card()
            .child(metrics)
            .child(div().h(px(1.)).w_full().bg(cp.divider))
            .child(if empty {
                col()
                    .h(px(190.))
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(text(
                        self.t("这个时间范围内没有会话", "No sessions in this range"),
                        13.,
                        p.sub,
                    ))
                    .when(u.filtered(), |d| {
                        d.child(
                            p.button("usage-clear-filters", "")
                                .bg(rgb(cp.slot))
                                .child(text(self.t("清除筛选条件", "Clear filters"), 11.5, p.text))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.sessions.usage.refilter(|u| {
                                        u.source = None;
                                        u.project_path = None;
                                        u.project_key = None;
                                        u.model = Line::default();
                                        u.model_exact = false;
                                    });
                                    cx.notify();
                                })),
                        )
                    })
            } else {
                col()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(12.))
                    .gap(px(8.))
                    .child(head)
                    .child(trend_chart(
                        &ov.trend,
                        ov.unit,
                        ov.metric,
                        u.focused_trend_idx,
                        ov.selected,
                        ov.unpriced_tokens,
                        cp,
                        p,
                        lang,
                        cx,
                    ))
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_metric_tile(
        &self,
        index: usize,
        metric: Metric,
        ov: &OverviewSnapshot,
        bounds: &DateBounds,
        previous: Option<&Previous>,
        narrow: bool,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.prefs.lang;
        let on = ov.metric == metric;
        let blank = ov.only_unmeasured && metric != Metric::Sessions;
        let value = match metric {
            _ if blank => "—".into(),
            Metric::Sessions => comma_count(ov.totals.sessions as u128),
            _ => metric_label(&ov.totals, metric, ov.unpriced_tokens),
        };
        let change = previous.zip(ov.previous).and_then(|(range, before)| {
            if blank {
                return None;
            }
            let label = change_label(
                metric,
                ov.totals.value(metric)?,
                before.value(metric)?,
                lang,
            )?;
            let mode = self.sessions.usage.window.mode;
            Some((
                compare_label(mode, bounds.days(), range.partial, lang),
                label,
            ))
        });
        let right_edge = if narrow { index % 2 == 1 } else { index == 3 };
        let last_top = if narrow { 1 } else { 3 };
        // 卡片圆角 14 减去 1px 边框，悬停底色才不会露出直角。
        let corner = px(13.);

        col()
            .id(("usage-metric", index))
            .role(gpui::Role::Button)
            .aria_label(metric_name(metric, lang))
            .aria_selected(on)
            .relative()
            .flex_1()
            .min_w_0()
            .px(px(16.))
            .pt(px(12.))
            .pb(px(12.))
            .gap(px(3.))
            .cursor_pointer()
            .when(!right_edge, |d| d.border_r_1().border_color(cp.divider))
            .when(index == 0, |d| d.rounded_tl(corner))
            .when(index == last_top, |d| d.rounded_tr(corner))
            .hover(move |s| s.bg(rgb(cp.hover)))
            .tooltip(p.tip(self.usage_metric_tip(metric, ov, bounds, previous)))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.sessions.usage.metric = Some(metric);
                cx.notify();
            }))
            .child(
                text(
                    metric_name(metric, lang),
                    12.,
                    if on { p.text } else { p.sub },
                )
                .font_weight(if on {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                }),
            )
            .child(
                text(value, 24., p.text)
                    .font_weight(FontWeight::BOLD)
                    .truncate(),
            )
            .child(match change {
                Some((label, change)) => row()
                    .gap(px(5.))
                    .child(text(label, 11., p.muted).truncate())
                    .child(text(change, 11., p.text).flex_none()),
                None => {
                    row().child(text(self.usage_metric_note(metric, ov), 11., p.muted).truncate())
                }
            })
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .right(px(12.))
                        .bottom_0()
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(cp.blue)),
                )
            })
    }

    /// 没有可比的上一周期时，指标下方改为一条相关事实。
    fn usage_metric_note(&self, metric: Metric, ov: &OverviewSnapshot) -> String {
        let t = &ov.totals;
        let each = |value: String| format!("{} {value}", self.t("每会话", "Per session"));
        let sessions = t.sessions.max(1);
        match metric {
            _ if t.sessions == 0 => self.t("暂无记录", "No records").into(),
            Metric::Sessions => format!(
                "{} {}",
                comma_count(ov.total_messages as u128),
                self.t("条消息", "messages")
            ),
            _ if ov.only_unmeasured => self.t("日志没有用量记录", "Usage not recorded").into(),
            Metric::Cost => each(cost_label(
                t.cost_e14 / sessions as u128,
                t.total_tokens(),
                ov.unpriced_tokens,
            )),
            Metric::Tokens => each(compact_count(t.total_tokens() / sessions as u64)),
            Metric::CacheHit => {
                format!("{} {}", self.t("读取", "Read"), compact_count(t.tokens[2]))
            }
        }
    }

    /// 悬停时补充口径与次要数字，页面上不常驻。
    fn usage_metric_tip(
        &self,
        metric: Metric,
        ov: &OverviewSnapshot,
        bounds: &DateBounds,
        previous: Option<&Previous>,
    ) -> String {
        let lang = self.prefs.lang;
        let t = &ov.totals;
        let mut lines = Vec::<String>::new();
        let today = jiff::Zoned::now().date();
        let days = DateBounds {
            end_date: bounds.end_date.min(today).max(bounds.start_date),
            ..bounds.clone()
        }
        .days();
        let daily = |value: String| format!("{} {value}", self.t("日均", "Daily average"));
        match metric {
            Metric::Cost => {
                lines.push(
                    self.t("按本地模型单价估算", "Estimated from local model rates")
                        .into(),
                );
                if days > 1 {
                    lines.push(daily(cost_label(
                        t.cost_e14 / days as u128,
                        t.total_tokens(),
                        ov.unpriced_tokens,
                    )));
                }
                if ov.unpriced_tokens > 0 {
                    lines.push(format!(
                        "{} {}",
                        compact_count(ov.unpriced_tokens),
                        self.t("Token 没有单价，未计入", "tokens have no rate, excluded")
                    ));
                }
            }
            Metric::Tokens => {
                lines.push(format!(
                    "{} {}",
                    comma_count(u128::from(t.total_tokens())),
                    self.t("Token", "tokens")
                ));
                if days > 1 {
                    lines.push(daily(compact_count(t.total_tokens() / days as u64)));
                }
            }
            Metric::Sessions => {
                lines.push(format!(
                    "{} {}",
                    comma_count(ov.total_messages as u128),
                    self.t("条消息", "messages")
                ));
                if ov.unmeasured_sessions > 0 {
                    lines.push(format!(
                        "{} {}",
                        ov.unmeasured_sessions,
                        self.t("个会话没有用量记录", "sessions without usage records")
                    ));
                }
            }
            Metric::CacheHit => {
                let context = t.tokens[0]
                    .saturating_add(t.tokens[2])
                    .saturating_add(t.tokens[3]);
                lines.push(
                    self.t(
                        "缓存读取占全部上下文的比例",
                        "Cache reads as a share of all context",
                    )
                    .into(),
                );
                lines.push(format!(
                    "{} / {}",
                    compact_count(t.tokens[2]),
                    compact_count(context)
                ));
            }
        }
        if let Some((range, before)) = previous.zip(ov.previous)
            && !(ov.only_unmeasured && metric != Metric::Sessions)
        {
            let before: &Totals = &before;
            lines.push(format!(
                "{} {}{}{}",
                self.t("对比", "Compared with"),
                md_range(range.start_date, range.end_date),
                self.t("：", ": "),
                metric_label(before, metric, ov.unpriced_tokens)
            ));
        } else if lang == Language::Chinese {
            lines.push("上一周期的本地日志不完整，暂不对比".into());
        } else {
            lines.push("Not enough earlier history to compare".into());
        }
        lines.join("\n")
    }

    /// 卡片标题。选中时段后跟上时段名，滚动到下方也能看出范围。
    fn usage_card_head(
        &self,
        title: &'static str,
        ov: &OverviewSnapshot,
        right: Option<AnyElement>,
        p: Theme,
    ) -> Div {
        row()
            .h(px(20.))
            .gap(px(8.))
            .child(
                text(title, 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_none(),
            )
            .when(ov.selected.is_some(), |d| {
                d.child(text(ov.selected_title.clone(), 11., p.muted).truncate())
            })
            .child(div().flex_1())
            .children(right)
    }

    /// 排行卡右上角：筛选生效时给出清除入口，否则标明两列数值的含义。
    fn usage_rank_corner(
        &self,
        id: &'static str,
        filtered: bool,
        by: Metric,
        p: Theme,
        clear: impl Fn(&mut super::UsageState) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        if filtered {
            let cp = ChartPalette::from_theme(p);
            return row()
                .id(id)
                .flex_none()
                .cursor_pointer()
                .hover(|s| s.opacity(0.75))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.sessions.usage.refilter(|u| clear(u));
                    cx.notify();
                }))
                .child(
                    text(self.t("清除筛选", "Clear"), 11., cp.blue).font_weight(FontWeight::MEDIUM),
                )
                .into_any_element();
        }
        let label = match by {
            Metric::Cost => self.t("费用 · Token", "Cost · Tokens"),
            Metric::Sessions => self.t("会话 · Token", "Sessions · Tokens"),
            Metric::Tokens | Metric::CacheHit => self.t("Token · 费用", "Tokens · Cost"),
        };
        text(label, 11., p.muted).flex_none().into_any_element()
    }

    /// 排行的一行：名称、主值、次值，下方细条表示占合计的比例。
    #[allow(clippy::too_many_arguments)]
    fn usage_rank_row<T>(
        &self,
        id: (&'static str, usize),
        name: RankName,
        rank: &Rank<T>,
        by: Metric,
        on: bool,
        trail: Option<AnyElement>,
        cp: ChartPalette,
        p: Theme,
    ) -> Stateful<Div> {
        let (main, sub) = rank_values(rank, by);
        let width = (rank.share as f32).clamp(0., 1.);
        col()
            .id(id)
            .px(px(8.))
            .py(px(6.))
            .gap(px(5.))
            .rounded(px(7.))
            .when(on, |d| {
                d.bg(color_alpha(cp.blue, if cp.light { 0x12 } else { 0x26 }))
            })
            .child(
                row()
                    .h(px(18.))
                    .gap(px(8.))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .children(name.icon)
                            .child(
                                text(name.name, 12., p.text)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate(),
                            )
                            .children(
                                name.route
                                    .map(|r| text(r, 10.5, p.muted).min_w_0().truncate()),
                            ),
                    )
                    .children(trail)
                    .child(match main {
                        Some(value) => text(value, 12.5, p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_none(),
                        None => text(self.t("未定价", "Unpriced"), 11., cp.rose)
                            .font_weight(FontWeight::MEDIUM)
                            .flex_none(),
                    })
                    .child(
                        text(sub, 11., p.muted)
                            .w(px(52.))
                            .flex_none()
                            .text_right()
                            .whitespace_nowrap(),
                    ),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(cp.slot))
                    .when(width > 0., |d| {
                        d.child(
                            div()
                                .h_full()
                                .min_w(px(4.))
                                .w(gpui::relative(width))
                                .rounded_full()
                                .bg(rgb(cp.blue)),
                        )
                    }),
            )
    }

    /// 合并行。悬停列出被合并的各项，避免只看到一个总数。
    fn usage_rest_row<T>(
        &self,
        id: &'static str,
        rest: &Rank<usize>,
        rows: &[Rank<T>],
        name: impl Fn(&T) -> String,
        by: Metric,
        p: Theme,
    ) -> Stateful<Div> {
        const LISTED: usize = 12;
        let title = if self.prefs.lang == Language::Chinese {
            format!("其余 {} 项", rest.item)
        } else {
            format!("{} more", rest.item)
        };
        let mut tip: Vec<String> = rows
            .iter()
            .skip(RANK_ROWS)
            .take(LISTED)
            .map(|r| {
                let value = rank_values(r, by)
                    .0
                    .unwrap_or_else(|| self.t("未定价", "Unpriced").into());
                format!("{}  {value}", name(&r.item))
            })
            .collect();
        if rest.item > LISTED {
            tip.push("…".into());
        }
        let label = RankName {
            icon: None,
            name: title,
            route: None,
        };
        let cp = ChartPalette::from_theme(p);
        self.usage_rank_row((id, RANK_ROWS), label, rest, by, false, None, cp, p)
            .tooltip(p.tip(tip.join("\n")))
    }

    fn usage_models_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let u = &self.sessions.usage;
        let label = |model: &str| -> RankName {
            let (name, route) = split_model(model);
            RankName {
                icon: None,
                name: if name.is_empty() {
                    self.t("未记录模型", "Unknown model").into()
                } else {
                    name.into()
                },
                route: route.map(Into::into),
            }
        };
        let (head, rest) = split_rank(&ov.models);
        let rows: Vec<_> = head
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let on = u.model_exact && u.model.query.eq_ignore_ascii_case(&m.item);
                let known = !m.item.is_empty();
                let (pick, edit) = (m.item.clone(), m.item.clone());
                let pen = known.then(|| {
                    cp.ghost(("edit-rate", i), PEN, 18., p)
                        // 缺单价时常显，其余悬停该行才出现。
                        .when(m.cost_e14.is_some(), |d| {
                            d.invisible().group_hover("usage-model", |s| s.visible())
                        })
                        .tooltip(p.tip(self.t("维护模型单价", "Edit model rate")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.price_report(Some(edit.clone()), cx);
                        }))
                        .into_any_element()
                });
                self.usage_rank_row(
                    ("model-rank", i),
                    label(&m.item),
                    m,
                    ov.rank_by,
                    on,
                    pen,
                    cp,
                    p,
                )
                .group("usage-model")
                .when(known, |d| {
                    d.cursor_pointer()
                        .when(!on, |d| d.hover(move |s| s.bg(rgb(cp.hover))))
                        .tooltip(p.tip(m.item.clone()))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.usage.refilter(|u| {
                                u.model_exact = !on;
                                u.model = if on {
                                    Line::default()
                                } else {
                                    Line::from_text(pick.clone())
                                };
                            });
                            cx.notify();
                        }))
                })
            })
            .collect();
        let corner = self.usage_rank_corner(
            "clear-model-rank",
            u.model_exact,
            ov.rank_by,
            p,
            |u| {
                u.model = Line::default();
                u.model_exact = false;
            },
            cx,
        );
        self.usage_rank_card(
            self.t("模型", "Models"),
            ov,
            corner,
            rows,
            rest.map(|rest| {
                self.usage_rest_row(
                    "model-rest",
                    &rest,
                    &ov.models,
                    |m| label(m).name,
                    ov.rank_by,
                    p,
                )
            }),
            cp,
            p,
        )
    }

    fn usage_projects_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let (head, rest) = split_rank(&ov.projects);
        let rows: Vec<_> = head
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let on = u.project_key.as_deref() == Some(r.item.key.as_str());
                let item = r.item.clone();
                let tip = match &r.item.path {
                    Some(path) => path.display().to_string(),
                    None => project_name(&r.item.key, lang).to_owned(),
                };
                let name = RankName {
                    icon: None,
                    name: project_name(&r.item.key, lang).into(),
                    route: None,
                };
                self.usage_rank_row(("proj-rank", i), name, r, ov.rank_by, on, None, cp, p)
                    .cursor_pointer()
                    .when(!on, |d| d.hover(move |s| s.bg(rgb(cp.hover))))
                    .tooltip(p.tip(tip))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.sessions.usage.refilter(|u| {
                            u.project_path = item.path.clone().filter(|_| !on);
                            u.project_key = (!on).then(|| item.key.clone());
                        });
                        cx.notify();
                    }))
            })
            .collect();
        let corner = self.usage_rank_corner(
            "clear-proj-rank",
            u.project_key.is_some(),
            ov.rank_by,
            p,
            |u| {
                u.project_path = None;
                u.project_key = None;
            },
            cx,
        );
        self.usage_rank_card(
            self.t("项目", "Projects"),
            ov,
            corner,
            rows,
            rest.map(|rest| {
                self.usage_rest_row(
                    "proj-rest",
                    &rest,
                    &ov.projects,
                    |r| project_name(&r.key, lang).to_owned(),
                    ov.rank_by,
                    p,
                )
            }),
            cp,
            p,
        )
    }

    fn usage_sources_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let rows: Vec<_> = ov
            .sources
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let src = r.item;
                let on = u.source == Some(src);
                let name = RankName {
                    icon: Some(self.source_chip(src, p)),
                    name: src.label(lang).into(),
                    route: None,
                };
                self.usage_rank_row(("source-rank", i), name, r, ov.rank_by, on, None, cp, p)
                    .cursor_pointer()
                    .when(!on, |d| d.hover(move |s| s.bg(rgb(cp.hover))))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.sessions
                            .usage
                            .refilter(|u| u.source = (!on).then_some(src));
                        cx.notify();
                    }))
            })
            .collect();
        let corner = self.usage_rank_corner(
            "clear-source-rank",
            u.source.is_some(),
            ov.rank_by,
            p,
            |u| u.source = None,
            cx,
        );
        self.usage_rank_card(self.t("来源", "Sources"), ov, corner, rows, None, cp, p)
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_rank_card(
        &self,
        title: &'static str,
        ov: &OverviewSnapshot,
        corner: AnyElement,
        rows: Vec<Stateful<Div>>,
        rest: Option<Stateful<Div>>,
        cp: ChartPalette,
        p: Theme,
    ) -> Div {
        let empty = rows.is_empty();
        cp.card()
            .px(px(8.))
            .py(px(14.))
            .gap(px(8.))
            .child(self.usage_card_head(title, ov, Some(corner), p).px(px(8.)))
            .child(if empty {
                col().py(px(24.)).items_center().child(text(
                    self.t("没有用量记录", "No usage recorded"),
                    12.,
                    p.muted,
                ))
            } else {
                col().gap(px(2.)).children(rows).children(rest)
            })
    }

    /// Token 构成：一根分段条加四行图例，颜色只标记分项，文字不着色。
    fn usage_parts_card(&self, ov: &OverviewSnapshot, cp: ChartPalette, p: Theme) -> Div {
        let total = ov.parts.iter().fold(0, |n, v| u64::saturating_add(n, *v));
        let items = [
            (self.t("缓存读取", "Cache read"), 2),
            (self.t("输入", "Input"), 0),
            (self.t("缓存写入", "Cache write"), 3),
            (self.t("输出", "Output"), 1),
        ]
        .map(|(label, i)| {
            let share = ov.parts[i] as f64 / total.max(1) as f64;
            (label, ov.parts[i], share, cp.parts[i])
        });
        let shown: Vec<_> = items.iter().filter(|i| i.1 > 0).collect();
        let last = shown.len().saturating_sub(1);
        let corner = text(compact_count(total), 11., p.muted)
            .flex_none()
            .into_any_element();
        cp.card()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(self.usage_card_head(
                self.t("Token 构成", "Token breakdown"),
                ov,
                Some(corner),
                p,
            ))
            .child(
                row()
                    .w_full()
                    .h(px(10.))
                    .gap(px(2.))
                    .when(shown.is_empty(), |d| d.rounded_full().bg(rgb(cp.slot)))
                    // 圆角只加在首尾分段上，父级不会按圆角裁剪。
                    .children(shown.iter().enumerate().map(|(i, (_, _, share, color))| {
                        div()
                            .h_full()
                            .min_w(px(3.))
                            .w(gpui::relative(*share as f32))
                            .bg(rgb(*color))
                            .when(i == 0, |d| d.rounded_l(px(4.)))
                            .when(i == last, |d| d.rounded_r(px(4.)))
                    })),
            )
            .child(
                col()
                    .gap(px(7.))
                    .children(items.map(|(label, value, share, color)| {
                        row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded(px(2.5))
                                    .bg(rgb(color))
                                    .flex_none(),
                            )
                            .child(text(label, 12., p.sub).flex_1().min_w_0().truncate())
                            .child(
                                text(compact_count(value), 12.5, p.text)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(share_label(share * 100.), 11., p.muted)
                                    .w(px(40.))
                                    .flex_none()
                                    .text_right(),
                            )
                    })),
            )
    }

    fn usage_hourly_card(&self, ov: &OverviewSnapshot, cp: ChartPalette, p: Theme) -> Div {
        let peak = ov.peak_hour.map(|h| {
            text(
                format!("{} {h:02}:00", self.t("最活跃", "Busiest at")),
                11.,
                p.muted,
            )
            .flex_none()
            .into_any_element()
        });
        cp.card()
            .px(px(16.))
            .py(px(14.))
            .gap(px(10.))
            .child(self.usage_card_head(self.t("活跃时段", "Time of day"), ov, peak, p))
            .child(hourly_bars(
                &ov.hourly,
                ov.peak_hour,
                cp,
                p,
                self.prefs.lang,
            ))
    }

    /// 趋势图按周或按月合并时，用热力图补上每一天。
    fn usage_heatmap_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        cp.card()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(
                row()
                    .h(px(20.))
                    .child(
                        text(chart_title(TrendUnit::Day, ov.rank_by, lang), 13., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1())
                    .child(
                        row()
                            .gap(px(3.))
                            .child(text(self.t("少", "Less"), 10., p.muted))
                            .children(
                                cp.heat
                                    .into_iter()
                                    .map(|c| div().size(px(9.)).rounded(px(2.)).bg(rgb(c))),
                            )
                            .child(text(self.t("多", "More"), 10., p.muted)),
                    ),
            )
            .child(heatmap_grid(
                &ov.calendar,
                ov.rank_by,
                ov.selected,
                ov.unpriced_tokens,
                cp,
                p,
                lang,
                cx,
            ))
    }

    fn usage_sessions_card(
        &self,
        ov: &OverviewSnapshot,
        width: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let total = ov.sessions.len();
        let shown = total.min(SESSION_ROWS + self.sessions.usage.more_sessions);
        // 窄窗口优先保留标题，依次省去时间和消息数。
        let roomy = width >= 760.;
        let timed = width >= 900.;
        let project_width = px(if roomy { 160. } else { 124. });
        let order = match ov.rank_by {
            Metric::Cost => self.t("按费用排序", "by cost"),
            Metric::Tokens | Metric::CacheHit => self.t("按 Token 排序", "by tokens"),
            Metric::Sessions => self.t("最近的在前", "most recent first"),
        };
        let note = if lang == Language::Chinese {
            format!("共 {total} 个 · {order}")
        } else {
            format!("{total} total · {order}")
        };
        let cell = |value: String, width: f32, size: f32, color: u32| {
            text(value, size, color)
                .w(px(width))
                .flex_none()
                .text_right()
                .whitespace_nowrap()
        };
        let when = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms).map_or_else(
                |_| "—".into(),
                |ts| {
                    let z = ts.to_zoned(jiff::tz::TimeZone::system());
                    format!("{} {}", short_md(z.date()), format_hhmm(&z))
                },
            )
        };
        let heading = row()
            .px(px(8.))
            .pb(px(6.))
            .gap(px(10.))
            .border_b_1()
            .border_color(cp.divider)
            .child(text(self.t("会话", "Session"), 11., p.muted).flex_1())
            .child(
                text(self.t("项目", "Project"), 11., p.muted)
                    .w(project_width)
                    .flex_none(),
            )
            .when(timed, |d| {
                d.child(cell(
                    self.t("最近活动", "Last active").into(),
                    84.,
                    11.,
                    p.muted,
                ))
            })
            .when(roomy, |d| {
                d.child(cell(self.t("消息", "Msgs").into(), 52., 11., p.muted))
            })
            .child(cell("Token".into(), 64., 11., p.muted))
            .child(cell(self.t("费用", "Cost").into(), 68., 11., p.muted));
        let rows = ov.sessions.iter().take(shown).enumerate().map(|(i, s)| {
            let entry = s.entry_id;
            row()
                .id(("usage-session", i))
                .h(px(36.))
                .px(px(8.))
                .gap(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |st| st.bg(rgb(cp.hover)))
                .tooltip(p.tip(self.t("打开会话", "Open session")))
                .on_click(cx.listener(move |ui, _, _, cx| ui.open_usage_session(entry, cx)))
                .child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .child(self.source_chip(s.source, p))
                        .child(text(&s.title, 12., p.text).truncate()),
                )
                .child(
                    text(project_name(&s.project_key, lang), 11.5, p.sub)
                        .w(project_width)
                        .flex_none()
                        .truncate(),
                )
                .when(timed, |d| {
                    d.child(cell(when(s.updated_ms), 84., 11.5, p.sub))
                })
                .when(roomy, |d| {
                    d.child(cell(comma_count(s.messages as u128), 52., 11.5, p.sub))
                })
                .child(cell(
                    if s.tokens > 0 {
                        compact_count(s.tokens)
                    } else {
                        "—".into()
                    },
                    64.,
                    11.5,
                    p.sub,
                ))
                .child(
                    cell(
                        s.cost_e14
                            .map_or_else(|| "—".into(), Pricing::format_usd_e14),
                        68.,
                        12.,
                        p.text,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
        });
        cp.card()
            .px(px(8.))
            .py(px(14.))
            .gap(px(10.))
            .child(
                self.usage_card_head(
                    self.t("会话明细", "Sessions"),
                    ov,
                    Some(text(note, 11., p.muted).flex_none().into_any_element()),
                    p,
                )
                .px(px(8.)),
            )
            .child(if total == 0 {
                col().py(px(20.)).items_center().child(text(
                    self.t("该时段没有会话", "No sessions in this period"),
                    12.,
                    p.muted,
                ))
            } else {
                col().child(heading).child(col().pt(px(4.)).children(rows))
            })
            .when(shown < total, |d| {
                d.child(
                    row().justify_center().child(
                        p.button("usage-more-sessions", "")
                            .bg(rgb(cp.slot))
                            .child(text(
                                format!("{} {shown}/{total}", self.t("显示更多", "Show more")),
                                11.5,
                                p.sub,
                            ))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.sessions.usage.more_sessions += MORE_SESSION_ROWS;
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    fn usage_footnote(&self, dataset: &AnalyticsDataset, ov: &OverviewSnapshot, p: Theme) -> Div {
        let mut parts = vec![
            self.t(
                "根据本地日志和模型单价估算，不等同官方账单",
                "Estimated from local logs and model rates, not an official bill",
            )
            .to_owned(),
        ];
        if ov.unmeasured_sessions > 0 {
            parts.push(format!(
                "{} {}",
                ov.unmeasured_sessions,
                self.t(
                    "个会话没有用量记录，未计入 Token 和费用",
                    "sessions have no usage records and are excluded from tokens and cost"
                )
            ));
        }
        if dataset.partial || dataset.skipped > 0 {
            parts.push(
                self.t(
                    "部分日志不完整或已跳过",
                    "Some logs were incomplete or skipped",
                )
                .into(),
            );
        }
        row()
            .px(px(4.))
            .child(text(parts.join(" · "), 11., p.muted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_wording_follows_the_window() {
        let zh = |mode, days, partial| compare_label(mode, days, partial, Language::Chinese);
        assert_eq!(zh(WindowMode::Day, 1, true), "较昨日此时");
        assert_eq!(zh(WindowMode::Day, 1, false), "较前一日");
        assert_eq!(zh(WindowMode::Week, 7, true), "较前 7 天");
        assert_eq!(zh(WindowMode::Month, 31, true), "较上月同期");
        assert_eq!(zh(WindowMode::Custom, 40, false), "较前 40 天");
        assert_eq!(
            compare_label(WindowMode::Week, 7, true, Language::English),
            "vs prior 7d"
        );
        assert_eq!(
            chart_title(TrendUnit::Day, Metric::Tokens, Language::Chinese),
            "每日 Token"
        );
        assert_eq!(
            chart_title(TrendUnit::Month, Metric::CacheHit, Language::English),
            "Monthly cache hit rate"
        );
    }

    #[test]
    fn long_rankings_fold_into_one_row() {
        let rank = |n: usize, cost| Rank {
            item: n,
            tokens: 10,
            cost_e14: cost,
            sessions: 1,
            share: 0.1,
        };
        let seven: Vec<_> = (0..7).map(|n| rank(n, Some(1))).collect();
        let (head, rest) = split_rank(&seven);
        assert_eq!(head.len(), 7);
        assert!(rest.is_none());

        let nine: Vec<_> = (0..9).map(|n| rank(n, (n == 6).then_some(5))).collect();
        let (head, rest) = split_rank(&nine);
        let rest = rest.unwrap();
        assert_eq!(head.len(), RANK_ROWS);
        assert_eq!((rest.item, rest.tokens, rest.sessions), (3, 30, 3));
        assert_eq!(rest.cost_e14, Some(5));
        assert!((rest.share - 0.3).abs() < 1e-9);

        // 有单价的排在前面时，合并项可能全部未定价。
        let nine: Vec<_> = (0..9).map(|n| rank(n, (n < 6).then_some(5))).collect();
        assert_eq!(split_rank(&nine).1.unwrap().cost_e14, None);
        assert_eq!(rank_values(&nine[8], Metric::Cost).0, None);
        assert_eq!(rank_values(&nine[8], Metric::Tokens).1, "—");
    }
}
