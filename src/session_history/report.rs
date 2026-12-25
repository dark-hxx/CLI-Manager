use super::{Workspace, reader, usage};
use crate::{pricing::History, style::*};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, relative, rgb, uniform_list};

fn count(value: u128) -> String {
    let digits = value.to_string();
    let mut output = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            output.push(',');
        }
        output.push(c);
    }
    output
}

fn partial(index: &reader::Index, report: &usage::Report) -> bool {
    report.partial
        || report.skipped > 0
        || index
            .stats
            .iter()
            .take(2)
            .any(|s| s.limited || s.unavailable || s.skipped > 0)
}

impl reader::Sources {
    #[cfg(test)]
    pub(crate) fn price_history(&self, current: impl Fn() -> bool) -> History {
        self.price_history_cached(false, current)
    }

    pub(crate) fn price_history_cached(
        &self,
        writable: bool,
        current: impl Fn() -> bool,
    ) -> History {
        let (files, limited) = reader::price_files(self, &current);
        let report = usage::scan_files(
            files.iter().map(|(tool, file)| (*tool, file, None)),
            writable,
            &current,
        );
        if !current() {
            return History {
                partial: true,
                rows: Default::default(),
            };
        }
        History {
            partial: limited || report.partial || report.skipped > 0,
            rows: report.rows,
        }
    }
}

impl Workspace {
    fn price_report(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        if let Some(report) = self.sessions.report.as_ref() {
            let history = History {
                rows: report.rows.clone(),
                partial: partial(&self.sessions.index, report),
            };
            self.usage_prices(history, model, cx);
        }
    }

    pub(crate) fn show_session_usage(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.sessions.reporting == enabled {
            return;
        }
        self.sessions.close_resume_choice();
        self.agents.clear_history();
        self.sessions.blur_controls();
        self.sessions.reporting = enabled;
        if enabled && self.sessions.request.is_none() && self.sessions.report.is_none() {
            self.calculate_usage(cx);
        } else if !enabled && self.sessions.progress.is_none() {
            self.sessions.request = None;
            if self.sessions.list.is_none() {
                self.refresh_history_results(cx);
                if let Some(id) = self.first_history_row() {
                    self.preview_session(id, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn calculate_usage(&mut self, cx: &mut Context<Self>) {
        if self.sessions.index.entries.is_empty() {
            return;
        }
        let entries = self
            .sessions
            .all()
            .filter(|item| item.adapter.is_none() && self.in_history_scope(item))
            .cloned()
            .collect::<Vec<_>>();
        let pending = self.sessions.begin();
        let current = pending.clone();
        let writable = self.workspace_writable();
        let task = cx.background_spawn(async move {
            usage::scan_history(&entries, writable, || current.strong_count() != 0)
        });
        cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.sessions.finish(&pending) && ui.sessions.reporting {
                    ui.sessions.report = Some(report);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn usage_row(&self, model: &str, values: [u64; 4], p: Theme, cx: &Context<Self>) -> Div {
        let label = if model.is_empty() {
            self.t("未记录模型", "Unknown model")
        } else {
            model
        };
        let cost = self.prefs.pricing.model_cost(model, values);
        let price = cost
            .map(|v| format!("${v}"))
            .unwrap_or_else(|| self.t("未定价", "Unpriced").into());
        let id = model.to_owned();
        row()
            .h(px(42.))
            .w_full()
            .border_b_1()
            .border_color(rgb(p.line))
            .px(px(12.))
            .gap(px(8.))
            .child(
                text(label, 13., p.text)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id(format!("model-{label}"))
                    .tooltip(p.tip(format!("{} · {label}", self.t("模型", "Model")))),
            )
            .children(values.into_iter().enumerate().map(|(i, v)| {
                let tokens = count(v.into());
                text(&tokens, 12., p.sub)
                    .w(relative(0.125))
                    .max_w(px(92.))
                    .text_right()
                    .truncate()
                    .id(format!("tokens-{i}-{label}"))
                    .tooltip(p.tip(tokens))
            }))
            .child(
                text(&price, 12., p.accent)
                    .w(relative(0.165))
                    .max_w(px(119.))
                    .text_right()
                    .truncate()
                    .id(format!("usd-{label}"))
                    .tooltip(p.tip(price)),
            )
            .child(div().w(px(28.)).flex_none().when(!id.is_empty(), |el| {
                el.child(
                    p.icon_button(format!("rate-{id}"), PEN)
                        .tooltip(p.tip(self.t("维护模型价格", "Edit model price")))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.price_report(Some(id.clone()), cx)),
                        ),
                )
            }))
    }

    pub(super) fn usage_report(&self, p: Theme, cx: &Context<Self>) -> Div {
        let pane = col().flex_1().min_h_0().gap(px(10.));
        let Some(report) = self.sessions.report.as_ref() else {
            return pane.child(text(
                self.t("正在汇总本地用量…", "Computing local usage…"),
                13.,
                p.sub,
            ));
        };
        let (cost, missing) = self.prefs.pricing.usage_cost(&report.rows);
        let total = report.totals().into_iter().map(u128::from).sum();
        let cards = [
            (
                self.t("有用量的会话", "Sessions with usage"),
                format!(
                    "{} / {}",
                    report.counted,
                    self.sessions
                        .all()
                        .filter(|entry| entry.adapter.is_none() && self.in_history_scope(entry))
                        .count()
                ),
                p.blue,
            ),
            (self.t("总 Token", "Total tokens"), count(total), p.text),
            (
                self.t("已定价部分估算", "Priced subtotal"),
                cost.map(|v| format!("${v}")).unwrap_or_else(|| "—".into()),
                p.green,
            ),
        ];
        let summary = row()
            .gap(px(10.))
            .flex_none()
            .children(cards.into_iter().map(|(label, value, color)| {
                col()
                    .flex_1()
                    .min_w_0()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .gap(px(5.))
                    .child(text(label, 12., p.sub))
                    .child(
                        text(value, 19., color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
            }));
        let headers = [
            self.t("输入", "Input"),
            self.t("输出", "Output"),
            self.t("缓存读取", "Read"),
            self.t("缓存写入", "Write"),
        ];
        let heading = row()
            .h(px(35.))
            .px(px(12.))
            .gap(px(8.))
            .flex_none()
            .bg(rgb(p.rail))
            .child(
                text(self.t("模型", "Model"), 12., p.muted)
                    .truncate()
                    .flex_1()
                    .min_w_0(),
            )
            .children(headers.map(|v| {
                text(v, 12., p.sub)
                    .w(relative(0.125))
                    .max_w(px(92.))
                    .text_right()
            }))
            .child(
                text(self.t("估算 USD", "Est. USD"), 12., p.sub)
                    .w(relative(0.165))
                    .max_w(px(119.))
                    .text_right(),
            )
            .child(div().w(px(28.)).flex_none());
        let entries: Vec<_> = report
            .rows
            .iter()
            .map(|(id, values)| (id.clone(), *values))
            .collect();
        let mut table = col()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .child(heading);
        if entries.is_empty() {
            table = table.child(
                text(
                    self.t(
                        "所选记录中没有可识别的用量。",
                        "No recognized token usage in these records.",
                    ),
                    13.,
                    p.sub,
                )
                .p(px(14.)),
            );
        } else {
            table = table.child(
                uniform_list(
                    "usage-table",
                    entries.len(),
                    cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| entries.get(i))
                            .map(|(name, values)| ui.usage_row(name, *values, p, cx))
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0(),
            );
        }
        let partial = partial(&self.sessions.index, report);
        let editable = report
            .rows
            .keys()
            .any(|id| !id.is_empty() && self.prefs.pricing.model_cost(id, [0; 4]).is_none());
        let footer = format!(
            "{} {}  ·  {} {}  ·  {} {}",
            self.t("无用量", "No usage"),
            report.no_usage,
            self.t("跳过", "Skipped"),
            report.skipped,
            self.t("缺价模型", "Unpriced"),
            missing
        );
        pane.child(summary)
            .child(table)
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(text(footer, 12., p.sub))
                    .when(partial, |el| {
                        el.child(text(self.t("部分统计", "Partial results"), 12., p.accent))
                    })
                    .when(editable, |el| {
                        el.child(div().flex_1()).child(
                            p.button(
                                "usage-unpriced",
                                self.t("补全缺价", "Review missing prices"),
                            )
                            .on_click(cx.listener(|ui, _, _, cx| ui.price_report(None, cx))),
                        )
                    }),
            )
            .child(
                text(
                    self.t(
                        "按本地单价估算，输入不含缓存。未定价模型不计费，非账号账单。",
                        "Local estimate only. Input excludes cache. Unpriced models excluded.",
                    ),
                    12.,
                    p.muted,
                )
                .flex_none(),
            )
    }
}
