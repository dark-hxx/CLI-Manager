use super::Document;
use crate::{style::*, workspace::Workspace};
use gpui::{Div, FontWeight, div, prelude::*, px, relative, rgb};

fn panel(label: &'static str, p: Theme) -> Div {
    col()
        .flex_none()
        .min_w_0()
        .p(px(14.))
        .gap(px(10.))
        .rounded_lg()
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.panel))
        .child(text(label, 13., p.text).font_weight(FontWeight::SEMIBOLD))
}

fn metric(label: &'static str, value: impl Into<String>, p: Theme) -> Div {
    row()
        .min_w_0()
        .gap(px(12.))
        .child(text(label, 12., p.muted).w(px(112.)).flex_none())
        .child(text(value, 13., p.text).flex_1().min_w_0())
}

impl Workspace {
    pub(super) fn transcript_metrics(&self, doc: &Document, p: Theme) -> Div {
        let mut body = col().min_h_0().min_w_0().flex_1().gap(px(12.)).p(px(12.));
        let report = self.sessions.transcript.report.as_ref();
        let details = panel(self.t("会话信息", "Session"), p)
            .child(metric(
                self.t("来源", "Source"),
                doc.item.adapter.map_or_else(
                    || self.prefs.tool_label(doc.item.tool).to_owned(),
                    |k| k.label().to_owned(),
                ),
                p,
            ))
            .child(metric(
                self.t("项目路径", "Project path"),
                doc.item
                    .cwd
                    .as_deref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "—".into()),
                p,
            ))
            .when_some(doc.item.branch.as_deref(), |d, branch| {
                d.child(metric(self.t("分支", "Branch"), branch, p))
            })
            .child(metric(
                self.t("工作轮次", "Turns"),
                doc.turns.to_string(),
                p,
            ))
            .child(metric(
                self.t("对话消息", "Messages"),
                doc.messages.to_string(),
                p,
            ))
            .child(metric(
                self.t("工具调用", "Tool calls"),
                doc.calls.to_string(),
                p,
            ))
            .child(metric(
                self.t("变更记录", "Changes"),
                doc.changes.to_string(),
                p,
            ))
            .child(metric(
                self.t("异常记录", "Errors"),
                doc.errors.to_string(),
                p,
            ));
        if let Some(report) = report.filter(|r| !r.rows.is_empty()) {
            let mut window = panel(self.t("上下文窗口", "Context window"), p);
            if !report.active_model.is_empty() {
                window = window.child(metric(self.t("模型", "Model"), &report.active_model, p));
            }
            if let Some((used, Some(limit))) = report.context {
                let ratio = used as f32 / limit as f32;
                window = window
                    .child(metric(
                        self.t("已用", "Used"),
                        format!("{used} / {limit}  ·  {:.1}%", ratio * 100.),
                        p,
                    ))
                    .child(
                        div()
                            .w_full()
                            .h(px(7.))
                            .bg(rgb(p.hover))
                            .rounded_full()
                            .child(
                                div()
                                    .w(relative(ratio))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(p.accent)),
                            ),
                    )
                    .child(metric(
                        self.t("剩余", "Remaining"),
                        (limit - used).to_string(),
                        p,
                    ));
            } else {
                if let Some((used, None)) = report.context {
                    window = window.child(metric(self.t("已用", "Used"), used.to_string(), p));
                }
                window = window.child(text(
                    self.t(
                        "历史中没有上下文窗口数据",
                        "No context window size was recorded",
                    ),
                    12.,
                    p.sub,
                ));
            }
            body = body.child(window);
            let values = report.totals();
            let total = values.iter().sum::<u64>();
            let mut composition = panel(self.t("Token 构成", "Token composition"), p)
                .child(metric(self.t("已统计", "Counted"), total.to_string(), p));
            let mut bar = row().h(px(8.)).w_full().rounded_full().overflow_hidden();
            for ((name, color), value) in [
                (self.t("输入", "Input"), p.blue),
                (self.t("输出", "Output"), p.green),
                (self.t("缓存读取", "Cache read"), p.accent),
                (self.t("缓存写入", "Cache write"), p.muted),
            ]
            .into_iter()
            .zip(values)
            {
                composition = composition.child(
                    row()
                        .gap(px(6.))
                        .child(dot(color))
                        .child(text(name, 12., p.sub).flex_1())
                        .child(text(value.to_string(), 12., p.text)),
                );
                bar = bar.child(
                    div()
                        .h_full()
                        .w(relative(value as f32 / total.max(1) as f32))
                        .bg(rgb(color)),
                );
            }
            let (price, missing) = self.prefs.pricing.usage_cost(&report.rows);
            composition = composition.child(bar).child(metric(
                self.t("本机估算", "Estimated cost"),
                price.map_or("—".into(), |s| format!("USD {s}")),
                p,
            ));
            if missing > 0 || report.partial {
                composition = composition.child(text(
                    self.t(
                        "部分计数或模型价格缺失，不是账单",
                        "Missing counts or prices. Not a bill.",
                    ),
                    12.,
                    p.accent,
                ));
            }
            body = body.child(composition);
            if let Some(&peak) = report.trend.iter().max() {
                let mut bars = row().items_end().h(px(80.)).gap(px(5.));
                for (i, n) in report.trend.iter().enumerate() {
                    bars = bars.child(
                        div()
                            .id(("history-trend", i))
                            .flex_1()
                            .rounded_sm()
                            .bg(rgb(p.accent))
                            .h(px((80. * (*n as f32) / peak.max(1) as f32).max(2.)))
                            .tooltip(p.tip(format!("{n} tokens"))),
                    );
                }
                body = body.child(
                    panel(self.t("最近请求 Token 趋势", "Recent request tokens"), p)
                        .child(bars)
                        .child(metric(
                            self.t("近期峰值", "Recent peak"),
                            peak.to_string(),
                            p,
                        )),
                );
            }
        } else {
            body = body.child(panel(self.t("上下文窗口", "Context window"), p).child(text(
                self.t(
                    "本记录没有可验证的用量。",
                    "No verified usage for this session.",
                ),
                12.,
                p.sub,
            )));
        }
        col().flex_1().min_h_0().min_w_0().child(
            body.child(details)
                .id(("history-metrics", doc.item.id))
                .overflow_y_scroll(),
        )
    }
}
