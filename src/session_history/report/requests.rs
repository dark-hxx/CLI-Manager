//! 费用与用量统计 V2 — 「请求日志」分页明细视图（对齐 master RequestLogsView 完整能力）。
use super::{
    UsageField, UsagePicker,
    aggregate::{
        RequestLogFilter, build_request_logs, comma_count, compact_count, cost_label,
        format_datetime_ms, format_pct, project_name, split_model, table_count,
    },
    charts::ChartPalette,
    extract::AnalyticsDataset,
};
use crate::{find::Line, model::Language, pricing::Pricing, style::*, workspace::Workspace};
use gpui::{ClipboardItem, Context, Div, FontWeight, MouseDownEvent, div, prelude::*, px, rgb};

impl Workspace {
    pub(super) fn usage_requests_body(
        &self,
        dataset: &AnalyticsDataset,
        width: f32,
        cp: ChartPalette,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.prefs.lang;
        let u = &self.sessions.usage;
        let (start_ms, end_ms) = self.resolved_req_bounds();
        let page = build_request_logs(
            dataset,
            &RequestLogFilter {
                source: u.req_applied.source,
                project_query: u.req_applied.project.query.clone(),
                project_path: u.req_applied.project_path.clone(),
                model_query: u.req_applied.model.query.clone(),
                session_query: u.req_applied.session.query.clone(),
                start_ms,
                end_ms,
                page: u.req_page,
            },
            &self.prefs.pricing,
        );

        let src_label = u
            .req_draft
            .source
            .map(|s| s.label(lang))
            .unwrap_or_else(|| self.t("全部来源", "All sources"));

        let preset_active = |days: i64| {
            let today = jiff::Zoned::now().date();
            let start = today
                .checked_sub(jiff::Span::new().days((days - 1).max(0)))
                .unwrap_or(today);
            u.req_draft.start.query.trim() == start.to_string()
                && u.req_draft.end.query.trim() == today.to_string()
        };

        // 收起后仍在生效的高级条件，用圆点提示。
        let hidden_filters = !u.req_advanced
            && !(u.req_applied.model.query.trim().is_empty()
                && u.req_applied.session.query.trim().is_empty());

        let filter_bar = col()
            .gap(px(10.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        row()
                            .id("req-filter-src")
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
                                        Some((UsagePicker::ReqSource, e.position));
                                    cx.notify();
                                }),
                            )
                            .child(text(src_label, 12., p.text).font_weight(FontWeight::MEDIUM))
                            .child(icon(DOWN, 11., p.muted)),
                    )
                    .child(self.usage_input_box(
                        "req-filter-proj",
                        UsageField::ReqProject,
                        self.t("项目关键字", "Project keyword"),
                        176.,
                        cp,
                        p,
                        cx,
                    ))
                    .child(self.usage_input_box(
                        "req-filter-start",
                        UsageField::ReqStart,
                        "YYYY-MM-DD",
                        108.,
                        cp,
                        p,
                        cx,
                    ))
                    .child(text(self.t("至", "to"), 11.5, p.muted))
                    .child(self.usage_input_box(
                        "req-filter-end",
                        UsageField::ReqEnd,
                        "YYYY-MM-DD",
                        108.,
                        cp,
                        p,
                        cx,
                    ))
                    .child(
                        row()
                            .p(px(2.))
                            .gap(px(2.))
                            .rounded(px(8.))
                            .bg(rgb(cp.slot))
                            .children(
                                [
                                    (1i64, self.t("今天", "Today")),
                                    (7, self.t("近7天", "7D")),
                                    (30, self.t("近30天", "30D")),
                                ]
                                .into_iter()
                                .map(|(days, label)| {
                                    let on = preset_active(days);
                                    row()
                                        .id(("req-preset", days as usize))
                                        .h(px(26.))
                                        .px(px(8.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .when(on, |d| d.bg(rgb(cp.pill)).shadow_sm())
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.set_req_preset_days(days, cx);
                                        }))
                                        .child(text(label, 11.5, if on { p.text } else { p.sub }))
                                }),
                            ),
                    )
                    // 三个按钮整组换行，换行后仍靠右。
                    .child(
                        row()
                            .flex_none()
                            .ml_auto()
                            .gap(px(8.))
                            .child(
                                p.button("req-adv-toggle", "")
                                    .h(px(30.))
                                    .px(px(9.))
                                    .rounded(px(8.))
                                    .bg(rgb(cp.slot))
                                    .child(icon(
                                        SLIDERS,
                                        12.,
                                        if hidden_filters { cp.blue } else { p.sub },
                                    ))
                                    .child(if u.req_advanced {
                                        self.t("收起筛选", "Less")
                                    } else {
                                        self.t("高级筛选", "More")
                                    })
                                    .when(hidden_filters, |d| {
                                        d.child(div().size(px(6.)).rounded_full().bg(rgb(cp.blue)))
                                    })
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.sessions.usage.req_advanced =
                                            !ui.sessions.usage.req_advanced;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                p.primary("req-apply")
                                    .h(px(30.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.t("查询", "Apply"))
                                    .on_click(cx.listener(|ui, _, _, cx| ui.apply_req_filters(cx))),
                            )
                            .child(
                                p.button("req-reset", self.t("重置", "Reset"))
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(8.))
                                    .bg(rgb(cp.card))
                                    .border_1()
                                    .border_color(cp.border)
                                    .on_click(cx.listener(|ui, _, _, cx| ui.reset_req_filters(cx))),
                            ),
                    ),
            )
            .when(u.req_advanced, |c| {
                c.child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(self.usage_input_box(
                            "req-filter-model",
                            UsageField::ReqModel,
                            self.t("模型关键字", "Model keyword"),
                            220.,
                            cp,
                            p,
                            cx,
                        ))
                        .child(self.usage_input_box(
                            "req-filter-session",
                            UsageField::ReqSession,
                            self.t("会话 ID / 标题关键字", "Session ID / title"),
                            280.,
                            cp,
                            p,
                            cx,
                        )),
                )
            })
            .when_some(u.req_error, |c, err| {
                c.child(text(err, 11.5, cp.rose).font_weight(FontWeight::MEDIUM))
            });

        // 单日只显示时刻；跨日时补上月日，完整时间放在提示里。
        let day_of = |ms: i64| {
            format_datetime_ms(ms)
                .split_once(' ')
                .map(|(day, _)| day.to_owned())
        };
        let one_day = day_of(start_ms) == day_of(end_ms);

        // 列宽：时间、应用、操作固定，其余按比例伸展；窄时先收应用名，再收项目列。
        let named_source = width >= 820.;
        let show_project = width >= 900.;
        let show_timing = width >= 680.;
        let w_time = px(if one_day { 66. } else { 104. });
        let w_source = px(if named_source { 104. } else { 16. });
        let w_actions = px(48.);
        let gap = px(if named_source { 12. } else { 8. });
        let flex = |cell: Div, grow: f32| cell.flex_basis(px(0.)).flex_grow(grow).min_w_0();
        let head = |label: &'static str| text(label, 11.5, p.muted).truncate();
        let help = |id: &'static str, label: &'static str, tip: &'static str| {
            row().gap(px(4.)).child(head(label).flex_none()).child(
                row()
                    .id(id)
                    .size(px(13.))
                    .flex_none()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(p.muted))
                    .tooltip(p.tip(tip))
                    .child(text("?", 9., p.muted)),
            )
        };

        let mut table = cp.card().px(px(16.)).child(
            row()
                .h(px(36.))
                .px(px(6.))
                .gap(gap)
                .border_b_1()
                .border_color(cp.divider)
                .child(head(self.t("时间", "Time")).w(w_time).flex_none())
                .child(
                    head(if named_source {
                        self.t("应用", "App")
                    } else {
                        ""
                    })
                    .w(w_source)
                    .flex_none(),
                )
                .child(flex(head(self.t("模型", "Model")), 2.2))
                .when(show_project, |r| {
                    r.child(flex(head(self.t("项目", "Project")), 1.8))
                })
                .child(flex(head(self.t("新增输入", "Input")), 1.))
                .child(flex(head(self.t("输出", "Output")), 1.))
                .child(flex(head(self.t("缓存命中", "Cache hit")), 1.))
                .child(flex(head(self.t("成本", "Cost")), 1.))
                .when(show_timing, |r| {
                    r.child(flex(
                        help(
                            "req-speed-help",
                            self.t("速度", "Speed"),
                            self.t(
                                "模型每秒输出的 Token 数，按会话日志的时间戳估算。\n仅计输出不少于 200 Token 的请求。\n推得出首字时已扣除等待，否则结果偏低。",
                                "Output tokens per second, estimated from session log timestamps.\nOnly replies of 200+ tokens count.\nWithout a first-token time the wait is included, so it reads low.",
                            ),
                        ),
                        1.,
                    ))
                    .child(flex(
                        help(
                            "req-first-help",
                            self.t("首字", "First token"),
                            self.t(
                                "从发出请求到开始输出的等待时间，按会话日志的时间戳估算。\nClaude Code：回复以思考开头时才有。\nCodex：需较新版本，且不是直接调用工具。\n其他来源没有记录。",
                                "Wait from request to first output, estimated from session logs.\nClaude Code: only when the reply starts with thinking.\nCodex: recent versions, unless the reply starts with a tool call.\nOther sources don't record it.",
                            ),
                        ),
                        0.8,
                    ))
                })
                .child(div().w(w_actions).flex_none()),
        );

        if page.rows.is_empty() {
            table = table.child(row().h(px(120.)).justify_center().child(text(
                self.t(
                    "当前筛选范围内暂无请求级用量记录",
                    "No usage records match these filters",
                ),
                12.5,
                p.muted,
            )));
        }
        for (i, item) in page.rows.iter().enumerate() {
            let ev = &item.event;
            let eid = ev.entry_id;
            let model_filter = ev.model.clone();
            let proj_filter = ev.project_key.clone();
            let proj_path = ev.project_path.clone();
            let sid_copy = ev.native_id.clone();
            let stamp = format_datetime_ms(ev.timestamp_ms);
            let time = match stamp.split_once(' ') {
                Some((_, clock)) if one_day => clock.to_owned(),
                Some((day, clock)) => {
                    let month_day = day.split_once('-').map_or(day, |(_, rest)| rest);
                    format!("{month_day} {clock}")
                }
                None => stamp.clone(),
            };
            let time_tip = if ev.usage_complete {
                stamp
            } else {
                format!(
                    "{stamp}\n{}",
                    self.t("该记录的用量不完整", "Usage for this record is partial")
                )
            };
            let (model, _) = split_model(&ev.model);
            let model = if model.is_empty() {
                self.t("未记录模型", "Unknown")
            } else {
                model
            };
            let speed = ev.timing.and_then(|t| t.speed(ev.tokens[1]));
            let first_token = ev.timing.and_then(|t| t.first_token_ms);
            let secs = |ms: i64| format!("{:.1}s", ms as f64 / 1000.);
            let timing_tip = ev.timing.map(|t| {
                let mut tip = format!("{} {}", self.t("耗时约", "Took about"), secs(t.latency_ms));
                if let Some(first) = t.first_token_ms {
                    tip += &format!(
                        " · {} {}",
                        self.t("首字约", "first token about"),
                        secs(first)
                    );
                }
                tip
            });

            table = table.child(
                row()
                    .id(("req-row", i))
                    .group("req-row")
                    .h(px(36.))
                    .px(px(6.))
                    .gap(gap)
                    .border_b_1()
                    .border_color(cp.divider)
                    .hover(move |s| s.bg(rgb(cp.hover)))
                    .child(
                        row()
                            .id(("req-time", i))
                            .w(w_time)
                            .flex_none()
                            .tooltip(p.tip(time_tip))
                            .child(
                                text(
                                    time,
                                    12.,
                                    // 绝大多数记录都完整，只标出例外。
                                    if ev.usage_complete { p.text } else { cp.amber },
                                )
                                .whitespace_nowrap(),
                            ),
                    )
                    .child(
                        row()
                            .id(("req-src", i))
                            .w(w_source)
                            .flex_none()
                            .gap(px(6.))
                            .child(self.source_chip(ev.source, p))
                            .map(|r| {
                                let label = ev.source.label(lang);
                                if named_source {
                                    r.child(text(label, 12., p.text).min_w_0().truncate())
                                } else {
                                    r.tooltip(p.tip(label))
                                }
                            }),
                    )
                    .child(
                        flex(
                            text(model, 11.5, p.text)
                                .font_family(crate::platform::CODE_FONT)
                                .truncate(),
                            2.2,
                        )
                        .id(("req-mod-q", i))
                        .when(!model_filter.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.text_color(rgb(cp.blue)))
                                .tooltip(p.tip(format!(
                                    "{}\n{}",
                                    ev.model,
                                    self.t("点击按此模型筛选", "Click to filter by this model")
                                )))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    let u = &mut ui.sessions.usage;
                                    u.req_draft.model = Line::from_text(model_filter.clone());
                                    u.req_applied.model = Line::from_text(model_filter.clone());
                                    u.req_page = 0;
                                    cx.notify();
                                }))
                        }),
                    )
                    .when(show_project, |r| {
                        r.child(
                            flex(
                                text(project_name(&ev.project_key, lang), 12., p.text).truncate(),
                                1.8,
                            )
                            .id(("req-proj-q", i))
                            .cursor_pointer()
                            .hover(move |s| s.text_color(rgb(cp.blue)))
                            .tooltip(p.tip(format!(
                                "{}\n{}",
                                ev.session_title,
                                self.t("点击按此项目筛选", "Click to filter by this project")
                            )))
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.sessions.usage.req_draft.project =
                                        Line::from_text(proj_filter.clone());
                                    ui.sessions.usage.req_draft.project_path = proj_path.clone();
                                    ui.apply_req_filters(cx);
                                },
                            )),
                        )
                    })
                    .child(flex(
                        text(table_count(ev.tokens[0]), 12., p.text).truncate(),
                        1.,
                    ))
                    .child(flex(
                        text(table_count(ev.tokens[1]), 12., p.text).truncate(),
                        1.,
                    ))
                    .child(
                        flex(text(table_count(ev.tokens[2]), 12., p.text).truncate(), 1.)
                            .id(("req-cache", i))
                            .tooltip(p.tip(format!(
                                "{} {}",
                                self.t("缓存写入", "Cache write"),
                                comma_count(u128::from(ev.tokens[3]))
                            ))),
                    )
                    .child(match item.cost_e14 {
                        Some(c) => flex(
                            text(Pricing::format_usd_e14(c), 12., p.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                            1.,
                        )
                        .id(("req-cost", i)),
                        None => flex(text("—", 12., p.muted), 1.)
                            .id(("req-cost", i))
                            .tooltip(p.tip(self.t("该模型未定价", "This model has no price"))),
                    })
                    .when(show_timing, |r| {
                        let speed_cell = match speed {
                            Some(tps) => row()
                                .items_baseline()
                                .gap(px(2.))
                                .child(text(
                                    if tps >= 1. {
                                        format!("{tps:.0}")
                                    } else {
                                        format!("{tps:.1}")
                                    },
                                    12.,
                                    p.text,
                                ))
                                .child(text("tok/s", 10., p.muted)),
                            None => row().child(text("—", 12., p.muted)),
                        };
                        let first_cell = match first_token {
                            Some(ms) => text(secs(ms), 12., p.text),
                            None => text("—", 12., p.muted),
                        };
                        r.child(
                            flex(speed_cell, 1.)
                                .id(("req-speed", i))
                                .when_some(timing_tip.clone(), |d, tip| d.tooltip(p.tip(tip))),
                        )
                        .child(
                            flex(first_cell, 0.8)
                                .id(("req-first", i))
                                .when_some(timing_tip, |d, tip| d.tooltip(p.tip(tip))),
                        )
                    })
                    .child(
                        row()
                            .w(w_actions)
                            .flex_none()
                            .justify_end()
                            .invisible()
                            .group_hover("req-row", |s| s.visible())
                            .when(!sid_copy.is_empty(), |r| {
                                r.child(
                                    cp.ghost(("req-copy", i), COPY, 24., p)
                                        .tooltip(
                                            p.tip(self.t("复制完整 Session ID", "Copy Session ID")),
                                        )
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                sid_copy.clone(),
                                            ));
                                            ui.show(ui.t("已复制会话 ID", "Session ID copied"), cx);
                                        })),
                                )
                            })
                            .child(
                                cp.ghost(("req-open", i), CHEVRON, 24., p)
                                    .tooltip(p.tip(self.t("查看会话", "Open session")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.open_usage_session(eid, cx);
                                    })),
                            ),
                    ),
            );
        }

        // 底栏：左侧汇总，右侧翻页。
        let total = comma_count(page.total_records as u128);
        let mut summary = vec![
            if lang == Language::Chinese {
                format!("共 {total} 条")
            } else {
                format!("{total} records")
            },
            format!("{} Token", compact_count(page.total_tokens)),
            format!(
                "{} {}",
                self.t("缓存命中", "Cache hit"),
                format_pct(page.cache_hit_pct)
            ),
        ];
        if page.unpriced_tokens > 0 {
            summary.push(format!(
                "{} {}",
                self.t("未定价", "Unpriced"),
                compact_count(page.unpriced_tokens)
            ));
        }
        let turn = |id: &'static str, label: &'static str, target: Option<usize>| {
            row()
                .id(id)
                .h(px(24.))
                .px(px(8.))
                .rounded(px(6.))
                .child(text(label, 11.5, p.sub))
                .map(|b| match target {
                    Some(to) => b
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(cp.slot)))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.usage.req_page = to;
                            cx.notify();
                        })),
                    None => b.opacity(0.4),
                })
        };
        table = table.child(
            row()
                .min_h(px(42.))
                .px(px(6.))
                .gap(px(12.))
                .child(
                    row()
                        .id("req-summary")
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .tooltip(p.tip(self.t(
                            "费用按本地价格表估算。记录来自本机会话历史，不含远程或未记录用量的请求。",
                            "Cost is estimated from local prices. Records come from local session history only.",
                        )))
                        .child(
                            text(
                                cost_label(
                                    page.total_cost_e14,
                                    page.total_tokens,
                                    page.unpriced_tokens,
                                ),
                                12.,
                                p.text,
                            )
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            text(summary.join(" · "), 11.5, p.muted)
                                .min_w_0()
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .flex_none()
                        .gap(px(4.))
                        .child(turn(
                            "req-prev",
                            self.t("上一页", "Prev"),
                            page.page.checked_sub(1),
                        ))
                        .child(text(
                            format!("{} / {}", page.page + 1, page.total_pages),
                            11.5,
                            p.muted,
                        ))
                        .child(turn(
                            "req-next",
                            self.t("下一页", "Next"),
                            Some(page.page + 1).filter(|n| *n < page.total_pages),
                        )),
                ),
        );

        col()
            .w_full()
            .p(px(20.))
            .gap(px(12.))
            .child(filter_bar)
            .child(table)
    }
}
