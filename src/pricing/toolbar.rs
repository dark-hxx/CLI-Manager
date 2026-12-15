use super::{icons::*, sync::Scope, *};
use crate::style::*;
use gpui::{Div, FontWeight, div, prelude::*, px, rgb, rgba};

fn chip(path: &str, value: usize, label: &'static str, color: u32, p: Theme) -> Div {
    row()
        .flex_none()
        .gap(px(7.))
        .pl(px(5.))
        .pr(px(10.))
        .h(px(29.))
        .rounded_full()
        .border_1()
        .border_color(rgba(color << 8 | 0x42))
        .bg(rgba(color << 8 | 0x0a))
        .child(
            row()
                .size(px(20.))
                .justify_center()
                .rounded_md()
                .bg(rgba(color << 8 | 0x1c))
                .child(icon(path, 12., color)),
        )
        .child(text(value.to_string(), 14., p.text).font_weight(FontWeight::MEDIUM))
        .child(text(label, 12., p.sub))
}

impl Workspace {
    fn price_more(&self, p: Theme, cx: &Context<Self>) -> Div {
        let open = self.prices.more;
        let mut host = col().relative().flex_none().child(
            p.icon_button("price-more", MORE)
                .size(px(32.))
                .when(open, |el| el.bg(rgb(p.active)))
                .when(!open, |el| {
                    el.tooltip(p.tip(self.t(
                        "更多：本地匹配、粘贴导入",
                        "More: local match, paste prices",
                    )))
                })
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |ui, _, _, cx| {
                        ui.prices.more = !open;
                        ui.prices.picking = None;
                        ui.prices.focus = None;
                        ui.preedit.clear();
                        cx.notify();
                    }),
                ),
        );
        if open {
            let menu = col().id("price-more-panel").occlude()
                .w(px(204.)).p(px(5.)).gap(px(3.))
                .rounded_lg().shadow_lg().border_1().border_color(rgb(p.line)).bg(rgb(p.panel))
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.prices.more = false;
                    cx.notify();
                }))
                .child(p.button("price-match", "").justify_start()
                    .child(icon(SPARKLES, 15., p.accent))
                    .child(self.t("本地匹配", "Match local prices"))
                    .tooltip(p.tip(self.t("按别名与版本查找本地价格，只生成候选。", "Suggest saved prices by alias or version.")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.match_prices(cx))))
                .child(p.button("price-import", "").justify_start()
                    .child(icon(PASTE, 15., p.sub))
                    .child(self.t("粘贴导入", "Paste prices")).child(div().flex_1())
                    .child(text("Ctrl+I", 11., p.muted))
                    .tooltip(p.tip(self.t("先复制五列：模型 ID、输入、输出、缓存读、缓存写（CSV / TSV）。", "Copy five columns: model ID, input, output, cache read, cache write (CSV / TSV).")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.price_preview(cx))));
            host = host.child(
                div().absolute().bottom_0().right_0().child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .position_mode(gpui::AnchoredPositionMode::Local)
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )
                    .with_priority(4),
                ),
            );
        }
        host
    }

    fn price_actions(&self, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let pending = self.prices.online.pending.as_deref();
        let scanning = self.prices.scanning.is_some();
        let busy = pending.is_some() || scanning;
        let pad = px(if compact { 6. } else { 9. });
        let scan = p
            .button("price-scan", "")
            .px(pad)
            .child(icon(if scanning { CROSS } else { SCAN }, 15., p.sub))
            .child(if scanning {
                self.t("停止识别", "Stop scan")
            } else {
                self.t(
                    "识别本地模型",
                    if compact {
                        "Discover"
                    } else {
                        "Discover local"
                    },
                )
            })
            .tooltip(p.tip(self.t(
                "识别供应商和已选本机历史目录的模型。",
                "Scan providers and selected local history folders.",
            )))
            .when(pending.is_some(), |el| el.opacity(0.48).cursor_default())
            .when(pending.is_none(), |el| {
                el.on_click(cx.listener(|ui, _, _, cx| {
                    if ui.prices.scanning.take().is_some() {
                        cx.notify();
                    } else {
                        ui.scan_price_models(cx);
                    }
                }))
            });
        let mut actions = row().flex_wrap().gap(pad).child(scan);
        for (id, scope, path, label, tip) in [
            (
                "price-missing",
                Scope::Missing,
                ALERT,
                self.t("同步缺失价格", "Sync missing"),
                self.t(
                    "同步所有缺价模型，不受当前筛选和搜索限制。",
                    "Sync all missing models, ignoring the filter and search.",
                ),
            ),
            (
                "price-sync",
                Scope::Visible,
                REFRESH,
                self.t(
                    "同步当前范围",
                    if compact {
                        "Sync visible"
                    } else {
                        "Sync current scope"
                    },
                ),
                self.t(
                    "仅匹配当前筛选和搜索结果，确认后才生效。",
                    "Match this filter and search. Review before saving.",
                ),
            ),
        ] {
            let active = pending == Some(&scope);
            let action = p
                .button(id, "")
                .px(pad)
                .child(icon(if active { CROSS } else { path }, 15., p.sub))
                .child(if active {
                    self.t("同步中 · 取消", "Syncing · Cancel")
                } else {
                    label
                })
                .tooltip(p.tip(if active {
                    self.t("取消同步  Esc", "Cancel sync  Esc")
                } else {
                    tip
                }))
                .when(busy && !active, |el| el.opacity(0.48).cursor_default())
                .when(!busy || active, |el| {
                    el.on_click(cx.listener(move |ui, _, _, cx| {
                        if active {
                            ui.prices.online.pending = None;
                            cx.notify();
                        } else {
                            ui.sync_prices(scope.clone(), cx);
                        }
                    }))
                });
            actions = actions.child(action);
        }
        actions
            .child(
                p.primary("price-new")
                    .h(px(32.))
                    .px(px(11.))
                    .text_size(px(13.))
                    .child(icon(ADD, 15., p.on_primary))
                    .child(self.t(
                        "手动添加",
                        if compact { "Add price" } else { "Add manually" },
                    ))
                    .tooltip(p.tip(self.t("手动添加  Ctrl+N", "Add manually  Ctrl+N")))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.preedit.clear();
                        ui.prices.open(String::new(), None);
                        cx.notify();
                    })),
            )
            .child(self.price_more(p, cx))
    }

    fn price_message(&self, missing: usize, p: Theme) -> (String, u32) {
        let state = &self.prices;
        if let Some(error) = &state.error {
            return (error.clone(), p.red);
        }
        if state.scanning.is_some() {
            return (
                self.t("正在识别本地模型…", "Discovering local models…")
                    .into(),
                p.sub,
            );
        }
        if let Some((msg, warning)) = state.online.summary(self.lang()) {
            return (msg, if warning { p.accent } else { p.sub });
        }
        if let Some(n) = state.discovery {
            let note = match state.history.as_ref() {
                None => self.t(
                    "仅供应商；可在「历史会话」选择目录",
                    "Providers only. Select folders in Session history.",
                ),
                Some(h) if h.partial => self.t("部分历史未读取", "Partial history"),
                Some(_) => self.t("供应商与本机历史", "Providers and local history"),
            };
            return (
                format!(
                    "{} {n}  ·  {} {missing}  ·  {note}",
                    self.t("已识别", "Discovered"),
                    self.t("缺价", "Missing")
                ),
                p.sub,
            );
        }
        if let Some(history) = &state.history {
            let (cost, unpriced) = self.prefs.pricing.usage_cost(&history.rows);
            let amount = cost.map(|s| format!("$ {s}")).unwrap_or_else(|| "—".into());
            let scope = if history.partial {
                self.t("部分用量", "Partial usage")
            } else {
                self.t("历史用量", "History")
            };
            return (
                format!(
                    "{scope} · {} {amount} · {} {unpriced}",
                    self.t("已计价", "Priced"),
                    self.t("未计价", "Unpriced")
                ),
                p.sub,
            );
        }
        (self.t("历史统计和已关联主会话的费用估算使用这里的价格。内置价仅供参考。",
            "Used for history and linked main sessions. Built-in prices are estimates, not invoices.").into(),p.sub)
    }

    pub(super) fn price_overview(
        &self,
        missing: usize,
        compact: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let title = row()
            .flex_none()
            .gap(px(11.))
            .child(
                row()
                    .size(px(32.))
                    .rounded(px(9.))
                    .justify_center()
                    .bg(rgb(p.primary))
                    .child(icon(COINS, 19., p.on_primary)),
            )
            .child(
                col()
                    .gap(px(1.))
                    .child(
                        text(self.t("模型价格", "Model prices"), 15., p.text)
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(text(
                        self.t(
                            "USD / 1M tokens · 用于历史统计与会话估算",
                            "USD / 1M tokens · History and session estimates",
                        ),
                        12.,
                        p.muted,
                    )),
            );
        let stats = row()
            .gap(px(10.))
            .flex_wrap()
            .child(chip(
                CIRCLE_CHECK,
                self.prefs.pricing.0.len(),
                self.t("已保存", "Saved"),
                p.green,
                p,
            ))
            .child(chip(
                ALERT,
                missing,
                self.t("缺失", "Missing"),
                if self.prefs.light { 0xa9630b } else { 0xe8ae50 },
                p,
            ))
            .child(chip(
                SPARKLES,
                self.prices.candidates.len(),
                self.t("候选", "Candidates"),
                p.accent,
                p,
            ));
        let (message, color) = self.price_message(missing, p);
        let n = self.prices.unmatched.len();
        let notice = row()
            .gap(px(8.))
            .child(
                text(&message, 13., color)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .id("pricing-note")
                    .tooltip(p.tip(message)),
            )
            .when(n > 0, |el| {
                el.child(
                    p.button("unmatched", "")
                        .h(px(26.))
                        .text_color(rgb(p.accent))
                        .child(format!("{} {n}", self.t("查看未匹配", "Unmatched")))
                        .child(icon(CHEVRON, 13., p.accent))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.prices.search = Line::default();
                            ui.prices.focus = None;
                            ui.prices.filter = Filter::Missing;
                            ui.prices.top();
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            });
        let gap = if compact { 8. } else { 13. };
        col()
            .flex_none()
            .rounded_lg()
            .p(px(if compact { 10. } else { 16. }))
            .gap(px(gap))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(gap))
                    .justify_between()
                    .child(title)
                    .child(self.price_actions(compact, p, cx)),
            )
            .child(stats)
            .child(notice)
    }

    pub(super) fn price_controls(
        &self,
        missing: usize,
        visible: usize,
        compact: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let pending = self.prices.candidates.len();
        let mut filters = row()
            .flex_none()
            .gap(px(2.))
            .rounded_lg()
            .p(px(3.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(if self.prefs.light {
                rgb(p.rail)
            } else {
                rgba(0x00000065)
            });
        for (filter, label) in [
            (Filter::All, self.t("全部", "All").to_owned()),
            (Filter::Saved, self.t("已保存", "Saved").to_owned()),
            (
                Filter::Missing,
                format!("{} ({missing})", self.t("缺失", "Missing")),
            ),
            (
                Filter::Candidates,
                format!("{} ({pending})", self.t("候选", "Candidates")),
            ),
        ] {
            let selected = self.prices.filter == filter;
            if filter != Filter::All {
                filters = filters.child(div().flex_none().w(px(1.)).h(px(18.)).bg(rgb(p.line)));
            }
            filters = filters.child(
                row()
                    .id(("price-filter", filter as usize))
                    .h(px(28.))
                    .px(px(10.))
                    .flex_none()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_md()
                    .border_1()
                    .border_color(rgba(0))
                    .when(selected, |el| {
                        el.bg(rgb(p.active))
                            .border_color(rgba(p.accent << 8 | 0x86))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                    .child(
                        text(label, 13., if selected { p.accent } else { p.sub })
                            .whitespace_nowrap(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.prices.filter = filter;
                        ui.prices.close_screen();
                        ui.prices.top();
                        ui.preedit.clear();
                        cx.notify();
                    })),
            );
        }
        let search = row()
            .w(px(if compact { 191. } else { 240. }))
            .min_w(px(140.))
            .gap(px(2.))
            .child(self.price_field(
                Field::Search,
                &self.prices.search,
                self.t("搜索模型价格", "Search model prices"),
                p,
                cx,
            ))
            .when(!self.prices.search.query.is_empty(), |el| {
                el.child(
                    p.icon_button("price-clear", CROSS)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.prices.online.pending = None;
                            ui.prices.search = Line::default();
                            ui.prices.top();
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            });
        let right = row()
            .gap(px(7.))
            .flex_none()
            .child(search)
            .when(visible > 0, |el| {
                el.child(
                    p.primary("preview-matched")
                        .h(px(30.))
                        .px(px(9.))
                        .text_size(px(12.))
                        .child(icon(CIRCLE_CHECK, 14., p.on_primary))
                        .child(format!("{} ({visible})", self.t("应用候选", "Apply")))
                        .tooltip(p.tip(self.t(
                            "预览当前筛选的候选，再确认保存",
                            "Review filtered suggestions before saving",
                        )))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preedit.clear();
                            ui.prices.preview_matches(&ui.prefs);
                            cx.notify();
                        })),
                )
            })
            .when(pending > 0, |el| {
                el.child(
                    p.button("clear-matched", "")
                        .h(px(30.))
                        .px(px(8.))
                        .child(icon(CROSS, 13., p.sub))
                        .child(format!(
                            "{} ({pending})",
                            self.t("清空全部候选", "Clear all")
                        ))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.prices.candidates.clear();
                            ui.prices.close_screen();
                            ui.prices.online.status = None;
                            ui.prices.unmatched.clear();
                            if ui.prices.filter == Filter::Candidates {
                                ui.prices.filter = Filter::All;
                            }
                            ui.prices.top();
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            });
        let segmented = row()
            .id("price-segments")
            .min_w_0()
            .flex_1()
            .overflow_x_scroll()
            .child(filters);
        let controls = if compact && pending > 0 {
            col().child(row().child(segmented)).child(right)
        } else {
            row().child(segmented).child(right)
        };
        controls
            .flex_none()
            .gap(px(8.))
            .mb(px(if compact { 6. } else { 14. }))
    }
}
