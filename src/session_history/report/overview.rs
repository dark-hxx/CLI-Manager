//! Stitch V2 精工版「用量概览」视图（2 层头部 + 4 KPI + 2:1 Hero + 3 差异化分析卡 + 24h/热力图 + 下钻表）。
use super::{
    UsageField, UsagePicker,
    aggregate::{
        Granularity, OverviewSnapshot, WindowMode, comma_count, compact_count, cost_label,
        format_hhmm, format_pct, project_name, share_label, split_model,
    },
    charts::{
        ChartPalette, color_alpha, donut_chart, heatmap_grid, heatmap_weeks, hourly_bars,
        sparkline, trend_chart,
    },
    extract::{AnalyticsDataset, SourceId},
};
use crate::{
    editor::tool_icon, model::Language, pricing::Pricing, settings::mix, style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, MouseDownEvent, div, prelude::*, px, rgb};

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
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let wide = width >= 1060.;
        let medium = width >= 760.;

        // 第 2 层紧凑筛选条
        let src_label = u
            .source
            .map(|s| s.label(lang))
            .unwrap_or_else(|| self.t("全部来源", "All sources"));
        let proj_label = match &u.project_key {
            Some(key) => project_name(key, lang).to_owned(),
            None => self.t("全部项目", "All projects").to_owned(),
        };

        let filter_bar =
            row()
                .w_full()
                .flex_wrap()
                .gap(px(8.))
                .items_center()
                .child(
                    row()
                        .id("usage-filter-src")
                        .h(px(30.))
                        .px(px(10.))
                        .gap(px(6.))
                        .rounded(px(8.))
                        .bg(rgb(cp.card))
                        .border_1()
                        .border_color(cp.border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(cp.hover)))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                ui.sessions.usage.field = None;
                                ui.sessions.usage.picker =
                                    Some((UsagePicker::OverviewSource, e.position));
                                cx.notify();
                            }),
                        )
                        .child(text(src_label, 12., p.text).font_weight(FontWeight::MEDIUM))
                        .child(icon(DOWN, 11., p.muted)),
                )
                .child(
                    row()
                        .id("usage-filter-proj")
                        .h(px(30.))
                        .max_w(px(200.))
                        .px(px(10.))
                        .gap(px(6.))
                        .rounded(px(8.))
                        .bg(rgb(cp.card))
                        .border_1()
                        .border_color(cp.border)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(cp.hover)))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                ui.sessions.usage.field = None;
                                ui.sessions.usage.picker =
                                    Some((UsagePicker::OverviewProject, e.position));
                                cx.notify();
                            }),
                        )
                        .child(icon(FOLDER, 12., p.muted))
                        .child(text(proj_label, 12., p.text).truncate())
                        .child(icon(DOWN, 11., p.muted)),
                )
                .child(self.usage_input_box(
                    "usage-filter-model",
                    UsageField::OverviewModel,
                    self.t("搜索模型…", "Filter model…"),
                    168.,
                    cp,
                    p,
                    cx,
                ))
                .child(div().flex_1().min_w_0())
                .child(
                    row()
                        .p(px(2.))
                        .gap(px(2.))
                        .rounded(px(8.))
                        .bg(rgb(cp.slot))
                        .flex_none()
                        .children(
                            [
                                (WindowMode::Day, self.t("日", "Day")),
                                (WindowMode::Week, self.t("近7天", "7D")),
                                (WindowMode::Month, self.t("月", "Month")),
                                (WindowMode::Year, self.t("年", "Year")),
                                (WindowMode::Custom, self.t("自定义", "Custom")),
                            ]
                            .into_iter()
                            .map(|(mode, label)| {
                                let on = u.window.mode == mode;
                                row()
                                    .id(("win-mode", mode as usize))
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(rgb(cp.pill)).shadow_sm())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.set_usage_window_mode(mode, cx);
                                    }))
                                    .child(
                                        text(label, 11.5, if on { p.text } else { p.sub })
                                            .font_weight(if on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            }),
                                    )
                            }),
                        ),
                )
                .when(
                    matches!(
                        u.window.mode,
                        WindowMode::Day | WindowMode::Month | WindowMode::Year
                    ),
                    |r| {
                        let mid = match u.window.mode {
                            WindowMode::Day => u.window.day.to_string(),
                            WindowMode::Month => {
                                format!("{}-{:02}", u.window.month.0, u.window.month.1)
                            }
                            WindowMode::Year => u.window.year.to_string(),
                            _ => String::new(),
                        };
                        r.child(
                            row()
                                .h(px(30.))
                                .px(px(4.))
                                .gap(px(4.))
                                .rounded(px(8.))
                                .bg(rgb(cp.card))
                                .border_1()
                                .border_color(cp.border)
                                .child(cp.ghost("win-prev", "ChevronLeft", 22., p).on_click(
                                    cx.listener(|ui, _, _, cx| ui.step_usage_window(-1, cx)),
                                ))
                                .child(text(mid, 11.5, p.text).font_weight(FontWeight::MEDIUM))
                                .child(cp.ghost("win-next", CHEVRON, 22., p).on_click(
                                    cx.listener(|ui, _, _, cx| ui.step_usage_window(1, cx)),
                                )),
                        )
                    },
                )
                .when(u.window.mode == WindowMode::Custom, |r| {
                    r.child(self.usage_input_box(
                        "usage-custom-start",
                        UsageField::CustomStart,
                        "YYYY-MM-DD",
                        108.,
                        cp,
                        p,
                        cx,
                    ))
                    .child(text("–", 12., p.muted))
                    .child(self.usage_input_box(
                        "usage-custom-end",
                        UsageField::CustomEnd,
                        "YYYY-MM-DD",
                        108.,
                        cp,
                        p,
                        cx,
                    ))
                })
                // 窄时会独占一行，改由刷新按钮的提示给出。
                .when(width >= 900., |r| {
                    r.child(
                        text(
                            format!(
                                "{} {}",
                                self.t("更新于", "Updated"),
                                format_hhmm(&dataset.scanned_at)
                            ),
                            11.,
                            p.muted,
                        )
                        .flex_none(),
                    )
                });

        let mut root = col().w_full().p(px(20.)).gap(px(14.)).child(filter_bar);

        if let Some(err) = date_error {
            return root.child(
                cp.card()
                    .p(px(16.))
                    .child(text(err, 12.5, cp.rose).font_weight(FontWeight::MEDIUM)),
            );
        }

        let Some(ov) = snapshot else {
            return root;
        };

        // 第 1 行 — 4 列高张力 KPI 指标卡
        let tok_spark: Vec<f64> = ov.trend.iter().map(|b| b.total_tokens as f64).collect();
        let cost_spark: Vec<f64> = ov.trend.iter().map(|b| b.cost_e14 as f64).collect();
        let sess_spark: Vec<f64> = ov.trend.iter().map(|b| b.sessions as f64).collect();
        let kpi_cards = [
            self.kpi_card(
                self.t("总 Token", "Total tokens"),
                cp.blue,
                format!(
                    "{} {}",
                    self.t("日均", "Avg"),
                    compact_count(ov.avg_daily_tokens)
                ),
                if ov.only_unmeasured {
                    "—".into()
                } else {
                    compact_count(ov.total_tokens)
                },
                if ov.only_unmeasured {
                    self.t("无用量证据", "Unmeasured").into()
                } else {
                    comma_count(u128::from(ov.total_tokens))
                },
                sparkline(tok_spark, cp.blue),
                cp,
                p,
            ),
            self.kpi_card(
                self.t("估算费用", "Est. cost"),
                cp.amber,
                format!(
                    "{} {}",
                    self.t("覆盖", "Cov"),
                    format_pct(ov.priced_coverage_pct)
                ),
                if ov.only_unmeasured {
                    "—".into()
                } else {
                    cost_label(ov.total_cost_e14, ov.total_tokens, ov.unpriced_tokens)
                },
                if ov.unpriced_tokens > 0 {
                    format!(
                        "{} {}",
                        compact_count(ov.unpriced_tokens),
                        self.t("未定价", "unpriced")
                    )
                } else {
                    self.t("本地单价估算", "Local rate estimate").into()
                },
                sparkline(cost_spark, cp.amber),
                cp,
                p,
            ),
            self.kpi_card(
                self.t("会话数", "Sessions"),
                cp.purple,
                format!(
                    "{} {}",
                    comma_count(ov.total_messages as u128),
                    self.t("条消息", "msgs")
                ),
                comma_count(ov.total_sessions as u128),
                format!(
                    "{} {} / {}",
                    self.t("均", "Avg"),
                    compact_count(ov.tokens_per_session),
                    self.t("会话", "session")
                ),
                sparkline(sess_spark, cp.purple),
                cp,
                p,
            ),
            self.kpi_card(
                self.t("缓存命中率", "Cache hit rate"),
                cp.teal,
                format!(
                    "{} {}",
                    self.t("读取", "Read"),
                    compact_count(ov.tokens_by_part[2])
                ),
                if ov.only_unmeasured {
                    "—".into()
                } else {
                    format_pct(ov.cache_hit_pct)
                },
                format!(
                    "{} {}",
                    self.t("上下文", "Context"),
                    compact_count(
                        ov.tokens_by_part[0]
                            .saturating_add(ov.tokens_by_part[2])
                            .saturating_add(ov.tokens_by_part[3])
                    )
                ),
                col().h(px(28.)).justify_center().child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(cp.slot))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(
                                    (ov.cache_hit_pct / 100.0).clamp(0.0, 1.0) as f32
                                ))
                                .rounded_full()
                                .bg(rgb(cp.teal)),
                        ),
                ),
                cp,
                p,
            ),
        ];
        let kpi_row = if wide {
            let mut r = row().w_full().gap(px(14.)).items_stretch();
            for c in kpi_cards {
                r = r.child(c.flex_1());
            }
            r
        } else {
            let [a, b, c, d] = kpi_cards;
            col()
                .w_full()
                .gap(px(12.))
                .child(
                    row()
                        .w_full()
                        .gap(px(12.))
                        .child(a.flex_1())
                        .child(b.flex_1()),
                )
                .child(
                    row()
                        .w_full()
                        .gap(px(12.))
                        .child(c.flex_1())
                        .child(d.flex_1()),
                )
        };
        root = root.child(kpi_row);

        // 第 2 行 — Hero 非对称 2:1 并排（趋势图 + 环形构成）
        let trend_card = self.usage_trend_card(ov, cp, p, cx);
        let donut_card = self.usage_donut_card(ov, cp, p);
        let hero_row = if wide {
            row()
                .w_full()
                .gap(px(14.))
                .items_stretch()
                .child(trend_card.flex_1().min_w_0())
                .child(donut_card.w(px(330.)).flex_none())
        } else {
            col()
                .w_full()
                .gap(px(14.))
                .child(trend_card)
                .child(donut_card)
        };
        root = root.child(hero_row);

        // 第 3 行 — 3 列差异化卡片（Stripe 行内底柱填充 / 原生表格 / 紧凑堆叠条）
        let proj_card = self.usage_projects_card(ov, cp, p, cx);
        let model_card = self.usage_models_card(ov, cp, p, cx);
        let src_card = self.usage_sources_card(ov, cp, p);
        let mid_row = if wide {
            row()
                .w_full()
                .gap(px(14.))
                .items_stretch()
                .child(proj_card.flex_1().min_w_0())
                .child(model_card.flex_1().min_w_0())
                .child(src_card.flex_1().min_w_0())
        } else if medium {
            col()
                .w_full()
                .gap(px(14.))
                .child(
                    row()
                        .w_full()
                        .gap(px(14.))
                        .child(proj_card.flex_1())
                        .child(model_card.flex_1()),
                )
                .child(src_card)
        } else {
            col()
                .w_full()
                .gap(px(14.))
                .child(proj_card)
                .child(model_card)
                .child(src_card)
        };
        root = root.child(mid_row);

        // 第 4 行 — 2 列时间行为分析（24h 活跃柱 + 会话热力图）
        let hourly_card = self.usage_hourly_card(ov, cp, p);
        let heat_card = self.usage_heatmap_card(ov, cp, p, cx);
        // 半年以上的热力图独占一行，否则方块过小。
        let long_heat = ov.granularity == Granularity::Day && heatmap_weeks(&ov.heatmap) > 26;
        let time_row = if medium && !long_heat {
            row()
                .w_full()
                .gap(px(14.))
                .items_stretch()
                .child(hourly_card.flex_1().min_w_0())
                .child(heat_card.flex_1().min_w_0())
        } else {
            col()
                .w_full()
                .gap(px(14.))
                .child(hourly_card)
                .child(heat_card)
        };
        root = root.child(time_row);

        // 第 5 行 — 下钻表
        root = root.child(self.usage_drilldown_card(ov, width, cp, p, cx));

        // 底部极简免责声明
        let mut note_parts = vec![self
            .t(
                "本地历史估算 · 基于日志 usage 与本地模型单价，不等同官方账单。",
                "Local estimate based on verified history logs and local rates. Not an official bill.",
            )
            .to_owned()];
        if ov.unmeasured_sessions > 0 {
            note_parts.push(if lang == Language::Chinese {
                format!(
                    "{} 个会话仅有活动记录（未计入 Token/费用）。",
                    ov.unmeasured_sessions
                )
            } else {
                format!(
                    "{} unmeasured sessions excluded from tokens/cost.",
                    ov.unmeasured_sessions
                )
            });
        }
        if dataset.partial || dataset.skipped > 0 {
            note_parts.push(
                self.t(
                    "部分记录不完整或已跳过。",
                    "Partial results (some records skipped).",
                )
                .into(),
            );
        }
        root.child(row().px(px(4.)).gap(px(6.)).child(text(
            format!("ⓘ {}", note_parts.join(" · ")),
            11.,
            p.muted,
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn kpi_card(
        &self,
        label: &'static str,
        tint: u32,
        pill: String,
        value: String,
        sub: String,
        footer: Div,
        cp: ChartPalette,
        p: Theme,
    ) -> Div {
        cp.card()
            .px(px(18.))
            .py(px(14.))
            .gap(px(6.))
            .child(
                row()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(tint)).flex_none())
                            .child(text(label, 12., p.sub).font_weight(FontWeight::MEDIUM)),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(color_alpha(tint, if cp.light { 0x14 } else { 0x20 }))
                            .child(
                                text(pill, 10.5, tint)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate(),
                            ),
                    ),
            )
            .child(
                row()
                    .items_baseline()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        text(value, 26., p.text)
                            .font_weight(FontWeight::BOLD)
                            .truncate(),
                    )
                    .child(text(sub, 11., p.muted).truncate()),
            )
            .child(footer)
    }

    fn usage_trend_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let vis = self.sessions.usage.vis;
        let focus = self.sessions.usage.focused_trend_idx;
        let part = cp.parts();
        let peak_sub = ov
            .peak_index
            .and_then(|i| ov.trend.get(i))
            .map(|b| {
                format!(
                    "{} {} {}",
                    b.title,
                    self.t("峰值", "peak"),
                    compact_count(b.total_tokens)
                )
            })
            .unwrap_or_else(|| self.t("暂无峰值", "No peak").into());

        let chip =
            |id: &'static str,
             label: &'static str,
             on: bool,
             color: u32,
             toggle: fn(&mut crate::session_history::report::charts::TrendVisibility)| {
                row()
                    .id(id)
                    .px(px(8.))
                    .py(px(3.))
                    .gap(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(rgb(if on {
                        mix(cp.card, color, if cp.light { 8 } else { 18 })
                    } else {
                        cp.card
                    }))
                    .hover(move |s| s.border_color(color_alpha(color, 0x77)))
                    .border_1()
                    .border_color(if on {
                        color_alpha(color, 0x44)
                    } else {
                        cp.border
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        toggle(&mut ui.sessions.usage.vis);
                        cx.notify();
                    }))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(if on {
                        color
                    } else {
                        mix(cp.card, color, 45)
                    })))
                    .child(
                        text(label, 11., if on { p.text } else { p.muted }).font_weight(if on {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        }),
                    )
            };

        cp.card()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .justify_between()
                    .child(
                        row()
                            .gap(px(8.))
                            .items_baseline()
                            .child(
                                text(
                                    self.t("Token 与费用趋势", "Token & cost trend"),
                                    14.,
                                    p.text,
                                )
                                .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(text(peak_sub, 11.5, p.muted)),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap(px(5.))
                            .child(chip(
                                "tr-total",
                                self.t("总 Token", "Total"),
                                vis.total,
                                cp.blue,
                                |v| v.total = !v.total,
                            ))
                            .child(chip(
                                "tr-cost",
                                self.t("费用", "Cost"),
                                vis.cost,
                                cp.amber,
                                |v| v.cost = !v.cost,
                            ))
                            .child(chip(
                                "tr-in",
                                self.t("输入", "In"),
                                vis.input,
                                part[0],
                                |v| v.input = !v.input,
                            ))
                            .child(chip(
                                "tr-out",
                                self.t("输出", "Out"),
                                vis.output,
                                part[1],
                                |v| v.output = !v.output,
                            ))
                            .child(chip(
                                "tr-cw",
                                self.t("缓存写", "Write"),
                                vis.cache_write,
                                part[3],
                                |v| v.cache_write = !v.cache_write,
                            ))
                            .child(chip(
                                "tr-cr",
                                self.t("缓存读", "Read"),
                                vis.cache_read,
                                part[2],
                                |v| v.cache_read = !v.cache_read,
                            )),
                    ),
            )
            .child(trend_chart(
                ov.trend.clone(),
                vis,
                focus,
                ov.peak_index,
                ov.unpriced_tokens,
                cp,
                p,
                lang,
                cx,
            ))
    }

    fn usage_donut_card(&self, ov: &OverviewSnapshot, cp: ChartPalette, p: Theme) -> Div {
        let total = ov.total_tokens.max(1) as f64;
        let part = cp.parts();
        let items = [
            (
                self.t("缓存读取", "Cache read"),
                ov.tokens_by_part[2],
                part[2],
            ),
            (self.t("输入", "Input"), ov.tokens_by_part[0], part[0]),
            (
                self.t("缓存写入", "Cache write"),
                ov.tokens_by_part[3],
                part[3],
            ),
            (self.t("输出", "Output"), ov.tokens_by_part[1], part[1]),
        ];
        cp.card()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(self.t("Token 构成", "Composition"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(color_alpha(cp.teal, if cp.light { 0x16 } else { 0x24 }))
                            .child(
                                text(
                                    format!(
                                        "{} {}",
                                        format_pct(ov.cache_hit_pct),
                                        self.t("命中", "hit")
                                    ),
                                    10.5,
                                    cp.teal,
                                )
                                .font_weight(FontWeight::MEDIUM),
                            ),
                    ),
            )
            .child(row().justify_center().py(px(4.)).child(donut_chart(
                items.into_iter().map(|(_, v, c)| (v, c)).collect(),
                if ov.only_unmeasured {
                    "—".into()
                } else {
                    compact_count(ov.total_tokens)
                },
                self.t("总 Token", "Total").into(),
                cp,
                p,
            )))
            .child(
                col()
                    .gap(px(6.))
                    .children(items.into_iter().map(|(label, val, col_hex)| {
                        row()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(rgb(col_hex))
                                    .flex_none(),
                            )
                            .child(text(label, 12., p.sub).flex_1())
                            .child(
                                text(compact_count(val), 12., p.text)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(format_pct(val as f64 / total * 100.0), 11., p.muted)
                                    .w(px(44.))
                                    .text_right(),
                            )
                    })),
            )
    }

    fn usage_projects_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let has_filter =
            self.sessions.usage.project_path.is_some() || self.sessions.usage.project_key.is_some();
        cp.card()
            .p(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(self.t("项目排行", "Projects"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(if has_filter {
                        row()
                            .id("clear-proj-rank")
                            .cursor_pointer()
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.sessions.usage.project_path = None;
                                ui.sessions.usage.project_key = None;
                                cx.notify();
                            }))
                            .child(text(self.t("清除过滤", "Clear"), 11., cp.blue))
                            .into_any_element()
                    } else {
                        row()
                            .child(text(self.t("点击过滤", "Click to filter"), 11., p.muted))
                            .into_any_element()
                    }),
            )
            .child(if ov.projects.is_empty() {
                col()
                    .h(px(160.))
                    .justify_center()
                    .items_center()
                    .child(text(
                        self.t("暂无项目数据", "No project data"),
                        12.,
                        p.muted,
                    ))
            } else {
                col()
                    .gap(px(5.))
                    .children(ov.projects.iter().take(6).enumerate().map(|(i, proj)| {
                        let selected = self
                            .sessions
                            .usage
                            .project_key
                            .as_deref()
                            .is_some_and(|k| k == proj.project_key);
                        let pk = proj.project_key.clone();
                        let pp = proj.project_path.clone();
                        let fill_alpha = if selected {
                            if cp.light { 0x24 } else { 0x38 }
                        } else if cp.light {
                            0x14
                        } else {
                            0x22
                        };
                        div()
                            .id(("proj-rank", i))
                            .relative()
                            .h(px(34.))
                            .rounded(px(7.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .bg(rgb(if cp.light {
                                0xf8fafc
                            } else {
                                mix(cp.card, p.text, 3)
                            }))
                            .hover(move |s| s.bg(rgb(cp.slot)))
                            .when(selected, |d| d.border_l_2().border_color(rgb(cp.blue)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if selected {
                                    ui.sessions.usage.project_path = None;
                                    ui.sessions.usage.project_key = None;
                                } else {
                                    ui.sessions.usage.project_path = pp.clone();
                                    ui.sessions.usage.project_key = Some(pk.clone());
                                }
                                ui.sessions.usage.focused_trend_idx = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left_0()
                                    .w(gpui::relative((proj.ratio as f32).clamp(0.04, 1.0)))
                                    .bg(color_alpha(cp.blue, fill_alpha)),
                            )
                            .child(
                                row()
                                    .relative()
                                    .size_full()
                                    .px(px(10.))
                                    .gap(px(8.))
                                    .items_center()
                                    .child(
                                        text(
                                            project_name(&proj.project_key, self.prefs.lang),
                                            12.,
                                            p.text,
                                        )
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                    )
                                    .child(
                                        text(
                                            if ov.only_unmeasured {
                                                format!("{} {}", proj.sessions, self.t("会话", "s"))
                                            } else {
                                                compact_count(proj.tokens)
                                            },
                                            12.,
                                            p.text,
                                        )
                                        .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .when(!ov.only_unmeasured, |r| {
                                        r.child(
                                            text(
                                                cost_label(
                                                    proj.cost_e14,
                                                    proj.tokens,
                                                    ov.unpriced_tokens,
                                                ),
                                                11.,
                                                p.muted,
                                            )
                                            .w(px(58.))
                                            .flex_none()
                                            .text_right(),
                                        )
                                    }),
                            )
                    }))
            })
    }

    fn usage_models_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        cp.card()
            .p(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(self.t("模型用量与单价", "Models & pricing"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text(
                        if lang == Language::Chinese {
                            format!("{} 个模型", ov.models.len())
                        } else {
                            format!("{} models", ov.models.len())
                        },
                        11.,
                        p.muted,
                    )),
            )
            .child(
                row()
                    .pb(px(6.))
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(cp.divider)
                    .child(
                        text(self.t("模型", "Model"), 11., p.muted)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        text("Token", 11., p.muted)
                            .w(px(56.))
                            .flex_none()
                            .text_right(),
                    )
                    .child(
                        text(self.t("估算", "Est."), 11., p.muted)
                            .w(px(62.))
                            .flex_none()
                            .text_right(),
                    )
                    .child(div().w(px(22.)).flex_none()),
            )
            .child(if ov.models.is_empty() {
                col()
                    .h(px(140.))
                    .justify_center()
                    .items_center()
                    .child(text(self.t("暂无模型数据", "No model data"), 12., p.muted))
            } else {
                col().children(ov.models.iter().take(6).enumerate().map(|(i, m)| {
                    let id = m.model.clone();
                    row()
                        .h(px(38.))
                        .gap(px(6.))
                        .items_center()
                        .border_b_1()
                        .border_color(cp.divider)
                        .child(
                            self.usage_model_label(&m.model, p.text, p)
                                .id(("model-rank", i))
                                .flex_1()
                                .when(!m.model.is_empty(), |d| d.tooltip(p.tip(m.model.clone()))),
                        )
                        .child(
                            text(compact_count(m.total_tokens), 11.5, p.text)
                                .font_weight(FontWeight::MEDIUM)
                                .w(px(56.))
                                .flex_none()
                                .text_right(),
                        )
                        .child(match m.cost_e14 {
                            Some(c) => text(Pricing::format_usd_e14(c), 11.5, p.sub)
                                .w(px(62.))
                                .flex_none()
                                .text_right(),
                            None => div().w(px(62.)).flex_none().flex().justify_end().child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(color_alpha(cp.rose, if cp.light { 0x16 } else { 0x24 }))
                                    .child(text(self.t("未定价", "Unpriced"), 10., cp.rose)),
                            ),
                        })
                        .child(div().w(px(22.)).flex_none().when(!id.is_empty(), |d| {
                            d.child(
                                cp.ghost(("edit-rate", i), PEN, 22., p)
                                    .tooltip(p.tip(self.t("维护模型单价", "Edit model rate")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.price_report(Some(id.clone()), cx);
                                    })),
                            )
                        }))
                }))
            })
    }

    /// 模型主名加路由前缀两行；没有前缀时只有一行。
    pub(super) fn usage_model_label(&self, model: &str, color: u32, p: Theme) -> Div {
        let (name, route) = split_model(model);
        let name = if name.is_empty() {
            self.t("未记录模型", "Unknown")
        } else {
            name
        };
        col()
            .min_w_0()
            .child(text(name, 11.5, color).truncate())
            .children(route.map(|r| text(r, 10., p.muted).truncate()))
    }

    fn usage_sources_card(&self, ov: &OverviewSnapshot, cp: ChartPalette, p: Theme) -> Div {
        let lang = self.prefs.lang;
        let part = cp.parts();
        let legend = [
            (self.t("输入", "In"), 0),
            (self.t("输出", "Out"), 1),
            (self.t("写", "Write"), 3),
            (self.t("读", "Read"), 2),
        ];
        cp.card()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(self.t("来源对比", "Sources"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .children(legend.into_iter().map(|(label, i)| {
                                row()
                                    .gap(px(4.))
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(part[i])))
                                    .child(text(label, 10.5, p.muted))
                            })),
                    ),
            )
            .child(if ov.sources.is_empty() {
                col()
                    .h(px(160.))
                    .justify_center()
                    .items_center()
                    .child(text(
                        self.t("暂无来源分布", "No source breakdown"),
                        12.,
                        p.muted,
                    ))
            } else {
                col().gap(px(12.)).children(ov.sources.iter().map(|s| {
                    let tot = s.total_tokens.max(1) as f64;
                    let shares =
                        legend.map(|(label, i)| (label, s.tokens[i] as f64 / tot * 100.0, part[i]));
                    // 圆角只加在首尾分段上，父级不会按圆角裁剪。
                    let bars: Vec<_> = shares.iter().filter(|(_, pct, _)| *pct > 0.).collect();
                    let last = bars.len().saturating_sub(1);
                    col()
                        .gap(px(5.))
                        .child(
                            row()
                                .gap(px(6.))
                                .items_center()
                                .child(self.source_chip(s.source, p))
                                .child(
                                    text(s.source.label(lang), 12., p.text)
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(
                                    text(compact_count(s.total_tokens), 12., p.text)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    text(
                                        cost_label(s.cost_e14, s.total_tokens, ov.unpriced_tokens),
                                        11.,
                                        p.muted,
                                    )
                                    .w(px(58.))
                                    .flex_none()
                                    .text_right(),
                                ),
                        )
                        .child(row().w_full().h(px(6.)).gap(px(1.5)).children(
                            bars.iter().enumerate().map(|(i, (_, pct, color))| {
                                div()
                                    .h_full()
                                    .min_w(px(3.))
                                    .w(gpui::relative((pct / 100.0) as f32))
                                    .bg(rgb(*color))
                                    .when(i == 0, |d| d.rounded_l(px(3.)))
                                    .when(i == last, |d| d.rounded_r(px(3.)))
                            }),
                        ))
                        .child(text(
                            shares
                                .iter()
                                .map(|(label, pct, _)| format!("{label} {}", share_label(*pct)))
                                .collect::<Vec<_>>()
                                .join(" · "),
                            10.5,
                            p.muted,
                        ))
                }))
            })
    }

    fn usage_hourly_card(&self, ov: &OverviewSnapshot, cp: ChartPalette, p: Theme) -> Div {
        let peak_badge = ov.peak_hour.map(|h| {
            format!(
                "{} {h:02}:00 · {} {}",
                self.t("峰值", "Peak"),
                ov.hourly[h].messages,
                self.t("条", "msgs")
            )
        });
        cp.card()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(
                        text(self.t("活跃时段分布", "Hourly activity"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when_some(peak_badge, |r, badge| {
                        r.child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(color_alpha(cp.blue, if cp.light { 0x14 } else { 0x22 }))
                                .child(text(badge, 10.5, cp.blue).font_weight(FontWeight::MEDIUM)),
                        )
                    }),
            )
            .child(hourly_bars(
                &ov.hourly,
                ov.peak_hour,
                cp,
                p,
                self.prefs.lang,
            ))
    }

    fn usage_heatmap_card(
        &self,
        ov: &OverviewSnapshot,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let title = if ov.granularity == Granularity::Hour {
            self.t("24 小时会话热力图", "24h session heatmap")
        } else {
            self.t("会话热力图", "Session heatmap")
        };
        cp.card()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(text(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        row()
                            .gap(px(3.))
                            .items_center()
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
                &ov.heatmap,
                ov.granularity,
                ov.selected_bucket,
                cp,
                p,
                lang,
                cx,
            ))
            .child(
                row()
                    .pt(px(2.))
                    .justify_between()
                    .child(text(
                        self.t(
                            "点击方块，在下方查看对应会话",
                            "Click a cell to list its sessions below",
                        ),
                        10.5,
                        p.muted,
                    ))
                    .when(!ov.selected_bucket_title.is_empty(), |r| {
                        r.child(
                            text(
                                format!(
                                    "{} {}",
                                    self.t("已选", "Selected"),
                                    ov.selected_bucket_title
                                ),
                                10.5,
                                cp.blue,
                            )
                            .font_weight(FontWeight::MEDIUM),
                        )
                    }),
            )
    }

    fn usage_drilldown_card(
        &self,
        ov: &OverviewSnapshot,
        width: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let limit = self.sessions.usage.drilldown_limit.max(40);
        let heading = if ov.selected_bucket_title.is_empty() {
            self.t(
                "选择日期或小时查看会话",
                "Select a date/hour to inspect sessions",
            )
            .to_owned()
        } else {
            format!(
                "{} {}",
                ov.selected_bucket_title,
                self.t("会话", "Sessions")
            )
        };
        let shown = ov.drilldown_sessions.len().min(limit);
        // 窄窗口优先保留标题：收窄项目列，隐藏消息数。
        let roomy = width >= 760.;
        let proj_w = px(if roomy { 160. } else { 96. });
        cp.card()
            .p(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(text(heading, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(color_alpha(cp.blue, if cp.light { 0x14 } else { 0x22 }))
                                    .child(
                                        text(ov.drilldown_sessions.len().to_string(), 11., cp.blue)
                                            .font_weight(FontWeight::MEDIUM),
                                    ),
                            ),
                    )
                    .child(text(
                        self.t("点击跳转会话详情", "Click to open session"),
                        11.,
                        p.muted,
                    )),
            )
            .child(if ov.drilldown_sessions.is_empty() {
                col().py(px(20.)).items_center().child(text(
                    self.t("该时间段暂无会话", "No sessions in this bucket"),
                    12.,
                    p.muted,
                ))
            } else {
                col()
                    .child(
                        row()
                            .pb(px(6.))
                            .px(px(4.))
                            .gap(px(8.))
                            .border_b_1()
                            .border_color(cp.divider)
                            .child(
                                text(self.t("会话", "Session"), 11., p.muted)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                text(self.t("项目", "Project"), 11., p.muted)
                                    .w(proj_w)
                                    .flex_none(),
                            )
                            .when(roomy, |r| {
                                r.child(
                                    text(self.t("消息", "Msgs"), 11., p.muted)
                                        .w(px(60.))
                                        .flex_none()
                                        .text_right(),
                                )
                            })
                            .child(
                                text("Token", 11., p.muted)
                                    .w(px(72.))
                                    .flex_none()
                                    .text_right(),
                            )
                            .child(
                                text(self.t("估算费用", "Est. cost"), 11., p.muted)
                                    .w(px(76.))
                                    .flex_none()
                                    .text_right(),
                            )
                            .child(div().w(px(20.)).flex_none()),
                    )
                    .children(
                        ov.drilldown_sessions
                            .iter()
                            .take(shown)
                            .enumerate()
                            .map(|(i, s)| {
                                let eid = s.entry_id;
                                row()
                                    .id(("drill-sess", i))
                                    .h(px(38.))
                                    .gap(px(8.))
                                    .items_center()
                                    .px(px(4.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .border_b_1()
                                    .border_color(cp.divider)
                                    .hover(move |st| st.bg(rgb(cp.hover)))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.open_usage_session(eid, cx);
                                    }))
                                    .child(
                                        row()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(8.))
                                            .child(self.source_chip(s.source, p))
                                            .child(
                                                text(&s.title, 12., p.text)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .truncate(),
                                            ),
                                    )
                                    .child(
                                        row().w(proj_w).flex_none().child(
                                            div()
                                                .min_w_0()
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(rgb(cp.slot))
                                                .child(
                                                    text(
                                                        project_name(
                                                            &s.project_key,
                                                            self.prefs.lang,
                                                        ),
                                                        11.,
                                                        p.sub,
                                                    )
                                                    .truncate(),
                                                ),
                                        ),
                                    )
                                    .when(roomy, |r| {
                                        r.child(
                                            text(comma_count(s.messages as u128), 11.5, p.sub)
                                                .w(px(60.))
                                                .flex_none()
                                                .text_right(),
                                        )
                                    })
                                    .child(
                                        text(compact_count(s.tokens), 12., p.text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .w(px(72.))
                                            .flex_none()
                                            .text_right(),
                                    )
                                    .child(
                                        text(
                                            s.cost_e14
                                                .map(Pricing::format_usd_e14)
                                                .unwrap_or_else(|| "—".into()),
                                            11.5,
                                            p.sub,
                                        )
                                        .w(px(76.))
                                        .flex_none()
                                        .text_right(),
                                    )
                                    .child(
                                        div()
                                            .w(px(20.))
                                            .flex_none()
                                            .flex()
                                            .justify_end()
                                            .child(icon(CHEVRON, 12., p.muted)),
                                    )
                            }),
                    )
                    .when(shown < ov.drilldown_sessions.len(), |c| {
                        c.child(
                            row().pt(px(8.)).justify_center().child(
                                p.button("drill-more", "")
                                    .bg(rgb(cp.slot))
                                    .child(text(
                                        format!(
                                            "{} ({shown}/{})",
                                            self.t("加载更多", "Load more"),
                                            ov.drilldown_sessions.len()
                                        ),
                                        11.5,
                                        p.sub,
                                    ))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.sessions.usage.drilldown_limit += 40;
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
            })
    }
}
